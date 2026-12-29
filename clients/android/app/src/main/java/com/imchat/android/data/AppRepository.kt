package com.imchat.android.data

import org.json.JSONArray
import org.json.JSONObject
import java.io.File

class AppRepository(val api: ApiClient) {

    private fun asObjects(value: Any?): List<JSONObject> = when (value) {
        is JSONArray -> value.objects()
        is JSONObject -> listOf(value)
        else -> emptyList()
    }

    private fun asArray(value: Any?): JSONArray = value as? JSONArray ?: JSONArray()

    private fun asObject(value: Any?): JSONObject = value as? JSONObject ?: JSONObject()

    // ==================== 认证 ====================

    fun publicConfig(): AuthPublicConfig =
        parseAuthPublicConfig(asObject(api.getJson("/api/v1/auth/public-config")))

    fun login(username: String, password: String, totpCode: String? = null): LoginResult {
        val body = JSONObject().apply {
            put("username", username)
            put("password", password)
            put("device", "mobile")
            if (!totpCode.isNullOrBlank()) put("totp_code", totpCode)
        }
        return parseLogin(api.login(body))
    }

    fun fetchMe(): MeInfo = parseMe(asObject(api.getJson("/api/v1/me")))

    fun scanQrLogin(token: String): QrLoginScanInfo {
        val obj = asObject(api.postJson("/api/v1/auth/qr/scan", JSONObject().put("token", token)))
        return QrLoginScanInfo(
            status = obj.str("status", "scanned"),
            expiresIn = obj.int("expires_in"),
            clientIp = obj.str("client_ip", "—"),
            clientName = obj.str("client_name", "网页浏览器"),
            matchingCode = obj.str("matching_code"),
            challenge = obj.str("challenge"),
            totpRequired = obj.bool("totp_required", false),
        )
    }

    fun confirmQrLogin(token: String, challenge: String) {
        val (key, proof) = QrDeviceProof.sign(api.baseUrl, token, challenge)
        api.postJson("/api/v1/auth/qr/confirm", JSONObject()
            .put("token", token)
            .put("public_key", key).put("proof", proof))
    }

    fun cancelQrLogin(token: String) {
        api.postJson("/api/v1/auth/qr/cancel", JSONObject().put("token", token))
    }

    fun register(username: String, password: String, displayName: String, department: String): Pair<String, String> {
        val body = JSONObject().apply {
            put("username", username)
            put("password", password)
            if (displayName.isNotBlank()) put("display_name", displayName)
            if (department.isNotBlank()) put("department", department)
        }
        val obj = asObject(api.postJson("/api/v1/auth/register", body))
        return obj.str("status", "pending") to obj.str("message", "注册成功，请等待管理员审核")
    }

    fun totpStatus(): TotpStatus = parseTotpStatus(asObject(api.getJson("/api/v1/auth/totp/status")))

    fun totpBind(): TotpSetup = parseTotpSetup(asObject(api.postJson("/api/v1/auth/totp/bind")))

    fun totpConfirm(code: String) {
        api.postJson("/api/v1/auth/totp/confirm", JSONObject().put("code", code))
    }

    fun changePassword(oldPassword: String, newPassword: String) {
        api.postJson(
            "/api/v1/auth/change-password",
            JSONObject().apply {
                put("old_password", oldPassword)
                put("new_password", newPassword)
            },
        )
    }

    // ==================== 用户资料 ====================

    fun listUsers(): List<UserSummary> =
        asObjects(api.getJson("/api/v1/users")).map { parseUser(it) }

    fun getUserCard(userId: String): ProfileView =
        parseProfile(asObject(api.getJson("/api/v1/users/$userId/card")))

    fun getProfile(userId: String): ProfileView =
        parseProfile(asObject(api.getJson("/api/v1/users/$userId/profile")))

    fun updateProfile(userId: String, patch: JSONObject): ProfileView =
        parseProfile(asObject(api.putJson("/api/v1/users/$userId/profile", patch)))

    fun fetchPresence(): Map<String, String> {
        val obj = asObject(api.getJson("/api/v1/presence"))
        val result = mutableMapOf<String, String>()
        val users = obj.optJSONArray("users")
        if (users != null) {
            users.objects().forEach { result[it.str("user_id")] = it.str("status", "online") }
        } else {
            obj.arr("user_ids").strings().forEach { result[it] = "online" }
        }
        return result
    }

    fun setPresence(status: String) {
        api.postJson("/api/v1/presence", JSONObject().put("status", status))
    }

    // ==================== 通讯录与组织 ====================

    fun getDepartmentTree(): List<DepartmentNode> {
        val obj = asObject(api.getJson("/api/v1/departments/tree"))
        return obj.arr("nodes").objects().map { parseDepartment(it) }
    }

    fun getDepartmentMembers(departmentId: String, recursive: Boolean = true): List<UserSummary> {
        val suffix = if (recursive) "?recursive=1&limit=200" else "?limit=200"
        val obj = asObject(api.getJson("/api/v1/departments/$departmentId/members$suffix"))
        return obj.arr("users").objects().map { parseUser(it) }
    }

    fun listContactGroups(): List<ContactGroup> {
        val obj = asObject(api.getJson("/api/v1/contacts/groups"))
        return obj.arr("groups").objects().map { parseContactGroup(it) }
    }

    fun createContactGroup(name: String): ContactGroup =
        parseContactGroup(asObject(api.postJson("/api/v1/contacts/groups", JSONObject().put("name", name))))

    fun deleteContactGroup(id: String) {
        api.deleteJson("/api/v1/contacts/groups/$id")
    }

    fun getContactGroupMembers(id: String): List<UserSummary> {
        val obj = asObject(api.getJson("/api/v1/contacts/groups/$id/members"))
        return obj.arr("users").objects().map { parseUser(it) }
    }

    // ==================== 会话与消息 ====================

    fun listConversations(): List<Conversation> =
        asObjects(api.getJson("/api/v1/conversations")).map { parseConversation(it) }

    fun createDm(peerId: String): Conversation =
        parseConversation(asObject(api.postJson("/api/v1/conversations/dm", JSONObject().put("peer_id", peerId))))

    fun createGroup(title: String, memberIds: List<String>): Conversation {
        val body = JSONObject().apply {
            put("title", title)
            put("member_ids", JSONArray(memberIds))
        }
        return parseConversation(asObject(api.postJson("/api/v1/conversations/group", body)))
    }

    fun getHistory(convId: String, limit: Int = 50, beforeSeq: Long? = null): List<ChatMessage> {
        val q = buildString {
            append("?limit=").append(limit)
            if (beforeSeq != null) append("&before_seq=").append(beforeSeq)
        }
        val obj = asObject(api.getJson("/api/v1/conversations/$convId/messages$q"))
        return obj.arr("messages").objects().map { parseMessage(it, convId) }
    }

    fun sendMessage(convId: String, payload: JSONObject): ChatMessage {
        val body = JSONObject().apply {
            put("client_msg_id", java.util.UUID.randomUUID().toString())
            put("payload", payload)
        }
        val obj = asObject(api.postJson("/api/v1/conversations/$convId/messages", body))
        return parseMessage(obj, convId)
    }

    fun markRead(convId: String, seq: Long) {
        api.postJson("/api/v1/conversations/$convId/read", JSONObject().put("seq", seq))
    }

    fun recallMessage(convId: String, msgId: String): ChatMessage =
        parseMessage(asObject(api.postJson("/api/v1/conversations/$convId/messages/$msgId/recall")), convId)

    fun searchMessages(convId: String, keyword: String): List<ChatMessage> {
        val q = java.net.URLEncoder.encode(keyword, "UTF-8")
        val obj = asObject(api.getJson("/api/v1/conversations/$convId/messages/search?q=$q&limit=50"))
        return obj.arr("messages").objects().map { parseMessage(it, convId) }
    }

    fun leaveGroup(convId: String) {
        api.postJson("/api/v1/conversations/$convId/leave")
    }

    fun renameGroup(convId: String, title: String) {
        api.patchJson("/api/v1/conversations/$convId", JSONObject().put("title", title))
    }

    fun setAnnouncement(convId: String, announcement: String?) {
        val body = JSONObject().apply {
            if (announcement == null) put("announcement", JSONObject.NULL) else put("announcement", announcement)
        }
        api.patchJson("/api/v1/conversations/$convId/announcement", body)
    }

    fun inviteGroupMembers(convId: String, memberIds: List<String>) {
        api.postJson(
            "/api/v1/conversations/$convId/invite",
            JSONObject().put("member_ids", JSONArray(memberIds)),
        )
    }

    fun removeGroupMember(convId: String, userId: String) {
        api.deleteJson("/api/v1/conversations/$convId/members/$userId")
    }

    fun transferOwner(convId: String, newOwner: String) {
        api.postJson("/api/v1/conversations/$convId/transfer", JSONObject().put("new_owner", newOwner))
    }

    fun setGroupAdmin(convId: String, userId: String, add: Boolean) {
        api.postJson(
            "/api/v1/conversations/$convId/admins/$userId",
            JSONObject().put("add", add),
        )
    }

    // ==================== 文件 ====================

    fun listFiles(query: String = ""): List<FileMeta> {
        val suffix = if (query.isBlank()) "" else "?q=${java.net.URLEncoder.encode(query, "UTF-8")}"
        val obj = asObject(api.getJson("/api/v1/files$suffix"))
        return obj.arr("files").objects().map { parseFileMeta(it) }
    }

    fun uploadFile(
        file: File,
        mime: String = "application/octet-stream",
        conversationId: String? = null,
        fileName: String? = null,
    ): FileMeta {
        val obj = api.uploadFile("/api/v1/files/upload", file, mime, conversationId, fileName ?: file.name)
        return parseFileMeta(obj ?: JSONObject())
    }

    fun deleteFile(fileId: String) {
        api.deleteJson("/api/v1/files/$fileId")
    }

    fun getFileMeta(fileId: String): FileMeta =
        parseFileMeta(asObject(api.getJson("/api/v1/files/$fileId/meta")))

    fun getDownloadTicket(fileId: String): String {
        val obj = asObject(api.getJson("/api/v1/files/$fileId/download-ticket"))
        return obj.str("url")
    }

    // ==================== 邮件 ====================

    fun listMailFolders(): MailFoldersView =
        parseMailFoldersView(asObject(api.getJson("/api/v1/mail/folders")))

    fun listMailMessages(folder: String = "inbox", query: String = ""): List<MailSummary> {
        val params = mutableListOf("folder=$folder")
        if (query.isNotBlank()) params.add("q=${java.net.URLEncoder.encode(query, "UTF-8")}")
        val obj = asObject(api.getJson("/api/v1/mail/messages?${params.joinToString("&")}"))
        return obj.arr("messages").objects().map { parseMailSummary(it) }
    }

    fun getMailMessage(id: String): MailMessage =
        parseMailMessage(asObject(api.getJson("/api/v1/mail/messages/$id")))

    fun sendMail(to: List<String>, subject: String, body: String): MailMessage {
        val toArr = JSONArray()
        to.filter { it.isNotBlank() }.forEach { toArr.put(JSONObject().put("addr", it.trim())) }
        val payload = JSONObject().apply {
            put("to", toArr)
            put("subject", subject)
            put("body", body)
        }
        return parseMailMessage(asObject(api.postJson("/api/v1/mail/messages", payload)))
    }

    fun setMailFlagged(id: String, flagged: Boolean) {
        api.postJson("/api/v1/mail/messages/$id/flag", JSONObject().put("flagged", flagged))
    }

    fun moveMail(id: String, folder: String) {
        api.postJson("/api/v1/mail/messages/$id/move", JSONObject().put("folder", folder))
    }

    fun deleteMail(id: String) {
        api.deleteJson("/api/v1/mail/messages/$id")
    }

    private fun mailAccountPayload(input: MailAccountInput): JSONObject = JSONObject().apply {
        put("email", input.email.trim())
        put("password", input.password)
        put("username", input.username.trim())
        put("imap_host", input.imapHost.trim())
        put("imap_port", input.imapPort)
        put("smtp_host", input.smtpHost.trim())
        put("smtp_port", input.smtpPort)
    }

    fun getMailAccount(): MailAccount =
        parseMailAccount(asObject(api.getJson("/api/v1/mail/account")))

    fun saveMailAccount(input: MailAccountInput): MailAccount =
        parseMailAccount(asObject(api.putJson("/api/v1/mail/account", mailAccountPayload(input))))

    fun testMailAccount(input: MailAccountInput): MailTestResult =
        parseMailTestResult(asObject(api.postJson("/api/v1/mail/account/test", mailAccountPayload(input))))

    fun deleteMailAccount() {
        api.deleteJson("/api/v1/mail/account")
    }

    // ==================== 待办 ====================

    fun listTasks(scope: String = "all", status: String? = null, query: String = ""): List<TaskItem> {
        val params = mutableListOf("scope=$scope", "limit=100")
        if (!status.isNullOrBlank()) params.add("status=$status")
        if (query.isNotBlank()) params.add("q=${java.net.URLEncoder.encode(query, "UTF-8")}")
        val obj = asObject(api.getJson("/api/v1/tasks?${params.joinToString("&")}"))
        return obj.arr("tasks").objects().map { parseTask(it) }
    }

    fun getTask(id: String): TaskItem =
        parseTask(asObject(api.getJson("/api/v1/tasks/$id")))

    fun createTask(
        title: String,
        description: String,
        priority: String,
        assigneeId: String,
        dueAt: Long?,
        remindBeforeMin: Int? = null,
    ): TaskItem {
        val body = JSONObject().apply {
            put("title", title)
            put("description", description)
            put("priority", priority)
            if (assigneeId.isNotBlank()) put("assignee_id", assigneeId)
            if (dueAt != null) put("due_at", dueAt) else put("due_at", JSONObject.NULL)
            if (remindBeforeMin != null) put("remind_before_min", remindBeforeMin)
        }
        return parseTask(asObject(api.postJson("/api/v1/tasks", body)))
    }

    fun patchTask(id: String, patch: JSONObject): TaskItem =
        parseTask(asObject(api.patchJson("/api/v1/tasks/$id", patch)))

    fun deleteTask(id: String) {
        api.deleteJson("/api/v1/tasks/$id")
    }

    fun addTaskComment(id: String, text: String): TaskItem =
        parseTask(asObject(api.postJson("/api/v1/tasks/$id/comments", JSONObject().put("text", text))))

    // ==================== 会议 ====================

    fun listMeetings(): List<Meeting> {
        val obj = asObject(api.getJson("/api/v1/meetings?limit=500"))
        return obj.arr("meetings").objects().map { parseMeeting(it) }
    }

    fun createMeeting(
        title: String,
        agenda: String,
        startAt: Long,
        endAt: Long,
        locationType: String,
        location: String,
        organizer: MeetingPerson,
        participants: List<MeetingPerson>,
        skipConflict: Boolean = false,
    ): Meeting {
        val body = JSONObject().apply {
            put("organizer", JSONObject().apply {
                put("user_id", organizer.userId)
                put("name", organizer.name)
                put("color", organizer.color)
            })
            put("title", title)
            put("agenda", agenda)
            put("start_at", startAt)
            put("end_at", endAt)
            put("location_type", locationType)
            put("location", location)
            put("participants", JSONArray().apply {
                participants.forEach { p ->
                    put(JSONObject().apply {
                        put("user_id", p.userId)
                        put("name", p.name)
                        put("color", p.color)
                    })
                }
            })
            put("skip_conflict", skipConflict)
        }
        return parseMeeting(asObject(api.postJson("/api/v1/meetings", body)))
    }

    fun cancelMeeting(id: String) {
        api.postJson("/api/v1/meetings/$id/cancel")
    }

    fun joinMeeting(id: String): JoinTicket =
        parseJoinTicket(asObject(api.postJson("/api/v1/meetings/$id/join")))

    fun rsvpMeeting(id: String, status: String) {
        api.postJson("/api/v1/meetings/$id/rsvp", JSONObject().put("status", status))
    }

    // ==================== AI 与知识库 ====================

    fun listKbDocs(): List<KbDoc> {
        val obj = asObject(api.getJson("/api/v1/ai/kb/documents"))
        return obj.arr("documents").objects().map { parseKbDoc(it) }
    }

    fun askAi(
        question: String,
        onDelta: (String) -> Unit,
        onEvent: (String, JSONObject) -> Unit,
        onError: (String) -> Unit,
        onDone: () -> Unit,
    ) {
        api.streamSse(
            "/api/v1/ai/chat",
            JSONObject().put("question", question),
            onEvent = { event, data ->
                if (event == "delta") onDelta(data.str("text"))
                onEvent(event, data)
            },
            onError = onError,
            onDone = onDone,
        )
    }

    // ==================== 通知与偏好 ====================

    fun listNotifications(): List<NotificationItem> {
        val obj = asObject(api.getJson("/api/v1/notifications?limit=100"))
        return obj.arr("items").objects().map { parseNotification(it) }
    }

    fun unreadNotificationCount(): Int =
        asObject(api.getJson("/api/v1/notifications/unread-count")).int("unread")

    fun markNotificationRead(id: String) {
        api.patchJson("/api/v1/notifications/$id/read", JSONObject())
    }

    fun markAllNotificationsRead() {
        api.postJson("/api/v1/notifications/read-all")
    }

    fun deleteNotification(id: String) {
        api.deleteJson("/api/v1/notifications/$id")
    }

    fun listAnnouncements(limit: Int = 50): List<AnnouncementItem> {
        val obj = asObject(api.getJson("/api/v1/announcements?limit=$limit"))
        return obj.arr("items").objects().map { parseAnnouncement(it) }
    }

    fun getAnnouncement(id: String): AnnouncementItem =
        parseAnnouncement(asObject(api.getJson("/api/v1/announcements/$id")))

    fun getPreferences(keys: List<String>): JSONObject {
        val q = java.net.URLEncoder.encode(keys.joinToString(","), "UTF-8")
        val obj = asObject(api.getJson("/api/v1/me/preferences?keys=$q"))
        return obj.optJSONObject("values") ?: JSONObject()
    }

    fun savePreference(key: String, value: Any) {
        api.putJson("/api/v1/me/preferences", JSONObject().apply {
            put("key", key)
            put("value", value)
        })
    }
}
