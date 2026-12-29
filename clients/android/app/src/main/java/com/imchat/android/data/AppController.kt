package com.imchat.android.data

import android.app.Application
import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaPlayer
import android.net.Uri
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

data class ScreenRoute(val id: String, val arg: String? = null)

data class AiTurn(
    val id: String = UUID.randomUUID().toString(),
    val question: String,
    val answer: String = "",
    val citations: List<AiCitation> = emptyList(),
    val confidence: Double = 0.0,
    val mode: String = "extractive",
    val loading: Boolean = true,
    val error: String? = null,
)

class AppController(private val app: Application) {
    val api = ApiClient(app)
    val repo = AppRepository(api)
    private val prefs = app.getSharedPreferences("imchat_session", Context.MODE_PRIVATE)
    private val hiddenMessageKeys: MutableSet<String> =
        (prefs.getStringSet("hidden_message_keys", emptySet()) ?: emptySet()).toMutableSet()
    private val controllerScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var sessionJob = SupervisorJob(controllerScope.coroutineContext[Job])
    val scope: CoroutineScope get() = CoroutineScope(sessionJob + Dispatchers.Main.immediate)

    private fun resetSessionWork() {
        sessionJob.cancel()
        sessionJob = SupervisorJob(controllerScope.coroutineContext[Job])
        authBusy = false
        tasksLoading = false
        currentTask = null
        currentMail = null
        lastUserSyncAt = 0L
    }

    init {
        AppLocale.set(prefs.getString("language", "zh-CN") ?: "zh-CN")
        api.onUnauthorized = { session ->
            controllerScope.launch {
                if (api.isSessionCurrent(session) && (loggedIn || route.id != "login")) {
                    handleSessionExpired()
                }
            }
        }
    }

    private fun handleSessionExpired() {
        stopVoicePlayback()
        wsClient?.stop()
        wsClient = null
        api.clearSession()
        resetSessionWork()
        TaskReminderScheduler.clear(app)
        clearSharedFiles()
        clearPendingAuth()
        loggedIn = false
        me = null
        meInfo = null
        profile = null
        roles = emptyList()
        conversations = emptyList()
        messages = emptyMap()
        historyLoaded = emptySet()
        historyLoading = emptySet()
        messagesLoading = false
        users = emptyList()
        departments = emptyList()
        contactGroups = emptyList()
        departmentMembers = emptyList()
        files = emptyList()
        mails = emptyList()
        mailFolders = emptyList()
        mailAccount = null
        mailMode = "demo"
        mailUnconfigured = false
        tasks = emptyList()
        meetings = emptyList()
        kbDocs = emptyList()
        notifications = emptyList()
        announcements = emptyList()
        announcementsError = null
        backStack.clear()
        route = ScreenRoute("login")
        showNotice("会话已过期，请重新登录")
    }

    // ==================== 导航 ====================
    var route by mutableStateOf(ScreenRoute("splash"))
    private val backStack = mutableStateListOf<ScreenRoute>()
    var notice by mutableStateOf<String?>(null)

    fun navigate(id: String, arg: String? = null, replace: Boolean = false) {
        if (replace) {
            if (backStack.isNotEmpty()) backStack.removeAt(backStack.lastIndex)
        } else {
            backStack.add(route)
        }
        route = ScreenRoute(id, arg)
    }

    fun back() {
        if (backStack.isNotEmpty()) {
            route = backStack.removeAt(backStack.lastIndex)
        }
    }

    fun canGoBack(): Boolean = backStack.isNotEmpty()

    fun switchTab(id: String) {
        backStack.clear()
        route = ScreenRoute(id)
        syncUserData()
    }

    fun showNotice(text: String) {
        notice = text
    }

    fun clearNotice() {
        notice = null
    }

    // ==================== 主题与服务器 ====================
    var themeMode by mutableStateOf(prefs.getString("theme", "light") ?: "light")
        private set

    var language by mutableStateOf(AppLocale.language)
        private set

    var fontScale by mutableStateOf(prefs.getFloat("font_scale", 1.0f))
        private set

    var emojiEffectEnabled by mutableStateOf(prefs.getBoolean("emoji_effect_enabled", true))
        private set

    private var emojiPrefVersion = 0
    private var emojiPrefSaving = 0

    fun updateEmojiEffectEnabled(enabled: Boolean) {
        emojiEffectEnabled = enabled
        prefs.edit().putBoolean("emoji_effect_enabled", enabled).apply()
        emojiPrefVersion += 1
        emojiPrefSaving += 1
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.savePreference(EMOJI_EFFECT_PREF_KEY, enabled) }
            } catch (_: Exception) {
                // 离线时保留本地设置，联网后再次切换会重新写入
            } finally {
                emojiPrefSaving = (emojiPrefSaving - 1).coerceAtLeast(0)
            }
        }
    }

    fun loadEmojiEffectPref() {
        val version = emojiPrefVersion
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) { repo.getPreferences(listOf(EMOJI_EFFECT_PREF_KEY)) }
            }.onSuccess { values ->
                if (version != emojiPrefVersion || emojiPrefSaving > 0) return@onSuccess
                if (values.has(EMOJI_EFFECT_PREF_KEY)) {
                    val enabled = values.optBoolean(EMOJI_EFFECT_PREF_KEY, true)
                    emojiEffectEnabled = enabled
                    prefs.edit().putBoolean("emoji_effect_enabled", enabled).apply()
                }
            }
        }
    }

    fun updateFontScale(scale: Float) {
        val clamped = scale.coerceIn(0.75f, 1.25f)
        fontScale = clamped
        prefs.edit().putFloat("font_scale", clamped).apply()
    }

    fun setTheme(mode: String) {
        themeMode = mode
        prefs.edit().putString("theme", mode).apply()
    }

    fun switchLanguage(code: String) {
        val normalized = if (code == "en-US") "en-US" else "zh-CN"
        language = normalized
        AppLocale.set(normalized)
        prefs.edit().putString("language", normalized).apply()
        showNotice(if (normalized == "en-US") "Language switched to English" else "语言已切换为简体中文")
    }

    val serverUrl: String get() = api.baseUrl

    fun saveServerUrl(url: String): String {
        val previous = api.baseUrl
        val normalized = api.setServerUrl(url)
        if (normalized != previous) {
            TaskReminderScheduler.clear(app)
            clearSharedFiles()
            if (loggedIn) {
                handleSessionExpired()
            } else {
                resetSessionWork()
                clearPendingAuth()
            }
            publicConfig = AuthPublicConfig()
            refreshPublicConfig()
        }
        showNotice("服务器地址已保存：$normalized")
        return normalized
    }

    fun testServer(url: String, onResult: (ServerTestResult) -> Unit) {
        scope.launch {
            val result = withContext(Dispatchers.IO) { api.testServer(url) }
            onResult(result)
        }
    }

    // ==================== 会话与用户 ====================
    var booting by mutableStateOf(true)
        private set
    var loggedIn by mutableStateOf(false)
        private set
    var authBusy by mutableStateOf(false)
        private set
    var me by mutableStateOf<UserSummary?>(null)
        private set
    var meInfo by mutableStateOf<MeInfo?>(null)
        private set
    var roles by mutableStateOf<List<String>>(emptyList())
        private set
    var profile by mutableStateOf<ProfileView?>(null)
        private set
    var publicConfig by mutableStateOf(AuthPublicConfig())
        private set
    var totpStatus by mutableStateOf(TotpStatus())
        private set
    var totpSetup by mutableStateOf<TotpSetup?>(null)
        private set
    var pendingUsername by mutableStateOf("")
        private set
    var pendingPassword by mutableStateOf("")
        private set
    var registerBusy by mutableStateOf(false)
        private set
    var registerMessage by mutableStateOf<String?>(null)
        private set
    var registerError by mutableStateOf<String?>(null)
        private set
    var loginError by mutableStateOf<String?>(null)
        private set
    var totpError by mutableStateOf<String?>(null)
        private set

    fun bootstrap() {
        scope.launch {
            booting = true
            if (api.token.isNullOrBlank()) {
                TaskReminderScheduler.clear(app)
                clearSharedFiles()
                clearPendingAuth()
                loadPublicConfigBlocking()
                booting = false
                route = ScreenRoute("login")
                return@launch
            }
            try {
                val info = withContext(Dispatchers.IO) { repo.fetchMe() }
                meInfo = info
                roles = info.roles
                loadProfileInternal(info.userId)
                loggedIn = true
                lastUserSyncAt = System.currentTimeMillis()
                startRealtime()
                loadInitialData()
                refreshPublicConfig()
                route = ScreenRoute("chats")
            } catch (_: Exception) {
                api.clearSession()
                TaskReminderScheduler.clear(app)
                clearSharedFiles()
                clearPendingAuth()
                loadPublicConfigBlocking()
                route = ScreenRoute("login")
            } finally {
                booting = false
            }
        }
    }

    private suspend fun loadPublicConfigBlocking() {
        try {
            publicConfig = withContext(Dispatchers.IO) { repo.publicConfig() }
        } catch (_: Exception) {
            // 使用默认配置
        }
    }

    fun refreshPublicConfig() {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.publicConfig() } }
                .onSuccess { publicConfig = it }
        }
    }

    fun login(username: String, password: String, totpCode: String? = null) {
        if (authBusy) return
        scope.launch {
            authBusy = true
            loginError = null
            totpError = null
            try {
                val result = withContext(Dispatchers.IO) { repo.login(username, password, totpCode) }
                handleLoginResult(result)
            } catch (e: ApiException) {
                when (e.code) {
                    1003 -> {
                        // 账号已被要求绑定动码令但尚未绑定（或绑定提醒已用完）
                        val msg = e.message ?: "需先绑定动码令"
                        if (route.id == "totp") totpError = msg else loginError = msg
                    }
                    1004 -> {
                        if (totpCode.isNullOrBlank()) {
                            // 密码已通过，服务端要求输入动态口令：进入动码令验证页
                            pendingUsername = username
                            pendingPassword = password
                            totpError = null
                            navigate("totp", replace = true)
                        } else {
                            // 已提交动态口令但校验失败：留在当前页提示错误
                            totpError = e.message
                        }
                    }
                    1011 -> loginError = "账号待管理员审核，请稍后再试"
                    else -> {
                        if (route.id == "totp") totpError = e.message else loginError = e.message
                    }
                }
            } catch (e: Exception) {
                val msg = e.message ?: "网络连接失败"
                if (route.id == "totp") totpError = msg else loginError = msg
            } finally {
                authBusy = false
            }
        }
    }

    fun submitTotp(code: String) {
        login(pendingUsername, pendingPassword, code)
    }

    fun cancelTotpLogin() {
        clearPendingAuth()
        navigate("login", replace = true)
    }

    fun clearPendingAuth() {
        pendingUsername = ""
        pendingPassword = ""
        totpSetup = null
        totpError = null
        qrLoginPrompt = null
    }

    // ==================== 扫码登录确认 ====================

    var qrLoginPrompt by mutableStateOf<QrLoginPrompt?>(null)
        private set

    fun beginQrLogin(token: String) {
        if (!publicConfig.qrLoginEnabled || !loggedIn) {
            showNotice("扫码登录暂未开放")
            return
        }
        val trimmed = token.trim()
        if (trimmed.isBlank()) {
            showNotice("登录二维码无效")
            return
        }
        qrLoginPrompt = QrLoginPrompt(token = trimmed, loading = true)
        scope.launch {
            try {
                val info = withContext(Dispatchers.IO) { repo.scanQrLogin(trimmed) }
                val current = qrLoginPrompt
                if (current != null && current.token == trimmed) {
                    qrLoginPrompt = current.copy(
                        loading = false,
                        info = info,
                        error = null,
                        confirmed = info.status == "confirmed",
                    )
                }
            } catch (e: Exception) {
                val current = qrLoginPrompt
                if (current != null && current.token == trimmed) {
                    qrLoginPrompt = current.copy(loading = false, error = e.message ?: "读取登录请求失败")
                }
            }
        }
    }

    fun confirmQrLogin() {
        val current = qrLoginPrompt ?: return
        val challenge = current.info?.challenge?.takeIf { it.isNotBlank() } ?: return
        if (current.loading || current.confirming || current.confirmed || current.cancelled) return
        qrLoginPrompt = current.copy(confirming = true, error = null)
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.confirmQrLogin(current.token, challenge) }
                val latest = qrLoginPrompt
                if (latest != null && latest.token == current.token) {
                    qrLoginPrompt = latest.copy(confirming = false, confirmed = true, error = null)
                }
            } catch (e: Exception) {
                val latest = qrLoginPrompt
                if (latest != null && latest.token == current.token) {
                    qrLoginPrompt = latest.copy(confirming = false, error = e.message ?: "确认登录失败")
                }
            }
        }
    }

    fun cancelQrLogin() {
        val current = qrLoginPrompt ?: return
        if (current.confirming || current.confirmed) return
        qrLoginPrompt = current.copy(cancelled = true, error = null)
        if (!current.loading && current.info != null) {
            scope.launch {
                runCatching { withContext(Dispatchers.IO) { repo.cancelQrLogin(current.token) } }
            }
        }
    }

    fun clearQrLoginPrompt() {
        qrLoginPrompt = null
    }

    fun clearTotpSetup() {
        totpSetup = null
    }

    private suspend fun handleLoginResult(result: LoginResult) {
        clearPendingAuth()
        TaskReminderScheduler.clear(app)
        clearSharedFiles()
        me = result.user
        roles = result.roles
        meInfo = MeInfo(result.user.id, result.user.username, result.user.department, result.roles, result.expiresAt)
        profile = ProfileView(result.user)
        loggedIn = true
        lastUserSyncAt = System.currentTimeMillis()
        startRealtime()
        if (result.mfaBindRequired) {
            navigate("bind-totp", replace = true)
        } else {
            backStack.clear()
            route = ScreenRoute("chats")
        }
        loadInitialData()
        refreshPublicConfig()
        refreshTotpStatus()
    }

    fun register(username: String, password: String, displayName: String, department: String) {
        if (registerBusy) return
        scope.launch {
            registerBusy = true
            registerError = null
            registerMessage = null
            try {
                val (status, message) = withContext(Dispatchers.IO) {
                    repo.register(username, password, displayName, department)
                }
                registerMessage = if (status == "pending") message.ifBlank { "注册成功，请等待管理员审核" } else message
            } catch (e: ApiException) {
                registerError = e.message
            } catch (e: Exception) {
                registerError = e.message ?: "注册失败"
            } finally {
                registerBusy = false
            }
        }
    }

    fun logout() {
        val revoke = api.detachSessionForLogout()
        handleSessionExpired()
        notice = null
        controllerScope.launch(Dispatchers.IO) {
            runCatching(revoke)
        }
    }

    private suspend fun loadProfileInternal(userId: String) {
        val loaded = runCatching { withContext(Dispatchers.IO) { repo.getProfile(userId) } }.getOrNull()
        if (loaded != null) {
            profile = loaded
            me = loaded.user
            val fresh = loaded.user
            val idx = users.indexOfFirst { it.id == fresh.id }
            if (idx >= 0) {
                users = users.toMutableList().also { it[idx] = fresh }
            }
        } else {
            runCatching { withContext(Dispatchers.IO) { repo.listUsers() } }
                .onSuccess { list ->
                    val found = list.firstOrNull { it.id == userId }
                    if (found != null) me = found
                }
        }
    }

    fun refreshProfile() {
        val uid = meInfo?.userId ?: me?.id ?: return
        scope.launch { loadProfileInternal(uid) }
    }

    private var lastUserSyncAt = 0L

    /** 回到前台或切换主标签时静默同步用户资料与头像 */
    fun syncUserData(force: Boolean = false) {
        if (!loggedIn) return
        val now = System.currentTimeMillis()
        if (!force && now - lastUserSyncAt < 3000L) return
        lastUserSyncAt = now
        val uid = meInfo?.userId ?: me?.id
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.listUsers() } }
                .onSuccess { list ->
                    users = list
                    if (uid != null) list.firstOrNull { it.id == uid }?.let { me = it }
                }
            if (uid != null) loadProfileInternal(uid)
        }
    }

    fun updateProfile(patch: JSONObject) {
        val uid = meInfo?.userId ?: me?.id ?: return
        scope.launch {
            try {
                val updated = withContext(Dispatchers.IO) { repo.updateProfile(uid, patch) }
                profile = updated
                me = updated.user
                showNotice("资料已保存")
                back()
            } catch (e: Exception) {
                showNotice(e.message ?: "保存失败")
            }
        }
    }

    fun changePassword(oldPassword: String, newPassword: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.changePassword(oldPassword, newPassword) }
                showNotice("密码修改成功")
            } catch (e: Exception) {
                showNotice(e.message ?: "密码修改失败")
            }
        }
    }

    fun refreshTotpStatus() {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.totpStatus() } }
                .onSuccess { totpStatus = it }
        }
    }

    fun loadTotpSetup() {
        scope.launch {
            try {
                val setup = withContext(Dispatchers.IO) { repo.totpBind() }
                if (route.id == "bind-totp") totpSetup = setup
            } catch (e: Exception) {
                showNotice(e.message ?: "获取动码令失败")
            }
        }
    }

    fun confirmTotpBind(code: String, onSuccess: () -> Unit) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.totpConfirm(code) }
                showNotice("动码令绑定成功")
                refreshTotpStatus()
                onSuccess()
                backStack.clear()
                route = ScreenRoute("chats")
            } catch (e: Exception) {
                showNotice(e.message ?: "验证码错误")
            }
        }
    }

    // ==================== 实时通道 ====================
    private var wsClient: WsClient? = null
    var wsStatus by mutableStateOf("disconnected")
        private set

    private fun startRealtime() {
        if (wsClient != null) return
        val sessionScope = scope
        val session = api.sessionId()
        val client = WsClient(
            api = api,
            scope = sessionScope,
            onFrame = { frame -> sessionScope.launch { if (api.isSessionCurrent(session)) handleWsFrame(frame) } },
            onStatus = { status -> sessionScope.launch { if (api.isSessionCurrent(session)) wsStatus = status } },
        )
        wsClient = client
        client.start()
    }

    private fun handleWsFrame(frame: WsFrame) {
        when (frame.msgType) {
            "chat" -> {
                val convId = frame.convId
                if (convId.isNotBlank()) {
                    val msg = ChatMessage(
                        msgId = frame.msgId,
                        convId = convId,
                        seq = frame.convSeq,
                        senderId = frame.senderId,
                        payload = parsePayload(frame.payload),
                        ts = frame.ts,
                        clientMsgId = frame.clientMsgId,
                    )
                    appendMessage(msg)
                }
            }
            "notification", "notification_read" -> {
                loadNotifications()
                loadAnnouncements()
            }
            "conversation_event" -> loadConversations()
            "presence" -> {
                val uid = frame.payload.str("user_id")
                val status = frame.payload.str("status", "online")
                if (uid.isNotBlank()) presence = presence + (uid to status)
            }
        }
    }

    // ==================== 会话与消息数据 ====================
    var conversations by mutableStateOf<List<Conversation>>(emptyList())
        private set
    var conversationsLoading by mutableStateOf(false)
        private set
    var messages by mutableStateOf<Map<String, List<ChatMessage>>>(emptyMap())
        private set
    var messagesLoading by mutableStateOf(false)
        private set
    private var historyLoaded by mutableStateOf<Set<String>>(emptySet())
    private var historyLoading by mutableStateOf<Set<String>>(emptySet())

    fun isHistoryLoaded(convId: String): Boolean = convId in historyLoaded
    fun isHistoryLoading(convId: String): Boolean = convId in historyLoading
    var chatSending by mutableStateOf(false)
        private set

    fun loadConversations() {
        scope.launch {
            conversationsLoading = true
            try {
                conversations = withContext(Dispatchers.IO) { repo.listConversations() }
                preloadConversationPreviews()
            } catch (e: Exception) {
                showNotice(e.message ?: "会话加载失败")
            } finally {
                conversationsLoading = false
            }
        }
    }

    private fun preloadConversationPreviews() {
        val targets = conversations.filter { !historyLoaded.contains(it.id) && messages[it.id].isNullOrEmpty() }.take(20)
        if (targets.isEmpty()) return
        scope.launch(Dispatchers.IO) {
            val loaded = mutableMapOf<String, List<ChatMessage>>()
            targets.forEach { conv ->
                runCatching { repo.getHistory(conv.id, limit = 1) }.onSuccess { list ->
                    if (list.isNotEmpty()) loaded[conv.id] = list
                }
            }
            if (loaded.isNotEmpty()) {
                scope.launch(Dispatchers.Main) {
                    val fresh = loaded.filterKeys { !historyLoaded.contains(it) && messages[it].isNullOrEmpty() }
                    if (fresh.isNotEmpty()) messages = messages + fresh
                }
            }
        }
    }

    fun conversationById(id: String?): Conversation? = conversations.firstOrNull { it.id == id }

    fun userById(id: String?): UserSummary? = users.firstOrNull { it.id == id }

    fun groupMembers(conv: Conversation): List<UserSummary> {
        val map = users.associateBy { it.id }
        return conv.members.mapNotNull { id -> map[id] ?: me?.takeIf { it.id == id } }
    }

    fun globalSearchMessages(keyword: String, onResult: (List<Triple<Conversation, ChatMessage, String>>) -> Unit) {
        val q = keyword.trim()
        if (q.isEmpty()) {
            onResult(emptyList())
            return
        }
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                val out = mutableListOf<Triple<Conversation, ChatMessage, String>>()
                conversations.take(10).forEach { conv ->
                    runCatching { repo.searchMessages(conv.id, q) }.onSuccess { list ->
                        list.forEach { msg ->
                            val sender = users.firstOrNull { it.id == msg.senderId }?.name
                                ?: if (msg.senderId == me?.id) "我" else msg.senderId
                            out.add(Triple(conv, msg, sender))
                        }
                    }
                }
                out
            }
            onResult(result)
        }
    }

    var quotedMessage by mutableStateOf<ChatMessage?>(null)

    fun quoteMessage(msg: ChatMessage?) {
        quotedMessage = msg
    }

    fun openFileRef(ref: FileRef) {
        currentFile = FileMeta(ref.fileId, ref.name, ref.size, ref.mime)
        navigate("file-preview", ref.fileId)
    }

    fun openConversation(conv: Conversation) {
        navigate(if (conv.isGroup) "chat-group" else "chat-single", conv.id)
        loadMessages(conv.id)
        val lastSeq = messages[conv.id]?.maxOfOrNull { it.seq } ?: conv.lastSeq
        if (conv.unread > 0 && lastSeq > 0) {
            scope.launch { runCatching { withContext(Dispatchers.IO) { repo.markRead(conv.id, lastSeq) } } }
            conversations = conversations.map { if (it.id == conv.id) it.copy(unread = 0) else it }
        }
    }

    fun loadMessages(convId: String, force: Boolean = false) {
        if (convId in historyLoading) return
        if (!force && convId in historyLoaded) {
            val cachedMax = messages[convId]?.maxOfOrNull { it.seq } ?: 0L
            val latestSeq = conversationById(convId)?.lastSeq ?: 0L
            if (latestSeq <= cachedMax) return
        }
        historyLoading = historyLoading + convId
        if (route.arg == convId) messagesLoading = true
        scope.launch {
            try {
                val list = withContext(Dispatchers.IO) { repo.getHistory(convId) }
                val recalledIds = list.mapNotNull { it.payload.recallMsgId.takeIf(String::isNotBlank) }.toSet()
                val visible = list
                    .filterNot { hiddenMessageKeys.contains("$convId|${it.msgId}") || it.msgId in recalledIds }
                    .distinctBy { it.msgId }
                messages = messages + (convId to visible.sortedBy { it.seq })
                historyLoaded = historyLoaded + convId
            } catch (e: Exception) {
                showNotice(e.message ?: "消息加载失败")
            } finally {
                historyLoading = historyLoading - convId
                if (route.arg == convId) messagesLoading = false
            }
        }
    }

    private fun appendMessage(msg: ChatMessage) {
        if (hiddenMessageKeys.contains("${msg.convId}|${msg.msgId}")) return
        val current = messages[msg.convId].orEmpty()
        if (current.any { it.msgId == msg.msgId || (msg.clientMsgId.isNotBlank() && it.clientMsgId == msg.clientMsgId) }) return
        val next = if (msg.payload.recallMsgId.isNotBlank()) {
            current.filterNot { it.msgId == msg.payload.recallMsgId } + msg
        } else {
            current + msg
        }
        messages = messages + (msg.convId to next.distinctBy { it.msgId }.sortedBy { it.seq })
        val isCurrent = route.arg == msg.convId
        val isOwn = msg.senderId == me?.id
        conversations = conversations.map { conv ->
            if (conv.id == msg.convId) conv.copy(
                lastMsgTs = maxOf(conv.lastMsgTs, msg.ts),
                lastSeq = maxOf(conv.lastSeq, msg.seq),
                unread = if (isCurrent || isOwn) 0 else conv.unread + 1,
            ) else conv
        }
        if (isCurrent || isOwn) {
            scope.launch {
                runCatching { withContext(Dispatchers.IO) { repo.markRead(msg.convId, msg.seq) } }
            }
        }
    }

    fun sendText(convId: String, text: String) {
        val trimmed = text.trim()
        if (trimmed.isEmpty() || chatSending) return
        val quote = quotedMessage
        scope.launch {
            chatSending = true
            try {
                val payload = JSONObject().put("text", trimmed)
                if (quote != null) {
                    val senderName = userById(quote.senderId)?.name ?: if (quote.senderId == me?.id) "我" else "成员"
                    val quoteText = when {
                        quote.payload.location != null -> "[位置] ${quote.payload.location?.name?.ifBlank { quote.payload.location?.address }.orEmpty()}"
                        quote.payload.voice != null -> "[语音]"
                        quote.payload.file != null -> quote.payload.file?.name ?: "消息"
                        else -> quote.payload.text.ifBlank { "消息" }
                    }
                    payload.put("quote", JSONObject().apply {
                        put("msg_id", quote.msgId)
                        put("sender_id", quote.senderId)
                        put("sender_name", senderName)
                        put("text", quoteText)
                    })
                }
                val sent = withContext(Dispatchers.IO) { repo.sendMessage(convId, payload) }
                quotedMessage = null
                appendMessage(sent)
            } catch (e: Exception) {
                showNotice(e.message ?: "消息发送失败")
            } finally {
                chatSending = false
            }
        }
    }

    private fun sanitizeUploadName(raw: String?): String {
        val base = raw.orEmpty()
            .replace('\\', '/')
            .substringAfterLast('/')
            .replace("\u0000", "")
            .trim()
            .take(200)
        return base.takeIf { it.isNotEmpty() && it != "." && it != ".." } ?: "upload.bin"
    }

    private fun createUploadTempFile(): File = File.createTempFile("upload_", ".tmp", app.cacheDir)

    fun sendPickedFile(uri: Uri, convId: String) {
        scope.launch {
            uploadProgress = "上传中…"
            try {
                val meta = withContext(Dispatchers.IO) {
                    val resolver = app.contentResolver
                    val displayName = sanitizeUploadName(
                        resolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                            if (cursor.moveToFirst()) cursor.getString(0) else null
                        },
                    )
                    val tmp = createUploadTempFile()
                    try {
                        resolver.openInputStream(uri)?.use { input ->
                            tmp.outputStream().use { output -> input.copyTo(output) }
                        } ?: error("无法读取所选文件")
                        repo.uploadFile(tmp, resolver.getType(uri) ?: "application/octet-stream", convId, displayName)
                    } finally {
                        tmp.delete()
                    }
                }
                uploadProgress = null
                val payload = JSONObject().put(
                    "file",
                    JSONObject().apply {
                        put("file_id", meta.fileId)
                        put("name", meta.name)
                        put("size", meta.size)
                        put("mime", meta.mime)
                    },
                )
                val sent = withContext(Dispatchers.IO) { repo.sendMessage(convId, payload) }
                appendMessage(sent)
            } catch (e: Exception) {
                uploadProgress = null
                showNotice(e.message ?: "文件发送失败")
            }
        }
    }

    fun sendLocalFile(convId: String, file: File, mime: String, deleteAfter: Boolean = true) {
        scope.launch {
            uploadProgress = "上传中…"
            try {
                val meta = withContext(Dispatchers.IO) {
                    repo.uploadFile(file, mime.ifBlank { "application/octet-stream" }, convId)
                }
                uploadProgress = null
                val payload = JSONObject().put(
                    "file",
                    JSONObject().apply {
                        put("file_id", meta.fileId)
                        put("name", meta.name)
                        put("size", meta.size)
                        put("mime", meta.mime)
                    },
                )
                val sent = withContext(Dispatchers.IO) { repo.sendMessage(convId, payload) }
                appendMessage(sent)
            } catch (e: Exception) {
                uploadProgress = null
                showNotice(e.message ?: "文件发送失败")
            } finally {
                if (deleteAfter) runCatching { file.delete() }
            }
        }
    }

    fun sendFileMessage(convId: String, fileMeta: FileMeta) {
        scope.launch {
            try {
                val payload = JSONObject().put(
                    "file",
                    JSONObject().apply {
                        put("file_id", fileMeta.fileId)
                        put("name", fileMeta.name)
                        put("size", fileMeta.size)
                        put("mime", fileMeta.mime)
                    },
                )
                val sent = withContext(Dispatchers.IO) { repo.sendMessage(convId, payload) }
                appendMessage(sent)
            } catch (e: Exception) {
                showNotice(e.message ?: "文件发送失败")
            }
        }
    }

    fun sendVoiceFile(convId: String, file: File, durationSec: Int) {
        scope.launch {
            chatSending = true
            uploadProgress = "语音发送中…"
            try {
                val meta = withContext(Dispatchers.IO) {
                    repo.uploadFile(file, "audio/mp4", convId)
                }
                val payload = JSONObject()
                    .put(
                        "file",
                        JSONObject().apply {
                            put("file_id", meta.fileId)
                            put("name", meta.name)
                            put("size", meta.size)
                            put("mime", meta.mime.ifBlank { "audio/mp4" })
                        },
                    )
                    .put("voice", JSONObject().put("duration", maxOf(1, durationSec)))
                val sent = withContext(Dispatchers.IO) { repo.sendMessage(convId, payload) }
                appendMessage(sent)
            } catch (e: Exception) {
                showNotice(e.message ?: "语音发送失败")
            } finally {
                uploadProgress = null
                chatSending = false
                runCatching { file.delete() }
            }
        }
    }

    fun sendLocation(convId: String, lat: Double, lng: Double, name: String, address: String) {
        if (chatSending) return
        scope.launch {
            chatSending = true
            try {
                val title = name.ifBlank { address.ifBlank { "当前位置" } }
                val payload = JSONObject()
                    .put("text", "位置：$title")
                    .put(
                        "location",
                        JSONObject().apply {
                            put("lat", lat)
                            put("lng", lng)
                            put("name", name)
                            put("address", address)
                        },
                    )
                val sent = withContext(Dispatchers.IO) { repo.sendMessage(convId, payload) }
                appendMessage(sent)
            } catch (e: Exception) {
                showNotice(e.message ?: "位置发送失败")
            } finally {
                chatSending = false
            }
        }
    }

    // ==================== 语音播放（全局单实例） ====================
    var playingVoiceId by mutableStateOf<String?>(null)
        private set
    var loadingVoiceId by mutableStateOf<String?>(null)
        private set
    var voiceProgress by mutableStateOf(0f)
        private set
    private var voicePlayer: MediaPlayer? = null
    private var voiceFocusRequest: AudioFocusRequest? = null
    private var voicePlaybackToken = 0
    private var voiceProgressJob: Job? = null

    fun toggleVoiceMessage(msgId: String, fileId: String) {
        if (playingVoiceId == msgId || loadingVoiceId == msgId) {
            stopVoicePlayback()
            return
        }
        stopVoicePlayback()
        val token = ++voicePlaybackToken
        loadingVoiceId = msgId
        downloadFileUrl(fileId) { url ->
            if (token != voicePlaybackToken) return@downloadFileUrl
            if (url == null) {
                loadingVoiceId = null
                showNotice("语音播放失败")
                return@downloadFileUrl
            }
            runCatching {
                val attrs = AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                    .build()
                val mp = MediaPlayer()
                mp.setAudioAttributes(attrs)
                mp.setDataSource(url)
                mp.setOnPreparedListener { prepared ->
                    if (token != voicePlaybackToken) {
                        runCatching { prepared.release() }
                        return@setOnPreparedListener
                    }
                    loadingVoiceId = null
                    playingVoiceId = msgId
                    voiceProgress = 0f
                    val audioManager = app.getSystemService(AudioManager::class.java)
                    val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
                        .setAudioAttributes(attrs)
                        .setOnAudioFocusChangeListener(
                            { change ->
                                if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) {
                                    stopVoicePlayback()
                                }
                            },
                            Handler(Looper.getMainLooper()),
                        )
                        .build()
                    voiceFocusRequest = request
                    audioManager?.requestAudioFocus(request)
                    runCatching { prepared.start() }
                    startVoiceProgressLoop(token, prepared)
                }
                mp.setOnCompletionListener { completed ->
                    if (voicePlayer === completed) {
                        finishVoicePlayback(completed)
                    } else {
                        runCatching { completed.release() }
                    }
                }
                mp.setOnErrorListener { failed, _, _ ->
                    if (voicePlayer === failed) {
                        finishVoicePlayback(failed)
                    } else {
                        runCatching { failed.release() }
                    }
                    showNotice("语音播放失败")
                    true
                }
                voicePlayer = mp
                mp.prepareAsync()
            }.onFailure {
                if (token == voicePlaybackToken) {
                    loadingVoiceId = null
                    playingVoiceId = null
                    voicePlayer?.let { runCatching { it.release() } }
                    voicePlayer = null
                    abandonVoiceFocus()
                    showNotice("语音播放失败")
                }
            }
        }
    }

    private fun startVoiceProgressLoop(token: Int, mp: MediaPlayer) {
        voiceProgressJob?.cancel()
        voiceProgressJob = scope.launch {
            while (isActive && token == voicePlaybackToken) {
                val duration = runCatching { mp.duration }.getOrDefault(0)
                val position = runCatching { mp.currentPosition }.getOrDefault(0)
                if (duration > 0) {
                    voiceProgress = (position.toFloat() / duration.toFloat()).coerceIn(0f, 1f)
                }
                delay(100)
            }
        }
    }

    private fun finishVoicePlayback(mp: MediaPlayer) {
        voiceProgressJob?.cancel()
        voiceProgressJob = null
        runCatching { mp.release() }
        if (voicePlayer === mp) voicePlayer = null
        abandonVoiceFocus()
        playingVoiceId = null
        loadingVoiceId = null
        voiceProgress = 0f
    }

    fun stopVoicePlayback() {
        voicePlaybackToken += 1
        voiceProgressJob?.cancel()
        voiceProgressJob = null
        val mp = voicePlayer
        voicePlayer = null
        if (mp != null) {
            runCatching { mp.stop() }
            runCatching { mp.release() }
        }
        abandonVoiceFocus()
        playingVoiceId = null
        loadingVoiceId = null
        voiceProgress = 0f
    }

    private fun abandonVoiceFocus() {
        val request = voiceFocusRequest ?: return
        voiceFocusRequest = null
        app.getSystemService(AudioManager::class.java)?.abandonAudioFocusRequest(request)
    }

    fun deleteMessageLocally(convId: String, msgId: String) {
        deleteMessagesLocally(convId, setOf(msgId))
    }

    fun deleteMessagesLocally(convId: String, msgIds: Set<String>) {
        if (msgIds.isEmpty()) return
        msgIds.forEach { hiddenMessageKeys.add("$convId|$it") }
        prefs.edit().putStringSet("hidden_message_keys", hiddenMessageKeys).apply()
        messages = messages + (convId to messages[convId].orEmpty().filterNot { msgIds.contains(it.msgId) })
        showNotice(if (msgIds.size == 1) "消息已删除" else "已删除 ${msgIds.size} 条消息")
    }

    fun recallMessage(convId: String, msgId: String) {
        scope.launch {
            try {
                val updated = withContext(Dispatchers.IO) { repo.recallMessage(convId, msgId) }
                val list = messages[convId].orEmpty()
                    .filterNot { it.msgId == msgId || it.msgId == updated.msgId } + updated
                messages = messages + (convId to list.distinctBy { it.msgId }.sortedBy { it.seq })
            } catch (e: Exception) {
                showNotice(e.message ?: "撤回失败")
            }
        }
    }

    fun forwardMessage(targetConvId: String, payload: MsgPayload) {
        forwardMessages(targetConvId, listOf(payload))
    }

    fun forwardMessages(targetConvId: String, payloads: List<MsgPayload>) {
        if (payloads.isEmpty()) return
        scope.launch {
            try {
                payloads.forEach { payload ->
                    val json = JSONObject().apply {
                        if (payload.text.isNotBlank()) put("text", payload.text)
                        payload.file?.let { f ->
                            put("file", JSONObject().apply {
                                put("file_id", f.fileId)
                                put("name", f.name)
                                put("size", f.size)
                                put("mime", f.mime)
                            })
                        }
                        payload.voice?.let { v ->
                            put("voice", JSONObject().put("duration", v.duration))
                        }
                        payload.location?.let { l ->
                            put("location", JSONObject().apply {
                                put("lat", l.lat)
                                put("lng", l.lng)
                                put("name", l.name)
                                put("address", l.address)
                            })
                        }
                        payload.meetingInvite?.let { m ->
                            put("meeting_invite", JSONObject().apply {
                                put("meeting_id", m.meetingId)
                                put("title", m.title)
                                put("start_at", m.startAt)
                                put("end_at", m.endAt)
                                put("organizer_name", m.organizerName)
                                put("location_type", m.locationType)
                                put("location", m.location)
                            })
                        }
                        put("forward", JSONObject().put("from_title", "转发的消息"))
                    }
                    val sent = withContext(Dispatchers.IO) { repo.sendMessage(targetConvId, json) }
                    appendMessage(sent)
                }
                showNotice(if (payloads.size > 1) "已转发 ${payloads.size} 条消息" else "已转发")
            } catch (e: Exception) {
                showNotice(e.message ?: "转发失败")
            }
        }
    }

    fun searchMessages(convId: String, keyword: String, onResult: (List<ChatMessage>) -> Unit) {
        scope.launch {
            val result = runCatching { withContext(Dispatchers.IO) { repo.searchMessages(convId, keyword) } }
                .getOrDefault(emptyList())
            onResult(result)
        }
    }

    fun createGroup(title: String, memberIds: List<String>, onCreated: (Conversation) -> Unit = {}) {
        scope.launch {
            try {
                val conv = withContext(Dispatchers.IO) { repo.createGroup(title, memberIds) }
                loadConversations()
                showNotice("群聊已创建")
                onCreated(conv)
            } catch (e: Exception) {
                showNotice(e.message ?: "创建群聊失败")
            }
        }
    }

    fun createDm(peerId: String) {
        scope.launch {
            try {
                val conv = withContext(Dispatchers.IO) { repo.createDm(peerId) }
                loadConversations()
                navigate(if (conv.isGroup) "chat-group" else "chat-single", conv.id)
                loadMessages(conv.id)
            } catch (e: Exception) {
                showNotice(e.message ?: "创建会话失败")
            }
        }
    }

    fun renameGroup(convId: String, title: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.renameGroup(convId, title) }
                loadConversations()
                showNotice("群名称已修改")
            } catch (e: Exception) {
                showNotice(e.message ?: "修改失败")
            }
        }
    }

    fun setAnnouncement(convId: String, text: String?) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.setAnnouncement(convId, text) }
                loadConversations()
                showNotice(if (text == null) "公告已清空" else "公告已更新")
            } catch (e: Exception) {
                showNotice(e.message ?: "更新公告失败")
            }
        }
    }

    fun inviteMembers(convId: String, userIds: List<String>) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.inviteGroupMembers(convId, userIds) }
                loadConversations()
                showNotice("已邀请成员")
            } catch (e: Exception) {
                showNotice(e.message ?: "邀请失败")
            }
        }
    }

    fun removeMember(convId: String, userId: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.removeGroupMember(convId, userId) }
                loadConversations()
                showNotice("成员已移除")
            } catch (e: Exception) {
                showNotice(e.message ?: "移除失败")
            }
        }
    }

    fun leaveGroup(convId: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.leaveGroup(convId) }
                loadConversations()
                back()
                showNotice("已退出群聊")
            } catch (e: Exception) {
                showNotice(e.message ?: "退出失败")
            }
        }
    }

    fun transferOwner(convId: String, userId: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.transferOwner(convId, userId) }
                loadConversations()
                showNotice("群主已转让")
            } catch (e: Exception) {
                showNotice(e.message ?: "转让失败")
            }
        }
    }

    fun setGroupAdmin(convId: String, userId: String, add: Boolean) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.setGroupAdmin(convId, userId, add) }
                loadConversations()
                showNotice(if (add) "已设为管理员" else "已取消管理员")
            } catch (e: Exception) {
                showNotice(e.message ?: "操作失败")
            }
        }
    }

    // ==================== 通讯录 ====================
    var users by mutableStateOf<List<UserSummary>>(emptyList())
        private set
    var presence by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    var contactGroups by mutableStateOf<List<ContactGroup>>(emptyList())
        private set
    var departments by mutableStateOf<List<DepartmentNode>>(emptyList())
        private set
    var departmentMembers by mutableStateOf<List<UserSummary>>(emptyList())
        private set
    var contactsLoading by mutableStateOf(false)
        private set
    var currentCard by mutableStateOf<ProfileView?>(null)
        private set

    fun loadContacts() {
        scope.launch {
            contactsLoading = true
            try {
                val loadedUsers = withContext(Dispatchers.IO) { repo.listUsers() }
                users = loadedUsers
                runCatching { withContext(Dispatchers.IO) { repo.fetchPresence() } }
                    .onSuccess { presence = it }
                runCatching { withContext(Dispatchers.IO) { repo.listContactGroups() } }
                    .onSuccess { contactGroups = it }
                runCatching { withContext(Dispatchers.IO) { repo.getDepartmentTree() } }
                    .onSuccess { departments = it }
            } catch (e: Exception) {
                showNotice(e.message ?: "通讯录加载失败")
            } finally {
                contactsLoading = false
            }
        }
    }

    fun loadUserCard(userId: String) {
        scope.launch {
            try {
                currentCard = withContext(Dispatchers.IO) { repo.getUserCard(userId) }
            } catch (e: Exception) {
                showNotice(e.message ?: "联系人资料加载失败")
            }
        }
    }

    fun loadDepartmentMembers(departmentId: String) {
        scope.launch {
            try {
                departmentMembers = withContext(Dispatchers.IO) { repo.getDepartmentMembers(departmentId) }
            } catch (e: Exception) {
                showNotice(e.message ?: "部门成员加载失败")
            }
        }
    }

    fun createContactGroup(name: String) {
        scope.launch {
            try {
                val created = withContext(Dispatchers.IO) { repo.createContactGroup(name) }
                contactGroups = contactGroups + created
                showNotice("分组已创建")
            } catch (e: Exception) {
                showNotice(e.message ?: "创建分组失败")
            }
        }
    }

    // ==================== 文件 ====================
    var files by mutableStateOf<List<FileMeta>>(emptyList())
        private set
    var filesLoading by mutableStateOf(false)
        private set
    var currentFile by mutableStateOf<FileMeta?>(null)
        private set
    var uploadProgress by mutableStateOf<String?>(null)
        private set

    fun loadFiles(query: String = "") {
        scope.launch {
            filesLoading = true
            try {
                files = withContext(Dispatchers.IO) { repo.listFiles(query) }
                    .filterNot { it.mime.startsWith("audio/") || it.name.startsWith("voice_", ignoreCase = true) }
            } catch (e: Exception) {
                showNotice(e.message ?: "文件加载失败")
            } finally {
                filesLoading = false
            }
        }
    }

    fun uploadPickedFile(uri: Uri, onDone: () -> Unit = {}) {
        scope.launch {
            uploadProgress = "上传中…"
            try {
                val meta = withContext(Dispatchers.IO) {
                    val resolver = app.contentResolver
                    val displayName = sanitizeUploadName(
                        resolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
                            if (cursor.moveToFirst()) cursor.getString(0) else null
                        },
                    )
                    val tmp = createUploadTempFile()
                    try {
                        resolver.openInputStream(uri)?.use { input ->
                            tmp.outputStream().use { output -> input.copyTo(output) }
                        } ?: error("无法读取所选文件")
                        repo.uploadFile(tmp, resolver.getType(uri) ?: "application/octet-stream", null, displayName)
                    } finally {
                        tmp.delete()
                    }
                }
                uploadProgress = null
                showNotice("已上传：${meta.name}")
                loadFiles()
                onDone()
            } catch (e: Exception) {
                uploadProgress = null
                showNotice(e.message ?: "上传失败")
            }
        }
    }

    fun openFile(meta: FileMeta) {
        currentFile = meta
        navigate("file-preview", meta.fileId)
    }

    fun loadFileMeta(fileId: String) {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.getFileMeta(fileId) } }
                .onSuccess { currentFile = it }
        }
    }

    fun deleteFile(fileId: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.deleteFile(fileId) }
                files = files.filterNot { it.fileId == fileId }
                showNotice("文件已删除")
            } catch (e: Exception) {
                showNotice(e.message ?: "删除失败")
            }
        }
    }

    suspend fun resolveDownloadUrl(fileId: String): String? {
        val url = runCatching { withContext(Dispatchers.IO) { repo.getDownloadTicket(fileId) } }.getOrNull()
        val resolved = url?.let { if (it.startsWith("http")) it else api.baseUrl + it } ?: return null
        if (!api.isValidGatewayUrl(resolved, "/api/v1/files/")) return null
        return resolved
    }

    fun downloadFileUrl(fileId: String, onResult: (String?) -> Unit) {
        scope.launch {
            onResult(resolveDownloadUrl(fileId))
        }
    }

    fun downloadFile(fileId: String, fileName: String, onResult: (File?) -> Unit) {
        scope.launch {
            val session = api.sessionId()
            val url = resolveDownloadUrl(fileId)
            if (!api.isSessionCurrent(session) || !loggedIn) return@launch
            if (url == null) {
                showNotice("获取下载地址失败")
                onResult(null)
                return@launch
            }
            val saved = downloadForSharing(session, "files", fileName) { target ->
                api.downloadUrlToFile(url, target, MAX_DOWNLOAD_BYTES)
            }
            if (!api.isSessionCurrent(session) || !loggedIn) return@launch
            if (saved == null) showNotice("下载失败")
            onResult(saved)
        }
    }

    suspend fun downloadMailAttachment(path: String, name: String, limit: Long): File? {
        val session = api.sessionId()
        return downloadForSharing(session, "mail", name) { target ->
            api.downloadPathToFile(path, target, limit)
        }
    }

    private suspend fun downloadForSharing(
        session: Long, category: String, name: String, download: (File) -> Long,
    ): File? {
        if (!loggedIn || !api.isSessionCurrent(session)) return null
        val staging = runCatching { File.createTempFile("attachment_", ".tmp", app.cacheDir) }.getOrNull() ?: return null
        try {
            withContext(Dispatchers.IO) { download(staging) }
            if (!loggedIn || !api.isSessionCurrent(session)) return null
            val target = prepareSharedFile(category, name)
            return if (staging.renameTo(target)) target else null
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (_: Exception) {
            return null
        } finally {
            staging.delete()
        }
    }

    private fun mailAccountKey(): String {
        val email = mailAccount?.email?.trim()?.lowercase().orEmpty()
        return if (email.isBlank()) "default" else Integer.toHexString(email.hashCode())
    }

    fun prepareSharedFile(category: String, fileName: String): File {
        val safe = sanitizeFileName(fileName, "file_${System.currentTimeMillis()}")
        val dir = File(app.cacheDir, "shared/$category/${mailAccountKey()}/${UUID.randomUUID()}")
        dir.mkdirs()
        return File(dir, "${System.currentTimeMillis()}_$safe")
    }

    fun cleanupSharedFiles(maxAgeMs: Long = SHARED_FILE_RETENTION_MS) {
        val root = File(app.cacheDir, "shared")
        if (!root.exists()) return
        val now = System.currentTimeMillis()
        runCatching {
            root.walkBottomUp().forEach { file ->
                if (file.isFile) {
                    val category = file.relativeTo(root).invariantSeparatorsPath.substringBefore('/')
                    val retention = if (category == "camera") CAMERA_TEMP_RETENTION_MS else maxAgeMs
                    if (file.lastModified() < now - retention) file.delete()
                }
                if (file.isDirectory && file != root && file.list()?.isEmpty() == true) file.delete()
            }
        }
    }

    fun clearSharedFiles() {
        val root = File(app.cacheDir, "shared")
        runCatching {
            root.walkTopDown().filter { it.isFile }.forEach {
                val uri = androidx.core.content.FileProvider.getUriForFile(app, "${app.packageName}.fileprovider", it)
                app.revokeUriPermission(uri, android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
        }
        runCatching { root.deleteRecursively() }
    }

    // ==================== 邮件 ====================
    var mailFolders by mutableStateOf<List<MailFolder>>(emptyList())
        private set
    var mailFolder by mutableStateOf("inbox")
        private set
    var mails by mutableStateOf<List<MailSummary>>(emptyList())
        private set
    var mailLoading by mutableStateOf(false)
        private set
    var currentMail by mutableStateOf<MailMessage?>(null)
        private set
    var mailError by mutableStateOf<String?>(null)
        private set
    var mailMode by mutableStateOf("demo")
        private set
    var mailUnconfigured by mutableStateOf(false)
        private set
    var mailAccount by mutableStateOf<MailAccount?>(null)
        private set
    var mailAccountLoading by mutableStateOf(false)
        private set
    var mailAccountError by mutableStateOf<String?>(null)
        private set

    private fun isMailNotConfigured(e: Exception): Boolean =
        e is ApiException && (e.code == 5005 || e.httpStatus == 409)

    fun loadMailAccount() {
        scope.launch {
            mailAccountLoading = true
            mailAccountError = null
            try {
                mailAccount = withContext(Dispatchers.IO) { repo.getMailAccount() }
            } catch (e: Exception) {
                mailAccountError = e.message ?: "邮箱配置加载失败"
            } finally {
                mailAccountLoading = false
            }
        }
    }

    fun applyMailAccount(account: MailAccount?) {
        mailAccount = account
        mailAccountError = null
        mailUnconfigured = when {
            account?.configured == true -> false
            mailMode == "bridge" -> true
            else -> false
        }
    }

    fun loadMailFolders() {
        scope.launch {
            try {
                val view = withContext(Dispatchers.IO) { repo.listMailFolders() }
                mailFolders = view.folders
                mailMode = view.mode
                mailUnconfigured = false
                mailError = null
            } catch (e: Exception) {
                if (isMailNotConfigured(e)) {
                    mailFolders = emptyList()
                    mailMode = "bridge"
                    mailUnconfigured = true
                    mailError = null
                } else {
                    mailError = e.message ?: "邮箱服务未配置"
                }
            }
        }
    }

    fun loadMails(folder: String = mailFolder, query: String = "") {
        mailFolder = folder
        scope.launch {
            mailLoading = true
            mailError = null
            try {
                mails = withContext(Dispatchers.IO) { repo.listMailMessages(folder, query) }
                if (mailMode == "bridge") mailUnconfigured = false
            } catch (e: Exception) {
                if (isMailNotConfigured(e)) {
                    mails = emptyList()
                    mailMode = "bridge"
                    mailUnconfigured = true
                    mailError = null
                } else {
                    mailError = e.message ?: "邮件加载失败"
                }
            } finally {
                mailLoading = false
            }
        }
    }

    fun openMail(id: String) {
        navigate("mail-read", id)
        loadMailDetail(id)
    }

    fun loadMailDetail(id: String) {
        scope.launch {
            currentMail = null
            try {
                currentMail = withContext(Dispatchers.IO) { repo.getMailMessage(id) }
            } catch (e: Exception) {
                mailError = e.message ?: "邮件读取失败"
            }
        }
    }

    fun sendMail(to: String, subject: String, body: String, cc: String = "", onDone: () -> Unit = {}) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.sendMail(to.split(",", ";").map { it.trim() }.filter { it.isNotEmpty() }, subject, body) }
                showNotice(if (cc.isNotBlank()) "邮件已发送（当前服务端未启用抄送，抄送人未提交）" else "邮件已发送")
                onDone()
            } catch (e: Exception) {
                showNotice(e.message ?: "发送失败")
            }
        }
    }

    fun setMailFlagged(id: String, flagged: Boolean) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.setMailFlagged(id, flagged) }
                mails = mails.map { if (it.id == id) it.copy(flagged = flagged) else it }
                currentMail?.let { if (it.summary.id == id) currentMail = it.copy(summary = it.summary.copy(flagged = flagged)) }
            } catch (e: Exception) {
                showNotice(e.message ?: "操作失败")
            }
        }
    }

    fun deleteMail(id: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.deleteMail(id) }
                mails = mails.filterNot { it.id == id }
                back()
                showNotice("邮件已删除")
            } catch (e: Exception) {
                showNotice(e.message ?: "删除失败")
            }
        }
    }

    // ==================== 待办 ====================
    var tasks by mutableStateOf<List<TaskItem>>(emptyList())
        private set
    var tasksLoading by mutableStateOf(false)
        private set
    var taskScope by mutableStateOf("all")
        private set
    var currentTask by mutableStateOf<TaskItem?>(null)
        private set

    private fun reminderOwner(): String = "${api.baseUrl}|${me?.id ?: meInfo?.userId.orEmpty()}"

    fun loadTasks(scopeFilter: String = taskScope, status: String? = null) {
        taskScope = scopeFilter
        scope.launch {
            tasksLoading = true
            try {
                val session = api.sessionId()
                val owner = reminderOwner()
                val results = withContext(Dispatchers.IO) { repo.listTasks(scopeFilter, status) }
                if (!loggedIn || !api.isSessionCurrent(session)) return@launch
                tasks = results
                TaskReminderScheduler.sync(app, tasks, owner)
            } catch (e: Exception) {
                showNotice(e.message ?: "待办加载失败")
            } finally {
                tasksLoading = false
            }
        }
    }

    fun updateCurrentTask(task: TaskItem) {
        currentTask = task
    }

    fun loadTaskDetail(id: String) {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.getTask(id) } }
                .onSuccess { currentTask = it }
        }
    }

    fun openTask(id: String) {
        navigate("todo-detail", id)
        currentTask = tasks.firstOrNull { it.id == id }
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.getTask(id) } }
                .onSuccess { currentTask = it }
        }
    }

    fun saveTask(
        id: String?,
        title: String,
        description: String,
        priority: String,
        assigneeId: String,
        dueAt: Long?,
        remindBeforeMin: Int? = null,
        onDone: () -> Unit = {},
    ) {
        scope.launch {
            try {
                val saved = if (id == null) {
                    withContext(Dispatchers.IO) {
                        repo.createTask(title, description, priority, assigneeId, dueAt, remindBeforeMin)
                    }
                } else {
                    val patch = JSONObject().apply {
                        put("title", title)
                        put("description", description)
                        put("priority", priority)
                        put("assignee_id", assigneeId)
                        if (dueAt != null) put("due_at", dueAt) else put("due_at", JSONObject.NULL)
                        if (remindBeforeMin != null) put("remind_before_min", remindBeforeMin)
                    }
                    withContext(Dispatchers.IO) { repo.patchTask(id, patch) }
                }
                currentTask = saved
                loadTasks()
                showNotice(if (id == null) "待办已创建" else "待办已更新")
                onDone()
            } catch (e: Exception) {
                showNotice(e.message ?: "保存失败")
            }
        }
    }

    fun toggleTaskDone(task: TaskItem) {
        scope.launch {
            try {
                val updated = withContext(Dispatchers.IO) {
                    repo.patchTask(task.id, JSONObject().put("status", if (task.status == "done") "todo" else "done"))
                }
                tasks = tasks.map { if (it.id == updated.id) updated else it }
                if (currentTask?.id == updated.id) currentTask = updated
                TaskReminderScheduler.sync(app, tasks, reminderOwner())
            } catch (e: Exception) {
                showNotice(e.message ?: "更新失败")
            }
        }
    }

    fun deleteTask(id: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.deleteTask(id) }
                tasks = tasks.filterNot { it.id == id }
                TaskReminderScheduler.sync(app, tasks, reminderOwner())
                back()
                showNotice("待办已删除")
            } catch (e: Exception) {
                showNotice(e.message ?: "删除失败")
            }
        }
    }

    fun commentTask(id: String, text: String) {
        scope.launch {
            try {
                val updated = withContext(Dispatchers.IO) { repo.addTaskComment(id, text) }
                currentTask = updated
                tasks = tasks.map { if (it.id == updated.id) updated else it }
            } catch (e: Exception) {
                showNotice(e.message ?: "评论失败")
            }
        }
    }

    // ==================== 会议 ====================
    var meetings by mutableStateOf<List<Meeting>>(emptyList())
        private set
    var meetingsLoading by mutableStateOf(false)
        private set
    var joinTicket by mutableStateOf<JoinTicket?>(null)
        private set
    var currentMeeting by mutableStateOf<Meeting?>(null)
        private set

    fun loadMeetings() {
        scope.launch {
            meetingsLoading = true
            try {
                meetings = withContext(Dispatchers.IO) { repo.listMeetings() }
            } catch (e: Exception) {
                showNotice(e.message ?: "会议加载失败")
            } finally {
                meetingsLoading = false
            }
        }
    }

    fun scheduleMeeting(
        title: String,
        agenda: String,
        startAt: Long,
        endAt: Long,
        locationType: String,
        location: String,
        participantIds: List<String>,
        onDone: () -> Unit = {},
    ) {
        scope.launch {
            try {
                val self = me ?: UserSummary("", "", "我", "")
                val organizer = MeetingPerson(self.id, self.name, self.avatarColor)
                val people = participantIds.mapNotNull { uid ->
                    users.firstOrNull { it.id == uid }?.let { MeetingPerson(it.id, it.name, it.avatarColor) }
                }
                val created = withContext(Dispatchers.IO) {
                    repo.createMeeting(
                        title, agenda, startAt, endAt, locationType, location, organizer, people,
                    )
                }
                meetings = listOf(created) + meetings
                showNotice("会议已预约")
                onDone()
            } catch (e: Exception) {
                showNotice(e.message ?: "预约失败")
            }
        }
    }

    fun cancelMeeting(id: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.cancelMeeting(id) }
                meetings = meetings.map { if (it.id == id) it.copy(status = "cancelled") else it }
                showNotice("会议已取消")
            } catch (e: Exception) {
                showNotice(e.message ?: "取消失败")
            }
        }
    }

    fun rsvpMeeting(id: String, status: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.rsvpMeeting(id, status) }
                showNotice(if (status == "accepted") "已接受会议邀请" else "已拒绝会议邀请")
            } catch (e: Exception) {
                showNotice(e.message ?: "操作失败")
            }
        }
    }

    fun joinMeeting(meeting: Meeting) {
        currentMeeting = meeting
        navigate("meeting-room", meeting.id)
        scope.launch {
            joinTicket = null
            try {
                joinTicket = withContext(Dispatchers.IO) { repo.joinMeeting(meeting.id) }
            } catch (e: Exception) {
                showNotice(e.message ?: "入会失败")
            }
        }
    }

    fun leaveMeeting() {
        joinTicket = null
        currentMeeting = null
        back()
    }

    // ==================== AI 与知识库 ====================
    var aiTurns by mutableStateOf<List<AiTurn>>(emptyList())
        private set
    var kbDocs by mutableStateOf<List<KbDoc>>(emptyList())
        private set
    var kbLoading by mutableStateOf(false)
        private set

    fun askAi(question: String) {
        val q = question.trim()
        if (q.isEmpty()) return
        val turn = AiTurn(question = q)
        aiTurns = aiTurns + turn
        scope.launch(Dispatchers.IO) {
            var answer = ""
            var citations: List<AiCitation> = emptyList()
            var confidence = 0.0
            var mode = "extractive"
            repo.askAi(
                question = q,
                onDelta = { delta ->
                    answer += delta
                    val snapshot = answer
                    scope.launch(Dispatchers.Main) {
                        aiTurns = aiTurns.map {
                            if (it.id == turn.id) it.copy(answer = snapshot, loading = true) else it
                        }
                    }
                },
                onEvent = { event, data ->
                    when (event) {
                        "citations" -> {
                            citations = data.arr("items").objects().map { c ->
                                AiCitation(c.int("n"), c.str("doc_name"), c.str("snippet"), c.optDouble("score", 0.0))
                            }
                            confidence = data.optDouble("confidence", 0.0)
                        }
                        "answer" -> {
                            val text = data.str("text")
                            if (text.isNotBlank()) answer = text
                            mode = data.str("mode", "extractive")
                        }
                        "error" -> {
                            val msg = data.str("message", "AI 服务异常")
                            scope.launch(Dispatchers.Main) {
                                aiTurns = aiTurns.map {
                                    if (it.id == turn.id) it.copy(loading = false, error = msg) else it
                                }
                            }
                        }
                    }
                },
                onError = { msg ->
                    scope.launch(Dispatchers.Main) {
                        aiTurns = aiTurns.map {
                            if (it.id == turn.id) it.copy(loading = false, error = msg) else it
                        }
                    }
                },
                onDone = {
                    scope.launch(Dispatchers.Main) {
                        aiTurns = aiTurns.map {
                            if (it.id == turn.id) it.copy(
                                answer = answer,
                                citations = citations,
                                confidence = confidence,
                                mode = mode,
                                loading = false,
                            ) else it
                        }
                    }
                },
            )
        }
    }

    fun loadKbDocs() {
        scope.launch {
            kbLoading = true
            try {
                kbDocs = withContext(Dispatchers.IO) { repo.listKbDocs() }
            } catch (e: Exception) {
                showNotice(e.message ?: "知识库加载失败")
            } finally {
                kbLoading = false
            }
        }
    }

    // ==================== 通知与偏好 ====================
    var notifications by mutableStateOf<List<NotificationItem>>(emptyList())
        private set
    var unreadNotifications by mutableStateOf(0)
        private set
    var notificationsLoading by mutableStateOf(false)
        private set
    var notifyPrefs by mutableStateOf(JSONObject())
        private set
    var announcements by mutableStateOf<List<AnnouncementItem>>(emptyList())
        private set
    var announcementsLoading by mutableStateOf(false)
        private set
    var announcementsError by mutableStateOf<String?>(null)
        private set

    fun loadAnnouncements() {
        scope.launch {
            announcementsLoading = true
            announcementsError = null
            try {
                announcements = withContext(Dispatchers.IO) { repo.listAnnouncements(50) }
            } catch (e: Exception) {
                announcementsError = e.message ?: "公告加载失败"
            } finally {
                announcementsLoading = false
            }
        }
    }

    fun openAnnouncement(id: String) {
        scope.launch {
            val local = announcements.firstOrNull { it.announcementId == id }
            if (local != null && !local.read) {
                val now = System.currentTimeMillis()
                announcements = announcements.map {
                    if (it.announcementId == id) it.copy(readAt = now) else it
                }
                if (local.notificationId.isNotBlank()) {
                    notifications = notifications.map {
                        if (it.id == local.notificationId) it.copy(readAt = now) else it
                    }
                    unreadNotifications = (unreadNotifications - 1).coerceAtLeast(0)
                    runCatching {
                        withContext(Dispatchers.IO) { repo.markNotificationRead(local.notificationId) }
                    }
                }
            }
            runCatching { withContext(Dispatchers.IO) { repo.getAnnouncement(id) } }
                .onSuccess { fresh ->
                    val current = announcements.firstOrNull { it.announcementId == id }
                    val merged = fresh.copy(
                        readAt = fresh.readAt ?: current?.readAt ?: local?.readAt,
                    )
                    announcements = if (current != null) {
                        announcements.map { if (it.announcementId == id) merged else it }
                    } else {
                        listOf(merged) + announcements
                    }
                }
        }
    }

    fun loadNotifications() {
        scope.launch {
            notificationsLoading = true
            try {
                notifications = withContext(Dispatchers.IO) { repo.listNotifications() }
                unreadNotifications = withContext(Dispatchers.IO) { repo.unreadNotificationCount() }
            } catch (_: Exception) {
                // 忽略通知加载失败，不打断主流程
            } finally {
                notificationsLoading = false
            }
        }
    }

    fun markNotificationRead(id: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.markNotificationRead(id) }
                notifications = notifications.map {
                    if (it.id == id) it.copy(readAt = System.currentTimeMillis()) else it
                }
                unreadNotifications = (unreadNotifications - 1).coerceAtLeast(0)
            } catch (e: Exception) {
                showNotice(e.message ?: "操作失败")
            }
        }
    }

    fun markAllNotificationsRead() {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.markAllNotificationsRead() }
                notifications = notifications.map { if (it.read) it else it.copy(readAt = System.currentTimeMillis()) }
                unreadNotifications = 0
            } catch (e: Exception) {
                showNotice(e.message ?: "操作失败")
            }
        }
    }

    fun deleteNotification(id: String) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.deleteNotification(id) }
                notifications = notifications.filterNot { it.id == id }
            } catch (e: Exception) {
                showNotice(e.message ?: "删除失败")
            }
        }
    }

    fun loadNotifyPrefs() {
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { repo.getPreferences(listOf("notify.prefs")) } }
                .onSuccess { values ->
                    notifyPrefs = values.optJSONObject("notify.prefs") ?: JSONObject()
                }
        }
    }

    fun saveNotifyPrefs(prefsObj: JSONObject) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { repo.savePreference("notify.prefs", prefsObj) }
                notifyPrefs = prefsObj
                showNotice("通知设置已保存")
            } catch (e: Exception) {
                showNotice(e.message ?: "保存失败")
            }
        }
    }

    // ==================== 初始数据 ====================
    private fun loadInitialData() {
        loadConversations()
        loadContacts()
        loadNotifications()
        loadAnnouncements()
        loadTasks("all")
        loadMeetings()
        loadKbDocs()
        loadMailAccount()
        loadMailFolders()
        loadMails("inbox")
        loadFiles()
        loadEmojiEffectPref()
    }

    fun refreshAll() {
        loadInitialData()
        refreshProfile()
    }
}

private const val MAX_DOWNLOAD_BYTES = 200L * 1024 * 1024
private const val SHARED_FILE_RETENTION_MS = 24L * 60 * 60 * 1000
private const val CAMERA_TEMP_RETENTION_MS = 60L * 60 * 1000
private const val EMOJI_EFFECT_PREF_KEY = "chat.emoji_effect"

internal fun sanitizeFileName(raw: String, fallback: String): String {
    val base = raw.substringAfterLast('/').substringAfterLast('\\')
        .replace(Regex("[\\x00-\\x1F<>:\"|?*]"), "_")
        .trim()
        .trimEnd('.')
        .take(120)
    return base.ifBlank { fallback }
}
