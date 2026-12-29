package com.imchat.android.data

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import okhttp3.Cookie
import okhttp3.CookieJar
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
import java.security.KeyStore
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

    fun putString(key: String, value: String?) {
        if (value == null) {
            prefs.edit().remove(key).apply()
        } else {
            prefs.edit().putString(key, encrypt(value)).apply()
        }
    }

    fun remove(key: String) {
        prefs.edit().remove(key).apply()
    }

    /** 将旧版本明文存储的会话字段迁移为密文 */
    fun migrate(keys: List<String>) {
        keys.forEach { key ->
            val raw = prefs.getString(key, null) ?: return@forEach
            if (!raw.startsWith(PREFIX)) putString(key, raw)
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

private class PersistentCookieJar(private val prefs: SecretPrefs) : CookieJar {
    private val cookies: MutableList<Cookie> = load()

    private fun load(): MutableList<Cookie> {
        val raw = prefs.getString(KEY_COOKIES) ?: return mutableListOf()
        return try {
            val arr = JSONArray(raw)
            arr.objects().mapNotNull { o ->
                val name = o.str("name")
                val value = o.str("value")
                val domain = o.str("domain")
                if (name.isBlank() || domain.isBlank()) return@mapNotNull null
                val builder = Cookie.Builder().name(name).value(value)
                if (o.bool("host_only")) builder.hostOnlyDomain(domain) else builder.domain(domain)
                builder.path(o.str("path", "/"))
                if (o.bool("secure")) builder.secure()
                if (o.bool("http_only")) builder.httpOnly()
                if (o.bool("persistent")) builder.expiresAt(o.long("expires_at"))
                builder.build()
            }.toMutableList()
        } catch (_: Exception) {
            mutableListOf()
        }
    }

    private fun persist() {
        val arr = JSONArray()
        cookies.forEach { c ->
            arr.put(JSONObject().apply {
                put("name", c.name)
                put("value", c.value)
                put("domain", c.domain)
                put("path", c.path)
                put("secure", c.secure)
                put("http_only", c.httpOnly)
                put("persistent", c.persistent)
                put("expires_at", c.expiresAt)
                put("host_only", c.hostOnly)
            })
        }
        prefs.putString(KEY_COOKIES, arr.toString())
    }

    override fun saveFromResponse(url: HttpUrl, cookies: List<Cookie>) {
        val now = System.currentTimeMillis()
        this.cookies.removeAll { it.expiresAt < now }
        cookies.forEach { incoming ->
            val idx = this.cookies.indexOfFirst {
                it.name == incoming.name && it.domain == incoming.domain && it.path == incoming.path
            }
            if (idx >= 0) this.cookies[idx] = incoming else this.cookies.add(incoming)
        }
        persist()
    }

    override fun loadForRequest(url: HttpUrl): List<Cookie> {
        val now = System.currentTimeMillis()
        val valid = cookies.filter { it.expiresAt >= now && it.matches(url) }
        if (valid.size != cookies.size) {
            cookies.removeAll { it.expiresAt < now }
            persist()
        }
        return valid
    }

    fun clear() {
        cookies.clear()
        prefs.remove(KEY_COOKIES)
    }

    companion object {
        private const val KEY_COOKIES = "cookies"
    }
}

object ServerEndpoint {
    @Volatile
    var baseUrl: String = ""
}

class ApiClient(context: Context) {
    val prefs: SharedPreferences = context.getSharedPreferences("imchat_session", Context.MODE_PRIVATE)
    private val secretPrefs = SecretPrefs(prefs)
    private val cookieJar = PersistentCookieJar(secretPrefs)
    private val http: OkHttpClient = OkHttpClient.Builder()
        .cookieJar(cookieJar)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(90, TimeUnit.SECONDS)
        .build()

    var baseUrl: String = normalizeServer(prefs.getString("server_url", null) ?: DEFAULT_SERVER)
        private set
    var token: String? = secretPrefs.getString("token")
        private set
    var onUnauthorized: (() -> Unit)? = null

    init {
        secretPrefs.migrate(listOf("token", "cookies", "user_json"))
        token = secretPrefs.getString("token")
        if (prefs.getString("server_url", null) != baseUrl) {
            prefs.edit().putString("server_url", baseUrl).apply()
        }
        ServerEndpoint.baseUrl = baseUrl
    }

    fun setServerUrl(raw: String): String {
        val normalized = normalizeServer(raw)
        baseUrl = normalized
        ServerEndpoint.baseUrl = normalized
        prefs.edit().putString("server_url", normalized).apply()
        return normalized
    }

    fun setToken(value: String?) {
        token = value
        if (value.isNullOrBlank()) secretPrefs.remove("token") else secretPrefs.putString("token", value)
    }

    fun clearSession() {
        setToken(null)
        cookieJar.clear()
        secretPrefs.remove("user_json")
    }

    fun saveUserJson(json: JSONObject) {
        secretPrefs.putString("user_json", json.toString())
    }

    fun loadUserJson(): JSONObject? {
        val raw = secretPrefs.getString("user_json") ?: return null
        return try {
            JSONObject(raw)
        } catch (_: Exception) {
            null
        }
    }

    fun request(method: String, path: String, body: JSONObject? = null, arrayBody: JSONArray? = null): String {
        return requestInternal(method, path, body, arrayBody, retried = false)
    }

    private fun requestInternal(
        method: String,
        path: String,
        body: JSONObject?,
        arrayBody: JSONArray?,
        retried: Boolean,
    ): String {
        val (code, text) = requestOnce(method, path, body, arrayBody)
        if (code == 401 && !retried && !path.startsWith("/api/v1/auth/login") && !path.startsWith("/api/v1/auth/refresh")) {
            if (tryRefresh()) {
                return requestInternal(method, path, body, arrayBody, retried = true)
            }
            onUnauthorized?.invoke()
        }
        if (code !in 200..299) {
            val parsed = parseError(code, text)
            if (code == 401) onUnauthorized?.invoke()
            throw parsed
        }
        return text
    }

    private fun requestOnce(
        method: String,
        path: String,
        body: JSONObject?,
        arrayBody: JSONArray?,
    ): Pair<Int, String> {
        val url = baseUrl + path
        val builder = Request.Builder().url(url)
        token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
        val mediaType = "application/json; charset=utf-8".toMediaTypeOrNull()
        val payload = when {
            arrayBody != null -> arrayBody.toString()
            body != null -> body.toString()
            method == "POST" || method == "PUT" || method == "PATCH" -> "{}"
            else -> null
        }
        if (payload != null && method != "GET" && method != "HEAD") {
            builder.method(method, payload.toRequestBody(mediaType))
        } else {
            builder.method(method, null)
        }
        http.newCall(builder.build()).execute().use { resp ->
            val text = resp.body?.string().orEmpty()
            return resp.code to text
        }
    }

    private fun tryRefresh(): Boolean {
        return try {
            val (code, text) = requestOnce("POST", "/api/v1/auth/refresh", JSONObject(), null)
            if (code !in 200..299) return false
            val o = JSONObject(text)
            val newToken = o.str("token")
            if (newToken.isBlank()) return false
            setToken(newToken)
            true
        } catch (_: Exception) {
            false
        }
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
        val builder = Request.Builder().url(baseUrl + path)
        token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
        http.newCall(builder.post(body).build()).execute().use { resp ->
            val text = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) throw parseError(resp.code, text)
            return if (text.trim().startsWith("{")) JSONObject(text) else null
        }
    }

    fun downloadBytes(path: String): ByteArray {
        val builder = Request.Builder().url(baseUrl + path)
        token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
        http.newCall(builder.get().build()).execute().use { resp ->
            val bytes = resp.body?.bytes() ?: ByteArray(0)
            if (!resp.isSuccessful) throw parseError(resp.code, String(bytes))
            return bytes
        }
    }

    fun streamSse(
        path: String,
        body: JSONObject,
        onEvent: (String, JSONObject) -> Unit,
        onError: (String) -> Unit,
        onDone: () -> Unit,
    ) {
        try {
            val mediaType = "application/json; charset=utf-8".toMediaTypeOrNull()
            val builder = Request.Builder()
                .url(baseUrl + path)
                .post(body.toString().toRequestBody(mediaType))
            token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
            http.newCall(builder.build()).execute().use { resp ->
                if (!resp.isSuccessful) {
                    val text = resp.body?.string().orEmpty()
                    val err = parseError(resp.code, text)
                    if (resp.code == 401) onUnauthorized?.invoke()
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
            onError(e.message ?: "AI 服务连接失败")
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
        val httpUrl = (baseUrl + "/api/v1/ws-ticket").toHttpUrlOrNull() ?: error("服务器地址无效")
        val scheme = if (httpUrl.isHttps) "wss" else "ws"
        val portPart = if (httpUrl.port == HttpUrl.defaultPort(httpUrl.scheme)) "" else ":${httpUrl.port}"
        return "$scheme://${httpUrl.host}$portPart"
    }

    companion object {
        const val DEFAULT_SERVER = "http://10.0.2.2:8080"
        private val LOCAL_HTTP_HOSTS = setOf("10.0.2.2", "localhost", "127.0.0.1")

        fun normalizeServer(raw: String): String {
            var s = raw.trim().trimEnd('/')
            if (s.isEmpty()) return DEFAULT_SERVER
            if (!s.startsWith("http://") && !s.startsWith("https://")) s = "https://$s"
            if (s.startsWith("http://")) {
                val host = s.removePrefix("http://").substringBefore('/').substringBefore(':')
                if (host !in LOCAL_HTTP_HOSTS) s = "https://" + s.removePrefix("http://")
            }
            return s
        }
    }
}
