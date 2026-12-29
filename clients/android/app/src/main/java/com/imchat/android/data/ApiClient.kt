package com.imchat.android.data

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import com.imchat.android.BuildConfig
import okhttp3.Cookie
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.MultipartBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.asRequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.security.KeyStore
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class ApiException(
    val code: Int,
    val httpStatus: Int,
    override val message: String,
) : Exception(message)

private class SecretPrefs(private val prefs: SharedPreferences) {
    fun getString(key: String, def: String? = null): String? {
        val raw = prefs.getString(key, null) ?: return def
        return decrypt(raw) ?: def
    }

    fun putString(key: String, value: String?, durable: Boolean = false) {
        if (value == null) {
            prefs.edit().remove(key).apply()
        } else {
            val edit = prefs.edit().putString(key, encrypt(value))
            if (durable) check(edit.commit()) else edit.apply()
        }
    }

    fun remove(key: String) {
        prefs.edit().remove(key).apply()
    }

    fun clearSession() {
        if (!prefs.edit().remove("session_v2").commit()) {
            KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(KEY_ALIAS)
        }
    }

    private fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val iv = cipher.iv
        val encrypted = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(iv.size + encrypted.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(encrypted, 0, combined, iv.size, encrypted.size)
        return PREFIX + Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    private fun decrypt(stored: String): String? {
        if (!stored.startsWith(PREFIX)) return stored
        return try {
            val combined = Base64.decode(stored.removePrefix(PREFIX), Base64.NO_WRAP)
            if (combined.size <= IV_SIZE) return null
            val iv = combined.copyOfRange(0, IV_SIZE)
            val encrypted = combined.copyOfRange(IV_SIZE, combined.size)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, iv))
            String(cipher.doFinal(encrypted), Charsets.UTF_8)
        } catch (_: Exception) {
            null
        }
    }

    private fun key(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(
                KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    companion object {
        private const val PREFIX = "enc:v1:"
        private const val KEY_ALIAS = "imchat_session_key"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val IV_SIZE = 12
    }
}

object ServerEndpoint {
    @Volatile
    var baseUrl: String = ""
}

class ApiClient(context: Context) {
    private val prefs = context.getSharedPreferences("imchat_session", Context.MODE_PRIVATE)
    private val secretPrefs = SecretPrefs(prefs)
    private val sessionLock = Any()
    private val http = OkHttpClient.Builder()
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(90, TimeUnit.SECONDS)
        .build()

    private val logoutHttp = http.newBuilder().dispatcher(okhttp3.Dispatcher()).build()

    @Volatile
    var baseUrl: String = normalizeServer(prefs.getString("server_url", null)?.takeIf { it.isNotBlank() } ?: DEFAULT_SERVER)
        .takeIf(::isValidServerUrl).orEmpty()
        private set
    private var credentials: Credentials? = null
    val token: String? get() = synchronized(sessionLock) { credentials?.access }
    var onUnauthorized: ((Long) -> Unit)? = null
    private var generation = 0L
    private var refresh: CompletableFuture<RefreshOutcome>? = null

    private data class Credentials(val access: String, val refreshCookie: Cookie?)
    private data class Session(val generation: Long, val base: String, val credentials: Credentials?)
    private data class Reply(val code: Int, val body: String, val refreshCookie: Cookie?)
    private enum class RefreshOutcome { SUCCESS, AUTH_FAILED, TRANSIENT }

    init {
        val savedBase = prefs.getString("server_url", null)
        val stored = runCatching {
            secretPrefs.getString("session_v2")?.let(::JSONObject)
                ?.takeIf { it.str("server") == baseUrl && baseUrl.isNotBlank() }
        }.getOrNull()
        credentials = stored?.str("access")?.takeIf { it.isNotBlank() }?.let { access ->
            val url = (baseUrl + REFRESH_PATH).toHttpUrlOrNull()
            Credentials(access, url?.let { Cookie.parse(it, stored.str("refresh")) }?.let {
                acceptRefreshCookie(url, it)
            })
        }
        // Legacy credentials have no reliable origin binding. Keep all non-session preferences.
        prefs.edit().remove("token").remove("cookies").remove("user_json")
            .putString("server_url", baseUrl).apply()
        if (credentials == null || savedBase != baseUrl) secretPrefs.remove("session_v2")
        ServerEndpoint.baseUrl = baseUrl
    }

    fun setServerUrl(raw: String): String = synchronized(sessionLock) {
        val normalized = normalizeServer(raw)
        require(isValidServerUrl(normalized)) { "服务器地址格式不正确" }
        if (normalized != baseUrl) {
            clearSession()
            baseUrl = normalized
            ServerEndpoint.baseUrl = normalized
            prefs.edit().putString("server_url", normalized).apply()
        }
        normalized
    }

    fun sessionId(): Long = synchronized(sessionLock) { generation }
    fun isSessionCurrent(id: Long): Boolean = synchronized(sessionLock) { generation == id }
    private fun captureSession(): Session = synchronized(sessionLock) { Session(generation, baseUrl, credentials) }

    fun clearSession() = synchronized(sessionLock) {
        generation++
        credentials = null
        refresh = null
        secretPrefs.clearSession()
        http.dispatcher.cancelAll()
    }

    fun detachSessionForLogout(): () -> Unit = synchronized(sessionLock) {
        val previous = captureSession()
        clearSession()
        val revoke: () -> Unit = {
            if (previous.credentials != null && previous.base.isNotBlank()) {
                requestOnce(previous, "POST", LOGOUT_PATH, JSONObject(), null)
            }
        }
        revoke
    }

    private fun commitSession(session: Session, next: Credentials): Boolean = synchronized(sessionLock) {
        if (session.generation != generation || session.base != baseUrl) return false
        try {
            secretPrefs.putString("session_v2", JSONObject().apply {
                put("server", session.base)
                put("access", next.access)
                put("refresh", next.refreshCookie?.toString().orEmpty())
            }.toString(), durable = true)
            credentials = next
            true
        } catch (_: Exception) {
            clearSession()
            false
        }
    }

    private fun requireBaseUrl(): String {
        if (baseUrl.isBlank()) throw ApiException(0, 0, "请先配置服务器地址")
        return baseUrl
    }

    fun isValidGatewayUrl(rawUrl: String, pathPrefix: String? = null): Boolean {
        val base = requireBaseUrlOrNull()?.toHttpUrlOrNull() ?: return false
        val target = rawUrl.toHttpUrlOrNull() ?: return false
        val secure = target.isHttps || (BuildConfig.DEBUG && target.scheme == "http" && target.host in LOCAL_HTTP_HOSTS)
        if (!secure) return false
        if (target.host != base.host || target.port != base.port) return false
        if (pathPrefix != null && !target.encodedPath.startsWith(pathPrefix)) return false
        return true
    }

    private fun requireBaseUrlOrNull(): String? = baseUrl.takeIf { it.isNotBlank() }

    fun login(body: JSONObject): JSONObject {
        val attempt = synchronized(sessionLock) {
            clearSession()
            captureSession()
        }
        val response = requestOnce(attempt, "POST", LOGIN_PATH, body, null)
        ensureCurrent(attempt)
        if (response.code !in 200..299) throw parseError(response.code, response.body)
        val result = JSONObject(response.body)
        val access = result.str("token").takeIf { it.isNotBlank() } ?: throw staleSession()
        if (!commitSession(attempt, Credentials(access, response.refreshCookie))) throw staleSession()
        return result
    }

    fun request(method: String, path: String, body: JSONObject? = null, arrayBody: JSONArray? = null): String {
        val session = captureSession()
        var response = requestOnce(session, method, path, body, arrayBody)
        ensureCurrent(session)
        if (response.code == 401 && session.credentials != null) {
            when (tryRefresh(session)) {
                RefreshOutcome.SUCCESS -> {
                    val renewed = captureSession()
                    ensureCurrent(session)
                    response = requestOnce(renewed, method, path, body, arrayBody)
                    ensureCurrent(session)
                }
                RefreshOutcome.AUTH_FAILED -> onUnauthorized?.invoke(session.generation)
                RefreshOutcome.TRANSIENT -> throw ApiException(0, 0, "网络异常，请稍后重试")
            }
        }
        if (response.code !in 200..299) {
            if (response.code == 401 && session.credentials != null) onUnauthorized?.invoke(session.generation)
            throw parseError(response.code, response.body)
        }
        return response.body
    }

    private fun staleSession() = ApiException(401, 401, "会话已变更，请重新登录")

    private fun ensureCurrent(session: Session) {
        if (!isSessionCurrent(session.generation)) throw staleSession()
    }

    private fun authenticatedRequest(session: Session, path: String): Request.Builder {
        if (session.base.isBlank()) throw ApiException(0, 0, "请先配置服务器地址")
        return Request.Builder().url(session.base + path).apply {
            session.credentials?.access?.let { header("Authorization", "Bearer $it") }
        }
    }

    private fun requestOnce(
        session: Session,
        method: String,
        path: String,
        body: JSONObject?,
        arrayBody: JSONArray?,
    ): Reply {
        val builder = authenticatedRequest(session, path)
        val mediaType = "application/json; charset=utf-8".toMediaTypeOrNull()
        val payload = arrayBody?.toString() ?: body?.toString()
            ?: if (method in listOf("POST", "PUT", "PATCH")) "{}" else null
        if (payload != null && method != "GET" && method != "HEAD") {
            builder.method(method, payload.toRequestBody(mediaType))
        } else {
            builder.method(method, null)
        }
        if (path == REFRESH_PATH || path == LOGOUT_PATH) {
            session.credentials?.refreshCookie?.takeIf { it.expiresAt > System.currentTimeMillis() }
                ?.let { builder.header("Cookie", "${it.name}=${it.value}") }
        }
        val request = builder.build()
        val call = (if (path == LOGOUT_PATH) logoutHttp else http).newCall(request)
        if (path != LOGOUT_PATH) ensureCurrent(session)
        return call.execute().use { response ->
            val cookie = if (path == LOGIN_PATH || path == REFRESH_PATH) {
                Cookie.parseAll(request.url, response.headers).singleOrNull { it.name == REFRESH_COOKIE }
                    ?.let { acceptRefreshCookie(request.url, it) }
            } else null
            Reply(response.code, response.body?.string().orEmpty(), cookie)
        }
    }

    private fun acceptRefreshCookie(url: HttpUrl, cookie: Cookie): Cookie? =
        cookie.takeIf {
            it.name == REFRESH_COOKIE && it.hostOnly && it.domain == url.host && it.httpOnly &&
                it.path == "/api/v1/auth" && it.expiresAt > System.currentTimeMillis() &&
                (it.secure || (BuildConfig.DEBUG && !url.isHttps && url.host in LOCAL_HTTP_HOSTS))
        }

    private fun tryRefresh(session: Session): RefreshOutcome {
        var ownsRefresh = false
        val future = synchronized(sessionLock) {
            if (generation != session.generation) return RefreshOutcome.AUTH_FAILED
            if (credentials != session.credentials) return RefreshOutcome.SUCCESS
            refresh ?: CompletableFuture<RefreshOutcome>().also {
                refresh = it
                ownsRefresh = true
            }
        }
        if (!ownsRefresh) {
            return runCatching { future.get(15, TimeUnit.SECONDS) }.getOrNull() ?: RefreshOutcome.TRANSIENT
        }
        var outcome = RefreshOutcome.TRANSIENT
        try {
            val response = requestOnce(session, "POST", REFRESH_PATH, JSONObject(), null)
            outcome = when (response.code) {
                in 200..299 -> {
                    val access = JSONObject(response.body).str("token")
                    if (access.isNotBlank() && response.refreshCookie != null &&
                        commitSession(session, Credentials(access, response.refreshCookie))
                    ) RefreshOutcome.SUCCESS else RefreshOutcome.AUTH_FAILED
                }
                401, 403 -> RefreshOutcome.AUTH_FAILED
                else -> RefreshOutcome.TRANSIENT
            }
        } catch (_: IOException) {
            outcome = RefreshOutcome.TRANSIENT
        } catch (_: Exception) {
            outcome = RefreshOutcome.AUTH_FAILED
        } finally {
            synchronized(sessionLock) {
                future.complete(outcome)
                if (refresh === future) refresh = null
            }
        }
        return outcome
    }

    private fun parseError(httpStatus: Int, text: String): ApiException {
        return try {
            val o = JSONObject(text)
            val code = o.optInt("code", httpStatus)
            val message = o.optString("message").ifBlank { o.optString("error").ifBlank { "请求失败 (HTTP $httpStatus)" } }
            ApiException(code, httpStatus, message)
        } catch (_: Exception) {
            ApiException(httpStatus, httpStatus, if (text.isBlank()) "请求失败 (HTTP $httpStatus)" else text.take(200))
        }
    }

    fun getJson(path: String): Any? = parseJson(request("GET", path))
    fun postJson(path: String, body: JSONObject = JSONObject()): Any? = parseJson(request("POST", path, body))
    fun putJson(path: String, body: JSONObject): Any? = parseJson(request("PUT", path, body))
    fun patchJson(path: String, body: JSONObject): Any? = parseJson(request("PATCH", path, body))
    fun deleteJson(path: String): Any? = parseJson(request("DELETE", path))
    fun postArray(path: String, body: JSONArray): Any? = parseJson(request("POST", path, arrayBody = body))

    private fun parseJson(text: String): Any? {
        val trimmed = text.trim()
        if (trimmed.isEmpty() || trimmed == "null") return null
        return when (trimmed.first()) {
            '[' -> JSONArray(trimmed)
            '{' -> JSONObject(trimmed)
            else -> trimmed
        }
    }

    fun uploadFile(
        path: String,
        file: File,
        mime: String = "application/octet-stream",
        conversationId: String? = null,
        fileName: String = file.name,
    ): JSONObject? {
        val multipart = MultipartBody.Builder()
            .setType(MultipartBody.FORM)
            .addFormDataPart("file", fileName, file.asRequestBody(mime.toMediaTypeOrNull()))
        if (!conversationId.isNullOrBlank()) {
            multipart.addFormDataPart("conversation_id", conversationId)
        }
        val body = multipart.build()
        val session = captureSession()
        val builder = authenticatedRequest(session, path)
        http.newCall(builder.post(body).build()).execute().use { resp ->
            ensureCurrent(session)
            val text = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) throw parseError(resp.code, text)
            return if (text.trim().startsWith("{")) JSONObject(text) else null
        }
    }

    fun downloadBytes(path: String, maxBytes: Long = 50L * 1024 * 1024): ByteArray {
        val session = captureSession()
        val builder = authenticatedRequest(session, path)
        http.newCall(builder.get().build()).execute().use { resp ->
            ensureCurrent(session)
            if (!resp.isSuccessful) {
                throw parseError(resp.code, resp.body?.string().orEmpty())
            }
            val body = resp.body ?: return ByteArray(0)
            val length = body.contentLength()
            if (length > maxBytes) throw ApiException(413, 413, "文件过大，无法下载")
            val out = java.io.ByteArrayOutputStream()
            val buffer = ByteArray(8192)
            var total = 0L
            body.byteStream().use { input ->
                while (true) {
                    val read = input.read(buffer)
                    if (read <= 0) break
                    total += read
                    if (total > maxBytes) throw ApiException(413, 413, "文件过大，无法下载")
                    out.write(buffer, 0, read)
                }
            }
            return out.toByteArray()
        }
    }

    fun downloadPathToFile(path: String, dest: File, maxBytes: Long = 50L * 1024 * 1024): Long {
        val session = captureSession()
        val builder = authenticatedRequest(session, path)
        val request = builder.get().build()
        return try {
            http.newCall(request).execute().use { resp ->
                ensureCurrent(session)
                if (!resp.isSuccessful) throw parseError(resp.code, resp.body?.string().orEmpty())
                streamBodyToFile(resp, dest, maxBytes).also { ensureCurrent(session) }
            }
        } catch (e: Exception) {
            dest.delete()
            throw e
        }
    }

    fun downloadUrlToFile(url: String, dest: File, maxBytes: Long = 200L * 1024 * 1024): Long {
        val session = captureSession()
        val request = Request.Builder().url(url).get().build()
        return try {
            http.newCall(request).execute().use { resp ->
                if (!resp.isSuccessful) throw ApiException(resp.code, resp.code, "下载失败 (HTTP ${resp.code})")
                streamBodyToFile(resp, dest, maxBytes).also { ensureCurrent(session) }
            }
        } catch (e: Exception) {
            dest.delete()
            throw e
        }
    }

    private fun streamBodyToFile(resp: okhttp3.Response, dest: File, maxBytes: Long): Long {
        val body = resp.body ?: throw ApiException(500, 500, "下载内容为空")
        val length = body.contentLength()
        if (length > maxBytes) throw ApiException(413, 413, "文件过大，无法下载")
        dest.parentFile?.mkdirs()
        var total = 0L
        val buffer = ByteArray(8192)
        body.byteStream().use { input ->
            dest.outputStream().use { output ->
                while (true) {
                    val read = input.read(buffer)
                    if (read <= 0) break
                    total += read
                    if (total > maxBytes) throw ApiException(413, 413, "文件过大，无法下载")
                    output.write(buffer, 0, read)
                }
            }
        }
        return total
    }

    fun streamSse(
        path: String,
        body: JSONObject,
        onEvent: (String, JSONObject) -> Unit,
        onError: (String) -> Unit,
        onDone: () -> Unit,
    ) {
        val session = captureSession()
        try {
            val mediaType = "application/json; charset=utf-8".toMediaTypeOrNull()
            val builder = authenticatedRequest(session, path)
                .post(body.toString().toRequestBody(mediaType))
            http.newCall(builder.build()).execute().use { resp ->
                ensureCurrent(session)
                if (!resp.isSuccessful) {
                    val text = resp.body?.string().orEmpty()
                    val err = parseError(resp.code, text)
                    if (resp.code == 401) onUnauthorized?.invoke(session.generation)
                    onError(err.message)
                    return
                }
                val source = resp.body?.source()
                if (source == null) {
                    onError("服务端未返回响应体")
                    return
                }
                var event = "message"
                val dataLines = StringBuilder()
                while (true) {
                    val line = source.readUtf8Line() ?: break
                    ensureCurrent(session)
                    if (line.isEmpty()) {
                        if (dataLines.isNotEmpty()) {
                            try {
                                val obj = JSONObject(dataLines.toString())
                                onEvent(event, obj)
                            } catch (_: Exception) {
                                // 忽略无法解析的 SSE 数据行
                            }
                        }
                        event = "message"
                        dataLines.clear()
                    } else if (line.startsWith("event:")) {
                        event = line.removePrefix("event:").trim()
                    } else if (line.startsWith("data:")) {
                        dataLines.append(line.removePrefix("data:").trim())
                    }
                }
                if (dataLines.isNotEmpty()) {
                    try {
                        onEvent(event, JSONObject(dataLines.toString()))
                    } catch (_: Exception) {
                        // ignore
                    }
                }
                onDone()
            }
        } catch (e: Exception) {
            if (isSessionCurrent(session.generation)) onError(e.message ?: "AI 服务连接失败")
        }
    }

    fun openWebSocket(url: String, listener: WebSocketListener): WebSocket =
        http.newWebSocket(Request.Builder().url(url).build(), listener)

    fun testServer(rawUrl: String): ServerTestResult {
        val normalized = normalizeServer(rawUrl)
        val url = normalized.toHttpUrlOrNull() ?: return ServerTestResult(false, "服务器地址格式不正确")
        return try {
            val req = Request.Builder().url(url.newBuilder().addPathSegments("healthz").build()).get().build()
            http.newCall(req).execute().use { resp ->
                if (resp.isSuccessful) ServerTestResult(true, "连接成功")
                else ServerTestResult(false, "服务器返回 HTTP ${resp.code}")
            }
        } catch (e: Exception) {
            ServerTestResult(false, "无法连接：${e.message ?: "网络错误"}")
        }
    }

    fun wsUrl(): String {
        val httpUrl = (requireBaseUrl() + "/api/v1/ws-ticket").toHttpUrlOrNull() ?: error("服务器地址无效")
        val scheme = if (httpUrl.isHttps) "wss" else "ws"
        if (!BuildConfig.DEBUG && scheme != "wss") error("WebSocket 必须使用 WSS")
        val portPart = if (httpUrl.port == HttpUrl.defaultPort(httpUrl.scheme)) "" else ":${httpUrl.port}"
        return "$scheme://${httpUrl.host}$portPart"
    }

    companion object {
        private const val LOGIN_PATH = "/api/v1/auth/login"
        private const val REFRESH_PATH = "/api/v1/auth/refresh"
        private const val LOGOUT_PATH = "/api/v1/auth/logout"
        private const val REFRESH_COOKIE = "eim_refresh"
        val DEFAULT_SERVER: String = BuildConfig.DEFAULT_SERVER
        private val LOCAL_HTTP_HOSTS: Set<String> =
            BuildConfig.LOCAL_HTTP_HOSTS.split(',').map { it.trim() }.filter { it.isNotEmpty() }.toSet()

        fun isValidServerUrl(raw: String): Boolean {
            val normalized = normalizeServer(raw)
            if (normalized.isBlank()) return false
            val parsed = normalized.toHttpUrlOrNull() ?: return false
            if (parsed.encodedPath != "/" || parsed.query != null || parsed.fragment != null ||
                parsed.username.isNotEmpty() || parsed.password.isNotEmpty()) return false
            return parsed.isHttps || (BuildConfig.DEBUG && parsed.host in LOCAL_HTTP_HOSTS)
        }

        fun normalizeServer(raw: String): String {
            var s = raw.trim().trimEnd('/')
            if (s.isEmpty()) return DEFAULT_SERVER
            if (!s.startsWith("http://") && !s.startsWith("https://")) s = "https://$s"
            if (s.startsWith("http://")) {
                val host = s.removePrefix("http://").substringBefore('/').substringBefore(':')
                if (!BuildConfig.DEBUG || host !in LOCAL_HTTP_HOSTS) s = "https://" + s.removePrefix("http://")
            }
            val parsed = s.toHttpUrlOrNull() ?: return s
            if (parsed.encodedPath != "/" || parsed.query != null || parsed.fragment != null ||
                parsed.username.isNotEmpty() || parsed.password.isNotEmpty()) return s
            return parsed.toString().removeSuffix("/")
        }
    }
}
