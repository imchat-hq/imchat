package com.imchat.android.data

import org.json.JSONArray
import org.json.JSONObject

internal fun JSONObject.str(key: String, def: String = ""): String =
    if (isNull(key)) def else optString(key, def)

internal fun JSONObject.long(key: String, def: Long = 0L): Long =
    if (isNull(key)) def else optLong(key, def)

internal fun JSONObject.int(key: String, def: Int = 0): Int =
    if (isNull(key)) def else optInt(key, def)

internal fun JSONObject.bool(key: String, def: Boolean = false): Boolean =
    if (isNull(key)) def else optBoolean(key, def)

internal fun JSONObject.arr(key: String): JSONArray = optJSONArray(key) ?: JSONArray()

internal fun JSONObject.obj(key: String): JSONObject? = optJSONObject(key)

internal fun JSONArray.objects(): List<JSONObject> =
    (0 until length()).mapNotNull { optJSONObject(it) }

internal fun JSONArray.strings(): List<String> =
    (0 until length()).mapNotNull { if (isNull(it)) null else optString(it) }

data class UserSummary(
    val id: String,
    val username: String,
    val displayName: String,
    val department: String,
    val title: String = "",
    val avatar: String = "",
    val avatarColor: String = "",
    val departmentId: String = "",
    val departmentPath: String = "",
    val status: String = "online",
) {
    val name: String get() = displayName.ifBlank { username }
}

fun parseUser(o: JSONObject): UserSummary = UserSummary(
    id = o.str("id"),
    username = o.str("username"),
    displayName = o.str("display_name").ifBlank { o.str("username") },
    department = o.str("department"),
    title = o.str("title"),
    avatar = o.str("avatar"),
    avatarColor = o.str("avatar_color"),
    departmentId = o.str("department_id"),
    departmentPath = o.str("department_path"),
)

data class ProfileView(
    val user: UserSummary,
    val gender: String = "",
    val birthday: String = "",
    val phone: String = "",
    val landline: String = "",
    val email: String = "",
    val bio: String = "",
)

fun parseProfile(o: JSONObject): ProfileView = ProfileView(
    user = parseUser(o),
    gender = o.str("gender"),
    birthday = o.str("birthday"),
    phone = o.str("phone"),
    landline = o.str("landline"),
    email = o.str("email"),
    bio = o.str("bio"),
)

data class MeInfo(
    val userId: String,
    val username: String,
    val department: String,
    val roles: List<String>,
    val expiresAt: Long = 0L,
)

fun parseMe(o: JSONObject): MeInfo = MeInfo(
    userId = o.str("user_id"),
    username = o.str("username"),
    department = o.str("department"),
    roles = o.arr("roles").strings(),
    expiresAt = o.long("expires_at"),
)

data class AuthPublicConfig(
    val registrationEnabled: Boolean = true,
    val needsAdmin: Boolean = false,
    val qrLoginEnabled: Boolean = false,
)

data class QrLoginScanInfo(
    val status: String,
    val expiresIn: Int,
    val clientIp: String,
    val clientName: String,
    val matchingCode: String,
    val challenge: String,
    val totpRequired: Boolean = false,
)

data class QrLoginPrompt(
    val token: String,
    val loading: Boolean = true,
    val info: QrLoginScanInfo? = null,
    val error: String? = null,
    val confirming: Boolean = false,
    val confirmed: Boolean = false,
    val cancelled: Boolean = false,
)

fun parseAuthPublicConfig(o: JSONObject): AuthPublicConfig = AuthPublicConfig(
    registrationEnabled = o.bool("registration_enabled", true),
    needsAdmin = o.bool("needs_admin", false),
    qrLoginEnabled = o.bool("qr_login_enabled", false),
)

data class LoginResult(
    val token: String,
    val expiresAt: Long,
    val user: UserSummary,
    val roles: List<String>,
    val mfaBindRequired: Boolean = false,
    val promptsRemaining: Int = 0,
)

fun parseLogin(o: JSONObject): LoginResult {
    val u = o.obj("user") ?: JSONObject()
    return LoginResult(
        token = o.str("token"),
        expiresAt = o.long("expires_at"),
        user = parseUser(u),
        roles = u.arr("roles").strings(),
        mfaBindRequired = o.bool("mfa_bind_required"),
        promptsRemaining = o.int("mfa_bind_prompts_remaining"),
    )
}

data class TotpStatus(
    val required: Boolean = false,
    val bound: Boolean = false,
    val promptsRemaining: Int = 0,
)

fun parseTotpStatus(o: JSONObject): TotpStatus = TotpStatus(
    required = o.bool("required"),
    bound = o.bool("bound"),
    promptsRemaining = o.int("prompts_remaining"),
)

data class TotpSetup(
    val secret: String,
    val otpauthUri: String,
    val issuer: String,
)

fun parseTotpSetup(o: JSONObject): TotpSetup = TotpSetup(
    secret = o.str("secret"),
    otpauthUri = o.str("otpauth_uri"),
    issuer = o.str("issuer"),
)

data class Conversation(
    val id: String,
    val kind: String,
    val title: String,
    val members: List<String>,
    val createdAt: Long = 0L,
    val lastSeq: Long = 0L,
    val lastMsgTs: Long = 0L,
    val unread: Int = 0,
    val owner: String = "",
    val announcement: String = "",
    val admins: List<String> = emptyList(),
) {
    val isGroup: Boolean get() = kind == "group"
    val name: String get() = title.ifBlank { if (isGroup) "群聊" else "会话" }
}

fun parseConversation(o: JSONObject): Conversation = Conversation(
    id = o.str("id"),
    kind = o.str("kind"),
    title = o.str("title"),
    members = o.arr("members").strings(),
    createdAt = o.long("created_at"),
    lastSeq = o.long("last_seq"),
    lastMsgTs = o.long("last_msg_ts"),
    unread = o.int("unread"),
    owner = o.str("owner"),
    announcement = o.str("announcement"),
    admins = o.arr("admins").strings(),
)

data class FileRef(
    val fileId: String,
    val name: String,
    val size: Long,
    val mime: String,
)

fun parseFileRef(o: JSONObject?): FileRef? = if (o == null) null else FileRef(
    fileId = o.str("file_id"),
    name = o.str("name"),
    size = o.long("size"),
    mime = o.str("mime"),
)

data class QuoteRef(
    val senderName: String,
    val text: String,
)

data class MeetingInvitePayload(
    val meetingId: String,
    val title: String,
    val startAt: Long,
    val endAt: Long,
    val organizerName: String,
    val locationType: String,
    val location: String,
)

fun parseMeetingInvite(o: JSONObject?): MeetingInvitePayload? = if (o == null) null else MeetingInvitePayload(
    meetingId = o.str("meeting_id"),
    title = o.str("title"),
    startAt = o.long("start_at"),
    endAt = o.long("end_at"),
    organizerName = o.str("organizer_name"),
    locationType = o.str("location_type"),
    location = o.str("location"),
)

data class VoicePayload(
    val duration: Int = 0,
)

data class LocationPayload(
    val lat: Double = 0.0,
    val lng: Double = 0.0,
    val name: String = "",
    val address: String = "",
)

data class MsgPayload(
    val text: String = "",
    val file: FileRef? = null,
    val voice: VoicePayload? = null,
    val location: LocationPayload? = null,
    val meetingInvite: MeetingInvitePayload? = null,
    val quote: QuoteRef? = null,
    val forwardName: String = "",
    val recallMsgId: String = "",
    val recallSenderId: String = "",
)

fun parsePayload(o: JSONObject): MsgPayload {
    val quoteObj = o.obj("quote")
    val recallObj = o.obj("recall")
    val forwardObj = o.obj("forward")
    return MsgPayload(
        text = o.str("text"),
        file = parseFileRef(o.obj("file")),
        voice = o.obj("voice")?.let { VoicePayload(duration = it.int("duration")) },
        location = o.obj("location")?.let {
            LocationPayload(
                lat = it.optDouble("lat", 0.0),
                lng = it.optDouble("lng", 0.0),
                name = it.str("name"),
                address = it.str("address"),
            )
        },
        meetingInvite = parseMeetingInvite(o.obj("meeting_invite")),
        quote = if (quoteObj == null) null else QuoteRef(
            senderName = quoteObj.str("sender_name"),
            text = quoteObj.str("text"),
        ),
        forwardName = forwardObj?.str("from_title") ?: "",
        recallMsgId = recallObj?.str("msg_id") ?: "",
        recallSenderId = recallObj?.str("sender_id") ?: "",
    )
}

data class ChatMessage(
    val msgId: String,
    val convId: String,
    val seq: Long,
    val senderId: String,
    val payload: MsgPayload,
    val ts: Long,
    val clientMsgId: String = "",
    val pending: Boolean = false,
    val failed: Boolean = false,
)

fun parseMessage(o: JSONObject, convIdFallback: String = ""): ChatMessage = ChatMessage(
    msgId = o.str("msg_id"),
    convId = o.str("conv_id").ifBlank { convIdFallback },
    seq = o.long("seq"),
    senderId = o.str("sender_id"),
    payload = parsePayload(o.obj("payload") ?: JSONObject()),
    ts = o.long("ts"),
    clientMsgId = o.str("client_msg_id"),
)

data class WsFrame(
    val msgType: String,
    val msgId: String = "",
    val convId: String = "",
    val convSeq: Long = 0L,
    val clientMsgId: String = "",
    val senderId: String = "",
    val payload: JSONObject = JSONObject(),
    val ts: Long = 0L,
)

fun parseWsFrame(o: JSONObject): WsFrame = WsFrame(
    msgType = o.str("msg_type"),
    msgId = o.str("msg_id"),
    convId = o.str("conv_id"),
    convSeq = o.long("conv_seq"),
    clientMsgId = o.str("client_msg_id"),
    senderId = o.str("sender_id"),
    payload = o.obj("payload") ?: JSONObject(),
    ts = o.long("ts"),
)

data class FileMeta(
    val fileId: String,
    val name: String,
    val size: Long,
    val mime: String,
    val sha256: String = "",
    val uploader: String = "",
    val createdAt: Long = 0L,
)

fun parseFileMeta(o: JSONObject): FileMeta = FileMeta(
    fileId = o.str("file_id"),
    name = o.str("name"),
    size = o.long("size"),
    mime = o.str("mime"),
    sha256 = o.str("sha256"),
    uploader = o.str("uploader"),
    createdAt = o.long("created_at"),
)

data class ContactGroup(
    val id: String,
    val name: String,
    val sortOrder: Int = 0,
    val memberCount: Int = 0,
)

fun parseContactGroup(o: JSONObject): ContactGroup = ContactGroup(
    id = o.str("id"),
    name = o.str("name"),
    sortOrder = o.int("sort_order"),
    memberCount = o.int("member_count"),
)

data class DepartmentNode(
    val id: String,
    val name: String,
    val parentId: String = "",
    val managerUserId: String = "",
    val memberCount: Int = 0,
    val totalMemberCount: Int = 0,
    val children: List<DepartmentNode> = emptyList(),
)

fun parseDepartment(o: JSONObject): DepartmentNode = DepartmentNode(
    id = o.str("id"),
    name = o.str("name"),
    parentId = o.str("parent_id"),
    managerUserId = o.str("manager_user_id"),
    memberCount = o.int("member_count"),
    totalMemberCount = o.int("total_member_count"),
    children = o.arr("children").objects().map { parseDepartment(it) },
)

data class Subtask(val title: String, val done: Boolean)

data class TaskComment(
    val id: String,
    val author: String,
    val text: String,
    val ts: Long,
)

data class TaskItem(
    val id: String,
    val title: String,
    val description: String = "",
    val status: String = "todo",
    val priority: String = "normal",
    val dueAt: Long? = null,
    val startAt: Long? = null,
    val endAt: Long? = null,
    val remindBeforeMin: Int = 0,
    val assigneeId: String = "",
    val creatorId: String = "",
    val project: String = "",
    val tags: List<String> = emptyList(),
    val starred: Boolean = false,
    val subtasks: List<Subtask> = emptyList(),
    val comments: List<TaskComment> = emptyList(),
    val createdAt: Long = 0L,
    val updatedAt: Long = 0L,
)

fun parseTask(o: JSONObject): TaskItem = TaskItem(
    id = o.str("id"),
    title = o.str("title"),
    description = o.str("description"),
    status = o.str("status", "todo"),
    priority = o.str("priority", "normal"),
    dueAt = if (o.isNull("due_at")) null else o.long("due_at"),
    startAt = if (o.isNull("start_at")) null else o.long("start_at"),
    endAt = if (o.isNull("end_at")) null else o.long("end_at"),
    remindBeforeMin = if (o.isNull("remind_before_min")) 0 else o.int("remind_before_min"),
    assigneeId = o.str("assignee_id"),
    creatorId = o.str("creator_id"),
    project = o.str("project"),
    tags = o.arr("tags").strings(),
    starred = o.bool("starred"),
    subtasks = o.arr("subtasks").objects().map { Subtask(it.str("title"), it.bool("done")) },
    comments = o.arr("comments").objects().map {
        TaskComment(it.str("id"), it.str("author"), it.str("text"), it.long("ts"))
    },
    createdAt = o.long("created_at"),
    updatedAt = o.long("updated_at"),
)

data class MeetingPerson(
    val userId: String,
    val name: String,
    val color: String = "",
    val status: String = "accepted",
)

fun parseMeetingPerson(o: JSONObject): MeetingPerson = MeetingPerson(
    userId = o.str("user_id"),
    name = o.str("name"),
    color = o.str("color"),
    status = o.str("status", "accepted"),
)

data class Meeting(
    val id: String,
    val meetingNo: String,
    val title: String,
    val agenda: String = "",
    val startAt: Long,
    val endAt: Long,
    val locationType: String = "online",
    val location: String = "",
    val organizer: MeetingPerson,
    val participants: List<MeetingPerson> = emptyList(),
    val status: String = "scheduled",
    val roomName: String = "",
    val createdAt: Long = 0L,
) {
    val phase: String
        get() {
            if (status == "cancelled") return "cancelled"
            if (status == "ended") return "ended"
            val now = System.currentTimeMillis()
            if (now >= endAt) return "ended"
            if (now >= startAt) return "ongoing"
            return "upcoming"
        }
}

fun parseMeeting(o: JSONObject): Meeting = Meeting(
    id = o.str("id"),
    meetingNo = o.str("meeting_no"),
    title = o.str("title"),
    agenda = o.str("agenda"),
    startAt = o.long("start_at"),
    endAt = o.long("end_at"),
    locationType = o.str("location_type", "online"),
    location = o.str("location"),
    organizer = parseMeetingPerson(o.obj("organizer") ?: JSONObject()),
    participants = o.arr("participants").objects().map { parseMeetingPerson(it) },
    status = o.str("status", "scheduled"),
    roomName = o.str("room_name"),
    createdAt = o.long("created_at"),
)

data class JoinTicket(
    val url: String,
    val token: String,
    val roomName: String,
    val identity: String,
    val name: String,
    val expiresAt: Long,
)

fun parseJoinTicket(o: JSONObject): JoinTicket = JoinTicket(
    url = o.str("url"),
    token = o.str("token"),
    roomName = o.str("room_name"),
    identity = o.str("identity"),
    name = o.str("name"),
    expiresAt = o.long("expires_at"),
)

data class MailAddress(val name: String, val addr: String)

fun parseMailAddress(o: JSONObject?): MailAddress? = if (o == null) null else MailAddress(
    name = o.str("name"),
    addr = o.str("addr"),
)

data class MailSummary(
    val id: String,
    val folder: String = "inbox",
    val from: MailAddress,
    val to: List<MailAddress> = emptyList(),
    val subject: String = "",
    val preview: String = "",
    val ts: Long = 0L,
    val read: Boolean = false,
    val flagged: Boolean = false,
    val key: String = "",
)

fun parseMailSummary(o: JSONObject): MailSummary = MailSummary(
    id = o.str("id"),
    folder = o.str("folder", "inbox"),
    from = parseMailAddress(o.obj("from")) ?: MailAddress("", ""),
    to = o.arr("to").objects().mapNotNull { parseMailAddress(it) },
    subject = o.str("subject"),
    preview = o.str("preview"),
    ts = o.long("ts"),
    read = o.bool("read"),
    flagged = o.bool("flagged"),
    key = o.str("key"),
)

data class MailAttachment(
    val name: String,
    val mime: String,
    val size: Long,
    val index: Int,
)

data class MailMessage(
    val summary: MailSummary,
    val body: String = "",
    val bodyHtml: String = "",
    val attachments: List<MailAttachment> = emptyList(),
)

fun parseMailMessage(o: JSONObject): MailMessage = MailMessage(
    summary = parseMailSummary(o),
    body = o.str("body"),
    bodyHtml = o.str("body_html"),
    attachments = o.arr("attachments").objects().map {
        MailAttachment(it.str("name"), it.str("mime"), it.long("size"), it.int("index"))
    },
)

data class MailFolder(val id: String, val label: String, val unread: Int)

data class MailFoldersView(
    val mode: String = "demo",
    val demoDomain: String = "",
    val folders: List<MailFolder> = emptyList(),
)

fun parseMailFoldersView(o: JSONObject): MailFoldersView = MailFoldersView(
    mode = o.str("mode", "demo"),
    demoDomain = o.str("demo_domain"),
    folders = o.arr("folders").objects().map {
        MailFolder(it.str("id"), it.str("label"), it.int("unread"))
    },
)

data class MailAccount(
    val configured: Boolean = false,
    val email: String = "",
    val imapHost: String = "",
    val imapPort: Int = 993,
    val smtpHost: String = "",
    val smtpPort: Int = 465,
    val username: String = "",
    val passwordSet: Boolean = false,
)

fun parseMailAccount(o: JSONObject): MailAccount = MailAccount(
    configured = o.bool("configured"),
    email = o.str("email"),
    imapHost = o.str("imap_host"),
    imapPort = o.int("imap_port", 993).let { if (it <= 0) 993 else it },
    smtpHost = o.str("smtp_host"),
    smtpPort = o.int("smtp_port", 465).let { if (it <= 0) 465 else it },
    username = o.str("username"),
    passwordSet = o.bool("password_set"),
)

data class MailAccountInput(
    val email: String,
    val password: String = "",
    val username: String = "",
    val imapHost: String,
    val imapPort: Int = 993,
    val smtpHost: String,
    val smtpPort: Int = 465,
)

data class MailTestResult(
    val ok: Boolean = false,
    val error: String = "",
    val kind: String = "other",
)

fun parseMailTestResult(o: JSONObject): MailTestResult = MailTestResult(
    ok = o.bool("ok"),
    error = o.str("error"),
    kind = o.str("kind", "other").ifBlank { "other" },
)

data class NotificationItem(
    val id: String,
    val seq: Long = 0L,
    val category: String = "system",
    val type: String = "",
    val title: String = "",
    val body: String = "",
    val createdAt: Long = 0L,
    val readAt: Long? = null,
) {
    val read: Boolean get() = readAt != null
}

fun parseNotification(o: JSONObject): NotificationItem = NotificationItem(
    id = o.str("notification_id"),
    seq = o.long("seq"),
    category = o.str("category", "system"),
    type = o.str("type"),
    title = o.str("title").ifBlank { o.str("title_key") },
    body = o.str("body").ifBlank { o.str("body_key") },
    createdAt = o.long("created_at"),
    readAt = if (o.isNull("read_at")) null else o.long("read_at"),
)

data class AnnouncementItem(
    val announcementId: String,
    val version: Int = 1,
    val title: String = "",
    val body: String = "",
    val priority: Int = 1,
    val createdAt: Long = 0L,
    val readAt: Long? = null,
    val notificationId: String = "",
    val seq: Long = 0L,
    val deepLink: String = "",
) {
    val read: Boolean get() = readAt != null
    val urgent: Boolean get() = priority >= 2
}

fun parseAnnouncement(o: JSONObject): AnnouncementItem = AnnouncementItem(
    announcementId = o.str("announcement_id"),
    version = o.int("version", 1),
    title = o.str("title"),
    body = o.str("body"),
    priority = o.int("priority", 1),
    createdAt = o.long("created_at"),
    readAt = if (o.isNull("read_at")) null else o.long("read_at"),
    notificationId = o.str("notification_id"),
    seq = o.long("seq"),
    deepLink = o.obj("payload")?.str("deep_link") ?: "",
)

data class KbDoc(
    val docId: String,
    val name: String,
    val uploader: String = "",
    val createdAt: Long = 0L,
    val size: Long = 0L,
    val chunkCount: Int = 0,
    val visibilityMode: String = "all",
    val visibleRoles: List<String> = emptyList(),
)

fun parseKbDoc(o: JSONObject): KbDoc {
    val vis = o.obj("visibility")
    return KbDoc(
        docId = o.str("doc_id"),
        name = o.str("name"),
        uploader = o.str("uploader"),
        createdAt = o.long("created_at"),
        size = o.long("size"),
        chunkCount = o.int("chunk_count"),
        visibilityMode = vis?.str("mode") ?: "all",
        visibleRoles = vis?.arr("role_ids")?.strings() ?: emptyList(),
    )
}

data class AiCitation(
    val n: Int,
    val docName: String,
    val snippet: String,
    val score: Double,
)

data class AiAnswer(
    val text: String,
    val mode: String = "extractive",
    val citations: List<AiCitation> = emptyList(),
    val confidence: Double = 0.0,
)

data class ServerTestResult(val ok: Boolean, val message: String)
