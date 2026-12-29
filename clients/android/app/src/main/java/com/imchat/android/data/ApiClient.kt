package com.imchat.android.data

import android.content.Context
import android.content.SharedPreferences
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import com.imchat.android.BuildConfig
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
import java.io.IOException
import java.security.KeyStore
import java.util.concurrent.CompletableFuture
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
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
        .followRedirects(false)
        .followSslRedirects(false)
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(90, TimeUnit.SECONDS)
        .build()

    var baseUrl: String = normalizeServer(prefs.getString("server_url", null)?.takeIf { it.isNotBlank() } ?: DEFAULT_SERVER)
        private set
    var token: String? = secretPrefs.getString("token")
        private set
    var onUnauthorized: (() -> Unit)? = null
    private val sessionGeneration = AtomicLong(0L)
    private val refreshLock = Any()
    @Volatile
    private var refreshFuture: CompletableFuture<RefreshOutcome>? = null
    private var refreshGeneration = -1L

    private enum class RefreshOutcome { SUCCESS, AUTH_FAILED, TRANSIENT }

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
        val changed = normalized != baseUrl
        if (changed) clearSession()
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
        sessionGeneration.incrementAndGet()
        setToken(null)
        cookieJar.clear()
        secretPrefs.remove("user_json")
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
        val generation = sessionGeneration.get()
        val (code, text) = requestOnce(method, path, body, arrayBody)
        if (generation != sessionGeneration.get()) {
            throw ApiException(401, 401, "会话已变更，请重新登录")
        }
        if (code == 401 && !retried && !path.startsWith("/api/v1/auth/login") && !path.startsWith("/api/v1/auth/refresh")) {
            when (tryRefresh(generation)) {
                RefreshOutcome.SUCCESS -> {
                    if (generation != sessionGeneration.get()) throw ApiException(401, 401, "会话已变更，请重新登录")
                    return requestInternal(method, path, body, arrayBody, retried = true)
                }
                RefreshOutcome.AUTH_FAILED -> {
                    if (generation == sessionGeneration.get()) onUnauthorized?.invoke()
                    throw parseError(code, text)
                }
                RefreshOutcome.TRANSIENT -> {
                    throw ApiException(0, 0, "网络异常，请稍后重试")
                }
            }
        }
        if (code !in 200..299) {
            val parsed = parseError(code, text)
            if (code == 401 && generation == sessionGeneration.get()) onUnauthorized?.invoke()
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
        val url = requireBaseUrl() + path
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

    private fun tryRefresh(generation: Long): RefreshOutcome {
        if (generation != sessionGeneration.get()) return RefreshOutcome.AUTH_FAILED
        var owner = false
        var myFuture: CompletableFuture<RefreshOutcome>? = null
        val future = synchronized(refreshLock) {
            if (generation != sessionGeneration.get()) return RefreshOutcome.AUTH_FAILED
            val existing = refreshFuture
            if (existing != null && refreshGeneration == generation) {
                existing
            } else {
                owner = true
                CompletableFuture<RefreshOutcome>().also {
                    refreshFuture = it
                    refreshGeneration = generation
                    myFuture = it
                }
            }
        }
        if (!owner) {
            val outcome = runCatching { future.get(15, TimeUnit.SECONDS) }.getOrNull()
                ?: RefreshOutcome.TRANSIENT
            return if (generation != sessionGeneration.get()) RefreshOutcome.AUTH_FAILED else outcome
        }
        var outcome = RefreshOutcome.TRANSIENT
        try {
            val (code, text) = requestOnce("POST", "/api/v1/auth/refresh", JSONObject(), null)
            outcome = when {
                code in 200..299 -> {
                    val newToken = JSONObject(text).str("token")
                    if (newToken.isBlank()) {
                        RefreshOutcome.AUTH_FAILED
                    } else if (generation != sessionGeneration.get()) {
                        RefreshOutcome.AUTH_FAILED
                    } else {
                        setToken(newToken)
                        RefreshOutcome.SUCCESS
                    }
                }
                code == 401 || code == 403 -> RefreshOutcome.AUTH_FAILED
                else -> RefreshOutcome.TRANSIENT
            }
        } catch (_: IOException) {
            outcome = RefreshOutcome.TRANSIENT
        } catch (_: Exception) {
            outcome = RefreshOutcome.AUTH_FAILED
        } finally {
            synchronized(refreshLock) {
                if (refreshFuture === myFuture) {
                    refreshFuture = null
                    refreshGeneration = -1L
                }
            }
            future.complete(outcome)
        }
        if (generation != sessionGeneration.get() && outcome == RefreshOutcome.SUCCESS) return RefreshOutcome.AUTH_FAILED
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
        val builder = Request.Builder().url(requireBaseUrl() + path)
        token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
        http.newCall(builder.post(body).build()).execute().use { resp ->
            val text = resp.body?.string().orEmpty()
            if (!resp.isSuccessful) throw parseError(resp.code, text)
            return if (text.trim().startsWith("{")) JSONObject(text) else null
        }
    }

    fun downloadBytes(path: String, maxBytes: Long = 50L * 1024 * 1024): ByteArray {
        val generation = sessionGeneration.get()
        val builder = Request.Builder().url(requireBaseUrl() + path)
        token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
        http.newCall(builder.get().build()).execute().use { resp ->
            if (generation != sessionGeneration.get()) throw ApiException(401, 401, "会话已变更，请重新登录")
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
        val generation = sessionGeneration.get()
        val builder = Request.Builder().url(requireBaseUrl() + path)
        token?.takeIf { it.isNotBlank() }?.let { builder.header("Authorization", "Bearer $it") }
        val request = builder.get().build()
        return try {
            http.newCall(request).execute().use { resp ->
                if (generation != sessionGeneration.get()) throw ApiException(401, 401, "会话已变更，请重新登录")
                if (!resp.isSuccessful) throw parseError(resp.code, resp.body?.string().orEmpty())
                streamBodyToFile(resp, dest, maxBytes)
            }
        } catch (e: Exception) {
            dest.delete()
            throw e
        }
    }

    fun downloadUrlToFile(url: String, dest: File, maxBytes: Long = 200L * 1024 * 1024): Long {
        val request = Request.Builder().url(url).get().build()
        return try {
            http.newCall(request).execute().use { resp ->
                if (!resp.isSuccessful) throw ApiException(resp.code, resp.code, "下载失败 (HTTP ${resp.code})")
                streamBodyToFile(resp, dest, maxBytes)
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
        try {
            val mediaType = "application/json; charset=utf-8".toMediaTypeOrNull()
            val builder = Request.Builder()
                .url(requireBaseUrl() + path)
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
        val httpUrl = (requireBaseUrl() + "/api/v1/ws-ticket").toHttpUrlOrNull() ?: error("服务器地址无效")
        val scheme = if (httpUrl.isHttps) "wss" else "ws"
        if (!BuildConfig.DEBUG && scheme != "wss") error("WebSocket 必须使用 WSS")
        val portPart = if (httpUrl.port == HttpUrl.defaultPort(httpUrl.scheme)) "" else ":${httpUrl.port}"
        return "$scheme://${httpUrl.host}$portPart"
    }

    companion object {
        val DEFAULT_SERVER: String = BuildConfig.DEFAULT_SERVER
        private val LOCAL_HTTP_HOSTS: Set<String> =
            BuildConfig.LOCAL_HTTP_HOSTS.split(',').map { it.trim() }.filter { it.isNotEmpty() }.toSet()

        fun isValidServerUrl(raw: String): Boolean {
            val normalized = normalizeServer(raw)
            if (normalized.isBlank()) return false
            val parsed = normalized.toHttpUrlOrNull() ?: return false
            return parsed.scheme == "https" ||
                (BuildConfig.DEBUG && parsed.scheme == "http" && parsed.host in LOCAL_HTTP_HOSTS)
        }

        fun normalizeServer(raw: String): String {
            var s = raw.trim().trimEnd('/')
            if (s.isEmpty()) return DEFAULT_SERVER
            if (!s.startsWith("http://") && !s.startsWith("https://")) s = "https://$s"
            if (s.startsWith("http://")) {
                val host = s.removePrefix("http://").substringBefore('/').substringBefore(':')
                if (!BuildConfig.DEBUG || host !in LOCAL_HTTP_HOSTS) s = "https://" + s.removePrefix("http://")
            }
            return s
        }
    }
}
