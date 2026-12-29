package com.imchat.android.data

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.net.URLEncoder

class WsClient(
    private val api: ApiClient,
    private val scope: CoroutineScope,
    private val onFrame: (WsFrame) -> Unit,
    private val onStatus: (String) -> Unit,
) {
    private var socket: WebSocket? = null
    private var wanted = false
    private var retry = 0
    private var heartbeat: Job? = null
    private var reconnectJob: Job? = null

    fun start() {
        if (wanted && socket != null) return
        wanted = true
        retry = 0
        connect()
    }

    fun stop() {
        wanted = false
        reconnectJob?.cancel()
        reconnectJob = null
        heartbeat?.cancel()
        heartbeat = null
        socket?.close(1000, "logout")
        socket = null
        onStatus("disconnected")
    }

    fun send(frame: JSONObject): Boolean {
        val ws = socket ?: return false
        return ws.send(frame.toString())
    }

    private fun connect() {
        if (!wanted) return
        onStatus(if (retry == 0) "connecting" else "reconnecting")
        scope.launch(Dispatchers.IO) {
            try {
                val ticketText = api.request("POST", "/api/v1/ws-ticket")
                val ticket = JSONObject(ticketText).str("ticket")
                if (ticket.isBlank()) throw IllegalStateException("未获取到 WebSocket 票据")
                val url = api.wsUrl() + "/ws?ticket=" + URLEncoder.encode(ticket, "UTF-8")
                val listener = object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        if (!wanted) {
                            webSocket.close(1000, "logout")
                            return
                        }
                        socket = webSocket
                        retry = 0
                        onStatus("connected")
                        heartbeat?.cancel()
                        heartbeat = scope.launch(Dispatchers.IO) {
                            while (wanted) {
                                delay(25_000)
                                val ping = JSONObject().apply {
                                    put("msg_type", "ping")
                                    put("payload", JSONObject())
                                    put("ts", System.currentTimeMillis())
                                }
                                webSocket.send(ping.toString())
                            }
                        }
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        try {
                            val frame = parseWsFrame(JSONObject(text))
                            if (frame.msgType == "pong" || frame.msgType == "ping") return
                            onFrame(frame)
                        } catch (_: Exception) {
                            // 忽略无法解析的帧
                        }
                    }

                    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                        webSocket.close(code, reason)
                    }

                    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                        if (socket === webSocket) socket = null
                        heartbeat?.cancel()
                        scheduleReconnect()
                    }

                    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                        if (socket === webSocket) socket = null
                        heartbeat?.cancel()
                        scheduleReconnect()
                    }
                }
                api.openWebSocket(url, listener)
            } catch (_: Exception) {
                scheduleReconnect()
            }
        }
    }

    private fun scheduleReconnect() {
        if (!wanted) return
        onStatus("reconnecting")
        reconnectJob?.cancel()
        retry = (retry + 1).coerceAtMost(6)
        val waitMs = (1000L shl (retry - 1)).coerceAtMost(30_000L)
        reconnectJob = scope.launch {
            delay(waitMs)
            if (wanted) connect()
        }
    }
}
