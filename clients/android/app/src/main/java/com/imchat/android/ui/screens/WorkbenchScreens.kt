package com.imchat.android.ui.screens

import android.app.DatePickerDialog
import android.app.TimePickerDialog
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccessTime
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Archive
import androidx.compose.material.icons.rounded.Article
import androidx.compose.material.icons.rounded.AttachFile
import androidx.compose.material.icons.rounded.Attachment
import androidx.compose.material.icons.rounded.CalendarMonth
import androidx.compose.material.icons.rounded.CallEnd
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.ChevronLeft
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.CloudUpload
import androidx.compose.material.icons.rounded.Comment
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Drafts
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.Event
import androidx.compose.material.icons.rounded.Flag
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.FolderZip
import androidx.compose.material.icons.rounded.Forward
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Handyman
import androidx.compose.material.icons.rounded.Image
import androidx.compose.material.icons.rounded.Inbox
import androidx.compose.material.icons.rounded.InsertDriveFile
import androidx.compose.material.icons.rounded.MarkEmailUnread
import androidx.compose.material.icons.rounded.MenuBook
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MicOff
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material.icons.rounded.People
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PictureAsPdf
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.RadioButtonUnchecked
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Reply
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.ScreenShare
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Send
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.Slideshow
import androidx.compose.material.icons.rounded.SmartToy
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.StarBorder
import androidx.compose.material.icons.rounded.TableChart
import androidx.compose.material.icons.rounded.TaskAlt
import androidx.compose.material.icons.rounded.TextSnippet
import androidx.compose.material.icons.rounded.Upload
import androidx.compose.material.icons.rounded.VideoFile
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material.icons.rounded.VideocamOff
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import com.imchat.android.ui.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.unit.sp
import androidx.core.content.FileProvider
import com.imchat.android.data.AiTurn
import com.imchat.android.data.AppController
import com.imchat.android.data.AppLocale
import com.imchat.android.data.FileMeta
import com.imchat.android.data.KbDoc
import com.imchat.android.data.MailAttachment
import com.imchat.android.data.MailSummary
import com.imchat.android.data.Meeting
import com.imchat.android.data.MeetingPerson
import com.imchat.android.data.NotificationItem
import com.imchat.android.data.TaskItem
import com.imchat.android.data.UserSummary
import com.imchat.android.ui.AppTextField
import com.imchat.android.ui.Avatar
import com.imchat.android.ui.BottomNav
import com.imchat.android.ui.EmptyState
import com.imchat.android.ui.LoadingView
import com.imchat.android.ui.LocalPalette
import com.imchat.android.ui.Pill
import com.imchat.android.ui.PrimaryButton
import com.imchat.android.ui.RefreshAction
import com.imchat.android.ui.ScreenShell
import com.imchat.android.ui.SecondaryButton
import com.imchat.android.ui.SectionCard
import com.imchat.android.ui.TopActionButton
import com.imchat.android.ui.formatDateTime
import com.imchat.android.ui.formatSize
import com.imchat.android.ui.formatTime
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.net.URL
import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

// ==================== 通用小工具 ====================

private fun formatClock(ts: Long): String =
    if (ts <= 0) "" else SimpleDateFormat("HH:mm", Locale.CHINA).format(Date(ts))

private fun formatDay(ts: Long): String =
    if (ts <= 0) "" else SimpleDateFormat("yyyy-MM-dd", Locale.CHINA).format(Date(ts))

private fun formatShortDay(ts: Long): String =
    if (ts <= 0) "" else SimpleDateFormat("MM-dd", Locale.CHINA).format(Date(ts))

private fun startOfToday(): Long {
    val c = Calendar.getInstance()
    c.set(Calendar.HOUR_OF_DAY, 0)
    c.set(Calendar.MINUTE, 0)
    c.set(Calendar.SECOND, 0)
    c.set(Calendar.MILLISECOND, 0)
    return c.timeInMillis
}

private fun isToday(ts: Long): Boolean {
    if (ts <= 0) return false
    val start = startOfToday()
    return ts in start until (start + 24 * 3600_000L)
}

private fun formatSmartTime(ts: Long): String {
    if (ts <= 0) return ""
    val start = startOfToday()
    val end = start + 24 * 3600_000L
    val english = AppLocale.isEnglish()
    return when {
        ts in start until end -> (if (english) "Today " else "今天 ") + formatClock(ts)
        ts in (start - 24 * 3600_000L) until start -> (if (english) "Yesterday " else "昨天 ") + formatClock(ts)
        ts in end until (end + 24 * 3600_000L) -> (if (english) "Tomorrow " else "明天 ") + formatClock(ts)
        else -> "${formatShortDay(ts)} ${formatClock(ts)}"
    }
}

private fun greetingText(): String {
    val hour = Calendar.getInstance().get(Calendar.HOUR_OF_DAY)
    if (AppLocale.isEnglish()) {
        return when {
            hour < 12 -> "Good morning"
            hour < 18 -> "Good afternoon"
            else -> "Good evening"
        }
    }
    return when {
        hour < 12 -> "上午好"
        hour < 18 -> "下午好"
        else -> "晚上好"
    }
}

private fun formatMeetingRange(startAt: Long, endAt: Long): String {
    if (startAt <= 0 || endAt <= 0) return ""
    val sameDay = formatDay(startAt) == formatDay(endAt)
    return if (sameDay) {
        "${formatClock(startAt)} - ${formatClock(endAt)}"
    } else {
        "${formatShortDay(startAt)} ${formatClock(startAt)} - ${formatShortDay(endAt)} ${formatClock(endAt)}"
    }
}

private fun formatDurationMinutes(minutes: Long): String {
    val m = minutes.coerceAtLeast(0)
    val english = AppLocale.isEnglish()
    return if (m >= 60) {
        val h = m / 60
        val rest = m % 60
        if (english) {
            if (rest == 0L) "${h}h" else "${h}h ${rest}m"
        } else {
            if (rest == 0L) "$h 小时" else "$h 小时 $rest 分钟"
        }
    } else {
        if (english) "$m min" else "$m 分钟"
    }
}

private fun meetingDurationMinutes(meeting: Meeting): Long =
    ((meeting.endAt - meeting.startAt) / 60_000L).coerceAtLeast(0)

private const val MAX_MAIL_ATTACHMENT_BYTES = 50L * 1024 * 1024

private enum class FileCategory(val label: String) {
    DOC("文档"),
    IMAGE("图片"),
    VIDEO("视频"),
    ARCHIVE("压缩包"),
    OTHER("文件"),
}

private fun fileCategoryOf(name: String, mime: String): FileCategory {
    val m = mime.lowercase(Locale.ROOT)
    val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
    return when {
        m.startsWith("image/") || ext in setOf("png", "jpg", "jpeg", "gif", "webp", "bmp", "heic") -> FileCategory.IMAGE
        m.startsWith("video/") || ext in setOf("mp4", "mov", "mkv", "avi", "webm") -> FileCategory.VIDEO
        ext in setOf("zip", "rar", "7z", "tar", "gz") || m.contains("zip") || m.contains("compressed") -> FileCategory.ARCHIVE
        m.startsWith("text/") || m.contains("pdf") || m.contains("word") || m.contains("excel") ||
            m.contains("spreadsheet") || m.contains("presentation") ||
            ext in setOf("pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "txt", "md", "csv") -> FileCategory.DOC
        else -> FileCategory.OTHER
    }
}

private fun fileTypeLabel(name: String, mime: String): String {
    val ext = name.substringAfterLast('.', "").uppercase(Locale.ROOT)
    if (ext.isNotBlank() && ext.length <= 6) return ext
    val sub = mime.substringAfter('/', "").uppercase(Locale.ROOT)
    return sub.ifBlank { "FILE" }
}

private fun fileIconFor(cat: FileCategory): ImageVector = when (cat) {
    FileCategory.IMAGE -> Icons.Rounded.Image
    FileCategory.VIDEO -> Icons.Rounded.VideoFile
    FileCategory.ARCHIVE -> Icons.Rounded.FolderZip
    FileCategory.DOC -> Icons.Rounded.Description
    FileCategory.OTHER -> Icons.Rounded.InsertDriveFile
}

private fun fileColorFor(cat: FileCategory, palette: com.imchat.android.ui.AppPalette): Color = when (cat) {
    FileCategory.IMAGE -> palette.green
    FileCategory.VIDEO -> palette.purple
    FileCategory.ARCHIVE -> palette.amber
    FileCategory.DOC -> palette.primary
    FileCategory.OTHER -> palette.sub
}

private fun priorityLabel(priority: String): String = when (priority) {
    "high" -> "高优先级"
    "low" -> "低优先级"
    else -> "中优先级"
}

private fun priorityColors(priority: String, palette: com.imchat.android.ui.AppPalette): Pair<Color, Color> = when (priority) {
    "high" -> palette.redSoft to palette.red
    "low" -> palette.cardAlt to palette.sub
    else -> palette.amberSoft to palette.amber
}

private fun copyToClipboard(context: Context, label: String, text: String) {
    val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    cm.setPrimaryClip(ClipData.newPlainText(label, text))
}

// ==================== 通用组件 ====================

@Composable
private fun SectionTitle(
    title: String,
    trailing: String? = null,
    onClick: (() -> Unit)? = null,
) {
    val palette = LocalPalette.current
    val action = onClick
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 2.dp, end = 2.dp, top = 16.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, fontSize = 12.5.sp, fontWeight = FontWeight.Bold, color = palette.text, modifier = Modifier.weight(1f))
        if (!trailing.isNullOrBlank()) {
            Row(
                modifier = Modifier
                    .then(if (action != null) Modifier.clip(RoundedCornerShape(8.dp)).clickable { action() } else Modifier)
                    .padding(2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(trailing, fontSize = 11.sp, color = palette.muted)
                if (action != null) {
                    Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(14.dp))
                }
            }
        }
    }
}

@Composable
private fun GradientCard(
    modifier: Modifier = Modifier,
    colors: List<Color>,
    content: @Composable ColumnScope.() -> Unit,
) {
    val palette = LocalPalette.current
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(Brush.linearGradient(colors))
            .border(1.dp, palette.line.copy(alpha = 0.6f), RoundedCornerShape(18.dp))
            .padding(14.dp),
        content = content,
    )
}

@Composable
private fun IconBox(
    icon: ImageVector,
    tint: Color,
    bg: Color,
    size: Dp = 38.dp,
    iconSize: Dp = 20.dp,
    shape: Dp = 12.dp,
) {
    Box(
        modifier = Modifier.size(size).clip(RoundedCornerShape(shape)).background(bg),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(iconSize))
    }
}

@Composable
private fun SelectableChip(text: String, selected: Boolean, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(if (selected) palette.primary else palette.card)
            .border(1.dp, if (selected) palette.primary else palette.line, RoundedCornerShape(999.dp))
            .clickable { onClick() }
            .padding(horizontal = 12.dp, vertical = 7.dp),
    ) {
        Text(text, fontSize = 11.5.sp, color = if (selected) Color.White else palette.sub, maxLines = 1)
    }
}

@Composable
private fun SegmentedControl(options: List<String>, selectedIndex: Int, onSelect: (Int) -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(palette.cardAlt)
            .padding(3.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        options.forEachIndexed { index, label ->
            val selected = index == selectedIndex
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(32.dp)
                    .clip(RoundedCornerShape(9.dp))
                    .background(if (selected) palette.card else Color.Transparent)
                    .clickable { onSelect(index) },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    label,
                    fontSize = 12.sp,
                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                    color = if (selected) palette.text else palette.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun KVRow(label: String, value: String, valueColor: Color? = null, showDivider: Boolean = true) {
    val palette = LocalPalette.current
    Column {
        Row(
            modifier = Modifier.fillMaxWidth().padding(vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, fontSize = 12.sp, color = palette.muted, modifier = Modifier.width(76.dp))
            Text(
                value,
                fontSize = 12.5.sp,
                color = valueColor ?: palette.text,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.weight(1f),
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (showDivider) Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
    }
}

@Composable
private fun InfoNoteCard(text: String, modifier: Modifier = Modifier) {
    val palette = LocalPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(palette.cardAlt)
            .border(1.dp, palette.line, RoundedCornerShape(18.dp))
            .padding(14.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Icon(Icons.Rounded.Description, contentDescription = null, tint = palette.muted, modifier = Modifier.size(18.dp).padding(top = 1.dp))
        Spacer(Modifier.width(8.dp))
        Text(text, fontSize = 12.sp, color = palette.sub, lineHeight = 18.sp, modifier = Modifier.weight(1f))
    }
}

@Composable
private fun GhostButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    val palette = LocalPalette.current
    Box(
        modifier = modifier
            .height(44.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(palette.card)
            .border(1.dp, palette.line, RoundedCornerShape(14.dp))
            .clickable { onClick() }
            .padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, color = palette.text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun SettingSwitchRow(
    icon: ImageVector,
    title: String,
    desc: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconBox(icon, palette.sub, palette.cardAlt, 34.dp, 18.dp, 11.dp)
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(title, fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
            Text(desc, fontSize = 11.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(checkedThumbColor = Color.White, checkedTrackColor = palette.primary),
        )
    }
}

@Composable
private fun ProgressRing(progress: Float, label: String, size: Dp = 48.dp) {
    val palette = LocalPalette.current
    val safeProgress = progress.coerceIn(0f, 1f)
    Box(modifier = Modifier.size(size), contentAlignment = Alignment.Center) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val stroke = 5.dp.toPx()
            val inset = stroke / 2f
            val arcSize = androidx.compose.ui.geometry.Size(
                width = this.size.width - stroke,
                height = this.size.height - stroke,
            )
            drawArc(
                color = palette.cardAlt,
                startAngle = -90f,
                sweepAngle = 360f,
                useCenter = false,
                topLeft = androidx.compose.ui.geometry.Offset(inset, inset),
                size = arcSize,
                style = Stroke(width = stroke, cap = StrokeCap.Round),
            )
            if (safeProgress > 0f) {
                drawArc(
                    color = palette.green,
                    startAngle = -90f,
                    sweepAngle = 360f * safeProgress,
                    useCenter = false,
                    topLeft = androidx.compose.ui.geometry.Offset(inset, inset),
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Round),
                )
            }
        }
        Box(
            modifier = Modifier.size(size - 12.dp).clip(CircleShape).background(palette.card),
            contentAlignment = Alignment.Center,
        ) {
            Text(label, fontSize = 10.sp, fontWeight = FontWeight.Bold, color = palette.text)
        }
    }
}

// ==================== 工作台 ====================

private data class WorkEntry(
    val label: String,
    val icon: ImageVector,
    val color: Color,
    val badge: String?,
    val route: String,
)

@Composable
fun WorkbenchScreen(controller: AppController) {
    val palette = LocalPalette.current
    LaunchedEffect(Unit) {
        if (controller.tasks.isEmpty()) controller.loadTasks("all")
        if (controller.meetings.isEmpty()) controller.loadMeetings()
        if (controller.kbDocs.isEmpty()) controller.loadKbDocs()
        if (controller.notifications.isEmpty()) controller.loadNotifications()
        if (controller.announcements.isEmpty()) controller.loadAnnouncements()
        if (controller.mailFolders.isEmpty()) controller.loadMailFolders()
        if (controller.files.isEmpty()) controller.loadFiles()
    }
    val todayMeetings = controller.meetings.filter { isToday(it.startAt) && it.status != "cancelled" }
    val openTasks = controller.tasks.filter { it.status != "done" }
    val todayDueTasks = openTasks.filter { it.dueAt != null && isToday(it.dueAt!!) }
    val unreadMail = controller.mailFolders.sumOf { it.unread }
    val nextMeeting = todayMeetings
        .filter { it.phase == "ongoing" || it.phase == "upcoming" }
        .sortedBy { it.startAt }
        .firstOrNull()
    val recentFile = controller.files.maxByOrNull { it.createdAt }
    val recentTask = controller.tasks.maxByOrNull { it.updatedAt.takeIf { u -> u > 0 } ?: it.createdAt }

    ScreenShell(
        title = "工作台",
        subtitle = "企业应用与常用工具",
        actions = {
            TopActionButton(Icons.Rounded.Search, "搜索") { controller.navigate("search") }
            RefreshAction { controller.refreshAll() }
        },
        bottom = {
            BottomNav(
                current = "workbench",
                unreadChats = controller.conversations.sumOf { it.unread },
                unreadNotifications = controller.unreadNotifications,
                onSelect = { controller.switchTab(it) },
            )
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            Spacer(Modifier.height(4.dp))
            GradientCard(
                colors = listOf(
                    palette.primary.copy(alpha = 0.14f),
                    palette.green.copy(alpha = 0.08f),
                ),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            "${greetingText()}，${controller.me?.name ?: "同事"}",
                            fontSize = 12.sp,
                            color = palette.sub,
                        )
                        Spacer(Modifier.height(3.dp))
                        Text(
                            "今天有 ${todayMeetings.size} 场会议，${openTasks.size} 项待办",
                            fontSize = 16.sp,
                            fontWeight = FontWeight.Bold,
                            color = palette.text,
                        )
                    }
                    Box(
                        modifier = Modifier.size(46.dp).clip(RoundedCornerShape(15.dp)).background(palette.card),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.CalendarMonth, contentDescription = null, tint = palette.primary, modifier = Modifier.size(24.dp))
                    }
                }
            }

            SectionTitle("常用应用", "全部应用")
            SectionCard(padding = 14.dp) {
                val entries = listOf(
                    WorkEntry("文件", Icons.Rounded.Folder, palette.primary, null, "files"),
                    WorkEntry("邮件", Icons.Rounded.Email, palette.red, unreadMail.takeIf { it > 0 }?.toString(), "mail-list"),
                    WorkEntry("待办", Icons.Rounded.TaskAlt, palette.green, openTasks.size.takeIf { it > 0 }?.toString(), "todo-list"),
                    WorkEntry("会议", Icons.Rounded.Videocam, palette.purple, null, "meeting-list"),
                    WorkEntry("AI 助手", Icons.Rounded.SmartToy, palette.primary, null, "ai-chat"),
                    WorkEntry("知识库", Icons.Rounded.MenuBook, palette.green, null, "kb"),
                    WorkEntry("公告", Icons.Rounded.NotificationsNone, palette.amber, controller.announcements.count { !it.read }.takeIf { it > 0 }?.toString(), "announcements"),
                    WorkEntry("工具箱", Icons.Rounded.Handyman, palette.sub, null, "__toolbox__"),
                )
                val rows = entries.chunked(4)
                rows.forEachIndexed { rowIndex, rowItems ->
                    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        rowItems.forEach { entry ->
                            WorkbenchAppItem(entry, Modifier.weight(1f)) {
                                if (entry.route == "__toolbox__") {
                                    controller.showNotice("工具箱：更多企业工具即将上线")
                                } else {
                                    controller.navigate(entry.route)
                                }
                            }
                        }
                        repeat(4 - rowItems.size) { Spacer(Modifier.weight(1f)) }
                    }
                    if (rowIndex != rows.lastIndex) Spacer(Modifier.height(12.dp))
                }
            }

            SectionTitle("今日概览", formatShortDay(System.currentTimeMillis()))
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                SectionCard(
                    modifier = Modifier.weight(1f),
                    onClick = { controller.navigate("todo-list") },
                ) {
                    Text(openTasks.size.toString(), fontSize = 18.sp, fontWeight = FontWeight.Bold, color = palette.text)
                    Text("待办事项", fontSize = 10.5.sp, color = palette.muted)
                    Spacer(Modifier.height(8.dp))
                    Pill("${todayDueTasks.size} 项今日到期", palette.greenSoft, palette.green)
                }
                SectionCard(
                    modifier = Modifier.weight(1f),
                    onClick = { controller.navigate("meeting-list") },
                ) {
                    Text(todayMeetings.size.toString(), fontSize = 18.sp, fontWeight = FontWeight.Bold, color = palette.text)
                    Text("今日会议", fontSize = 10.5.sp, color = palette.muted)
                    Spacer(Modifier.height(8.dp))
                    if (nextMeeting != null) {
                        Pill(
                            "${formatClock(nextMeeting.startAt)} ${nextMeeting.title}",
                            palette.purpleSoft,
                            palette.purple,
                        )
                    } else {
                        Pill("暂无会议", palette.cardAlt, palette.muted)
                    }
                }
            }

            SectionTitle("最近使用")
            if (recentFile == null && recentTask == null) {
                SectionCard {
                    Text("暂无最近使用记录", fontSize = 12.sp, color = palette.muted, modifier = Modifier.fillMaxWidth())
                }
            } else {
                SectionCard(padding = 0.dp) {
                    if (recentFile != null) {
                        RecentRow(
                            icon = Icons.Rounded.Folder,
                            tint = palette.primary,
                            title = "文件",
                            desc = "${recentFile.name} · ${formatSmartTime(recentFile.createdAt)}",
                            onClick = { controller.openFile(recentFile) },
                            showDivider = recentTask != null,
                        )
                    }
                    if (recentTask != null) {
                        RecentRow(
                            icon = Icons.Rounded.TaskAlt,
                            tint = palette.green,
                            title = "待办",
                            desc = "${recentTask.title}${recentTask.dueAt?.let { " · ${formatSmartTime(it)}" } ?: ""}",
                            onClick = { controller.openTask(recentTask.id) },
                            showDivider = false,
                        )
                    }
                }
            }
            Spacer(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun WorkbenchAppItem(entry: WorkEntry, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(12.dp))
            .clickable { onClick() }
            .padding(vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box {
            Box(
                modifier = Modifier
                    .size(46.dp)
                    .clip(RoundedCornerShape(16.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(16.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(entry.icon, contentDescription = null, tint = entry.color, modifier = Modifier.size(23.dp))
            }
            if (!entry.badge.isNullOrBlank()) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.red)
                        .padding(horizontal = 4.dp, vertical = 1.dp),
                ) {
                    Text(entry.badge, color = Color.White, fontSize = 9.sp, fontWeight = FontWeight.Bold)
                }
            }
        }
        Spacer(Modifier.height(6.dp))
        Text(entry.label, fontSize = 10.5.sp, color = palette.sub, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun RecentRow(
    icon: ImageVector,
    tint: Color,
    title: String,
    desc: String,
    onClick: () -> Unit,
    showDivider: Boolean,
) {
    val palette = LocalPalette.current
    Column {
        Row(
            modifier = Modifier.fillMaxWidth().clickable { onClick() }.padding(horizontal = 12.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconBox(icon, tint, tint.copy(alpha = 0.12f), 34.dp, 18.dp, 11.dp)
            Spacer(Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(title, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                Text(desc, fontSize = 11.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
        }
        if (showDivider) Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp).height(1.dp).background(palette.line))
    }
}

// ==================== 文件 ====================

@Composable
fun FilesScreen(controller: AppController) {
    val palette = LocalPalette.current
    var query by remember { mutableStateOf("") }
    var showSearch by remember { mutableStateOf(false) }
    var segment by remember { mutableStateOf(0) }
    var typeFilter by remember { mutableStateOf("全部") }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) controller.uploadPickedFile(uri)
    }
    LaunchedEffect(Unit) { controller.loadFiles(query) }
    val meId = controller.me?.id
    val totalSize = controller.files.sumOf { it.size }
    val filteredFiles = controller.files.filter { file ->
        val segmentOk = when (segment) {
            1 -> meId.isNullOrBlank() || file.uploader == meId
            2 -> meId.isNullOrBlank() || file.uploader != meId
            else -> true
        }
        val cat = fileCategoryOf(file.name, file.mime)
        val typeOk = when (typeFilter) {
            "文档" -> cat == FileCategory.DOC
            "图片" -> cat == FileCategory.IMAGE
            "视频" -> cat == FileCategory.VIDEO
            "压缩包" -> cat == FileCategory.ARCHIVE
            else -> true
        }
        segmentOk && typeOk
    }
    ScreenShell(
        title = "文件",
        subtitle = "已使用 ${formatSize(totalSize)} · ${controller.files.size} 个文件",
        onBack = { controller.back() },
        actions = {
            RefreshAction { controller.loadFiles(query) }
            TopActionButton(Icons.Rounded.Search, "搜索") { showSearch = !showSearch }
            TopActionButton(Icons.Rounded.Upload, "上传") { picker.launch("*/*") }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            if (showSearch) {
                Spacer(Modifier.height(6.dp))
                AppTextField(
                    value = query,
                    onValueChange = { query = it; controller.loadFiles(it) },
                    placeholder = "搜索文件名",
                    leadingIcon = Icons.Rounded.Search,
                )
            }
            Spacer(Modifier.height(8.dp))
            SegmentedControl(listOf("全部", "我发送的", "我接收的"), segment) { segment = it }
            Spacer(Modifier.height(8.dp))
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                listOf("全部", "文档", "图片", "视频", "压缩包").forEach { label ->
                    SelectableChip(label, typeFilter == label) { typeFilter = label }
                }
            }
            Spacer(Modifier.height(10.dp))
            controller.uploadProgress?.let { progress ->
                GradientCard(
                    colors = listOf(
                        palette.primary.copy(alpha = 0.10f),
                        palette.green.copy(alpha = 0.06f),
                    ),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconBox(Icons.Rounded.CloudUpload, palette.primary, palette.card, 36.dp, 18.dp, 12.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text("正在上传", fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = palette.text, modifier = Modifier.weight(1f))
                                Text(progress, fontSize = 11.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            Spacer(Modifier.height(7.dp))
                            LinearProgressIndicator(
                                modifier = Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(999.dp)),
                                color = palette.primary,
                                trackColor = palette.cardAlt,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(10.dp))
            }
            SectionTitle("最近文件", "${filteredFiles.size} 个")
            when {
                controller.filesLoading && controller.files.isEmpty() -> LoadingView()
                controller.files.isEmpty() -> EmptyState("暂无文件，点击右上角上传")
                filteredFiles.isEmpty() -> EmptyState("没有符合筛选条件的文件")
                else -> {
                    SectionCard(padding = 0.dp) {
                        filteredFiles.forEach { file ->
                            FileRow(
                                file = file,
                                uploaderLabel = uploaderLabel(controller, file),
                                onClick = { controller.openFile(file) },
                                onDelete = { controller.deleteFile(file.fileId) },
                            )
                        }
                    }
                }
            }
            Spacer(Modifier.height(12.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.greenSoft)
                    .padding(14.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Icon(Icons.Rounded.Shield, contentDescription = null, tint = palette.green, modifier = Modifier.size(16.dp).padding(top = 1.dp))
                Spacer(Modifier.width(8.dp))
                Text("所有文件上传后自动进行病毒扫描，仅企业成员可访问。", fontSize = 11.sp, color = palette.sub, lineHeight = 16.sp)
            }
            Spacer(Modifier.height(18.dp))
        }
    }
}

private fun uploaderLabel(controller: AppController, file: FileMeta): String {
    val meId = controller.me?.id
    if (file.uploader.isBlank()) return ""
    if (!meId.isNullOrBlank() && file.uploader == meId) return "我发送的"
    val name = controller.userById(file.uploader)?.name
    if (!name.isNullOrBlank()) return "$name 发送"
    return "上传者 ${file.uploader.take(8)}"
}

@Composable
private fun FileRow(
    file: FileMeta,
    uploaderLabel: String,
    onClick: () -> Unit,
    onDelete: () -> Unit,
) {
    val palette = LocalPalette.current
    val cat = fileCategoryOf(file.name, file.mime)
    val color = fileColorFor(cat, palette)
    val metaParts = buildList {
        add(fileTypeLabel(file.name, file.mime))
        add(formatSize(file.size))
        if (uploaderLabel.isNotBlank()) add(uploaderLabel)
        if (file.createdAt > 0) add(formatSmartTime(file.createdAt))
    }
    Column {
        Row(
            modifier = Modifier.fillMaxWidth().clickable { onClick() }.padding(start = 12.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconBox(fileIconFor(cat), Color.White, color, 38.dp, 19.dp, 12.dp)
            Spacer(Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(file.name, fontSize = 12.8.sp, fontWeight = FontWeight.SemiBold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(2.dp))
                Text(metaParts.joinToString(" · "), fontSize = 11.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            IconButton(onClick = onDelete, modifier = Modifier.size(34.dp)) {
                Icon(Icons.Rounded.Delete, contentDescription = "删除", tint = palette.muted, modifier = Modifier.size(18.dp))
            }
            Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
        }
        Box(Modifier.fillMaxWidth().padding(start = 60.dp, end = 12.dp).height(1.dp).background(palette.line))
    }
}

// ==================== 文件预览 ====================

@Composable
fun FilePreviewScreen(controller: AppController, fileId: String?) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    val file = controller.currentFile?.takeIf { fileId == null || it.fileId == fileId }
    var showMore by remember { mutableStateOf(false) }
    LaunchedEffect(fileId) {
        if (file == null && !fileId.isNullOrBlank()) {
            controller.loadFileMeta(fileId)
        }
    }
    val isImage = file != null && fileCategoryOf(file.name, file.mime) == FileCategory.IMAGE
    var bitmap by remember(file?.fileId) { mutableStateOf<Bitmap?>(null) }
    var imageLoading by remember(file?.fileId) { mutableStateOf(false) }
    var imageFailed by remember(file?.fileId) { mutableStateOf(false) }
    LaunchedEffect(file?.fileId, isImage) {
        val f = file ?: return@LaunchedEffect
        if (!isImage) return@LaunchedEffect
        imageLoading = true
        imageFailed = false
        val url = controller.resolveDownloadUrl(f.fileId)
        if (url == null) {
            imageLoading = false
            imageFailed = true
            return@LaunchedEffect
        }
        val loaded = withContext(Dispatchers.IO) {
            runCatching {
                val conn = URL(url).openConnection() as java.net.HttpURLConnection
                conn.instanceFollowRedirects = false
                conn.connectTimeout = 8000
                conn.readTimeout = 8000
                if (conn.responseCode !in 200..299) return@runCatching null
                conn.inputStream.use { BitmapFactory.decodeStream(it) }
            }.getOrNull()
        }
        bitmap = loaded
        if (loaded == null) imageFailed = true
        imageLoading = false
    }
    ScreenShell(
        title = "文件预览",
        onBack = { controller.back() },
        actions = {
            TopActionButton(Icons.Rounded.MoreVert, "更多") { showMore = true }
        },
    ) {
        if (file == null) {
            LoadingView()
        } else {
            val cat = fileCategoryOf(file.name, file.mime)
            val color = fileColorFor(cat, palette)
            val typeLabel = fileTypeLabel(file.name, file.mime)
            val uploader = uploaderLabel(controller, file)
            Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(300.dp)
                        .clip(RoundedCornerShape(18.dp))
                        .background(Brush.linearGradient(listOf(palette.cardAlt, palette.primarySoft.copy(alpha = 0.55f)))),
                    contentAlignment = Alignment.Center,
                ) {
                    when {
                        isImage && bitmap != null -> androidx.compose.foundation.Image(
                            bitmap = bitmap!!.asImageBitmap(),
                            contentDescription = file.name,
                            modifier = Modifier.fillMaxSize(),
                            contentScale = ContentScale.Fit,
                        )
                        isImage && imageLoading -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            CircularProgressIndicator(modifier = Modifier.size(24.dp), color = palette.primary, strokeWidth = 2.dp)
                            Spacer(Modifier.height(8.dp))
                            Text("图片加载中…", fontSize = 11.sp, color = palette.sub)
                        }
                        else -> Column(
                            modifier = Modifier.padding(24.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                        ) {
                            Box(
                                modifier = Modifier.size(86.dp).clip(RoundedCornerShape(24.dp)).background(color),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(fileIconFor(cat), contentDescription = null, tint = Color.White, modifier = Modifier.size(42.dp))
                            }
                            Spacer(Modifier.height(14.dp))
                            Text(
                                file.name,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = palette.text,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Spacer(Modifier.height(4.dp))
                            Text(
                                "$typeLabel · ${formatSize(file.size)}" + if (isImage && imageFailed) " · 图片加载失败" else "",
                                fontSize = 11.sp,
                                color = palette.muted,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                SectionCard {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconBox(fileIconFor(cat), color, color.copy(alpha = 0.12f), 38.dp, 19.dp, 12.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(file.name, fontSize = 12.8.sp, fontWeight = FontWeight.SemiBold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text("$typeLabel · ${formatSize(file.size)}", fontSize = 11.sp, color = palette.muted)
                        }
                        Pill(cat.label, color.copy(alpha = 0.12f), color)
                    }
                    Spacer(Modifier.height(10.dp))
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    KVRow("文件大小", formatSize(file.size))
                    KVRow("文件类型", file.mime.ifBlank { typeLabel })
                    if (uploader.isNotBlank()) KVRow("上传者", uploader)
                    if (file.createdAt > 0) KVRow("上传时间", formatDateTime(file.createdAt))
                    if (file.sha256.isNotBlank()) {
                        KVRow("SHA-256", file.sha256.take(24) + if (file.sha256.length > 24) "…" else "", showDivider = false)
                    }
                }
                Spacer(Modifier.height(12.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    PrimaryButton(
                        text = "下载",
                        modifier = Modifier.weight(1f),
                        onClick = {
                            controller.downloadFile(file.fileId, file.name) { saved ->
                                if (saved != null) {
                                    runCatching {
                                        val uri = FileProvider.getUriForFile(
                                            context,
                                            "${context.packageName}.fileprovider",
                                            saved,
                                        )
                                        val intent = Intent(Intent.ACTION_VIEW).apply {
                                            setDataAndType(uri, file.mime.ifBlank { "*/*" })
                                            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                                        }
                                        context.startActivity(Intent.createChooser(intent, "打开文件"))
                                    }.onFailure {
                                        controller.showNotice("文件已下载到缓存：${saved.name}")
                                    }
                                }
                            }
                        },
                    )
                    GhostButton(
                        text = "转发",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.showNotice("请在会话中选择文件消息进行转发") },
                    )
                }
                Spacer(Modifier.height(18.dp))
            }
        }
    }
    if (showMore && file != null) {
        AlertDialog(
            onDismissRequest = { showMore = false },
            title = { Text("文件操作") },
            text = {
                Column {
                    TextButton(onClick = {
                        showMore = false
                        controller.loadFileMeta(file.fileId)
                        controller.showNotice("已刷新文件信息")
                    }) { Text("刷新文件信息") }
                    TextButton(onClick = {
                        showMore = false
                        copyToClipboard(context, "文件 ID", file.fileId)
                        controller.showNotice("文件 ID 已复制")
                    }) { Text("复制文件 ID") }
                    TextButton(onClick = {
                        showMore = false
                        controller.deleteFile(file.fileId)
                        controller.back()
                    }) { Text("删除文件", color = palette.red) }
                }
            },
            confirmButton = { TextButton(onClick = { showMore = false }) { Text("关闭") } },
        )
    }
}

// ==================== 邮件列表 ====================

@Composable
fun MailListScreen(controller: AppController) {
    val palette = LocalPalette.current
    var query by remember { mutableStateOf("") }
    var showSearch by remember { mutableStateOf(false) }
    var mailFilter by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) {
        controller.loadMailAccount()
        controller.loadMailFolders()
        controller.loadMails(controller.mailFolder)
    }
    if (controller.mailUnconfigured) {
        MailLoginScreen(
            controller = controller,
            onBound = {
                controller.loadMailFolders()
                controller.loadMails(controller.mailFolder)
            },
        )
        return
    }
    val folders = controller.mailFolders
    val visibleMails = controller.mails.filter { mail ->
        when (mailFilter) {
            "unread" -> !mail.read
            "starred" -> mail.flagged
            else -> true
        }
    }
    val email = controller.mailAccount?.takeIf { it.configured }?.email?.takeIf { it.isNotBlank() }
        ?: controller.profile?.email?.takeIf { it.isNotBlank() }
        ?: controller.me?.username
        ?: "未绑定邮箱"
    ScreenShell(
        title = "邮件",
        subtitle = email,
        onBack = { controller.back() },
        actions = {
            RefreshAction { controller.loadMails(controller.mailFolder, query) }
            TopActionButton(Icons.Rounded.Search, "搜索邮件") { showSearch = !showSearch }
            TopActionButton(Icons.Rounded.Edit, "写邮件") { controller.navigate("mail-compose") }
            TopActionButton(Icons.Rounded.Settings, "配置邮件服务") { controller.navigate("mail-account") }
        },
        scrollable = false,
    ) {
        Box(modifier = Modifier.fillMaxSize()) {
            Column(modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
                if (showSearch || query.isNotBlank()) {
                    Column(modifier = Modifier.padding(horizontal = 14.dp)) {
                        Spacer(Modifier.height(4.dp))
                        AppTextField(
                            value = query,
                            onValueChange = { query = it; controller.loadMails(controller.mailFolder, it) },
                            placeholder = "搜索邮件",
                            leadingIcon = Icons.Rounded.Search,
                        )
                    }
                }
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 14.dp, vertical = 8.dp),
                    horizontalArrangement = Arrangement.spacedBy(7.dp),
                ) {
                    folders.forEach { folder ->
                        val selected = mailFilter == null && controller.mailFolder == folder.id
                        SelectableChip(
                            if (folder.unread > 0) "${folder.label} ${folder.unread}" else folder.label,
                            selected,
                        ) {
                            mailFilter = null
                            controller.loadMails(folder.id, query)
                        }
                    }
                    if (folders.isNotEmpty()) {
                        SelectableChip("未读", mailFilter == "unread") { mailFilter = "unread" }
                        SelectableChip("星标", mailFilter == "starred") { mailFilter = "starred" }
                    }
                }
                when {
                    !controller.mailError.isNullOrBlank() && controller.mails.isEmpty() -> {
                        EmptyState(controller.mailError ?: "邮箱未配置")
                    }
                    controller.mailLoading && controller.mails.isEmpty() -> LoadingView()
                    visibleMails.isEmpty() -> EmptyState("当前文件夹暂无邮件")
                    else -> {
                        SectionCard(padding = 0.dp, modifier = Modifier.padding(horizontal = 14.dp)) {
                            visibleMails.forEachIndexed { index, mail ->
                                MailRow(mail) { controller.openMail(mail.id) }
                                if (index != visibleMails.lastIndex) {
                                    Box(Modifier.fillMaxWidth().padding(start = 60.dp, end = 14.dp).height(1.dp).background(palette.line))
                                }
                            }
                        }
                    }
                }
                Spacer(Modifier.height(90.dp))
            }
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = 16.dp, bottom = 18.dp)
                    .size(52.dp)
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.primary)
                    .clickable { controller.navigate("mail-compose") },
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Edit, contentDescription = "写邮件", tint = Color.White, modifier = Modifier.size(24.dp))
            }
        }
    }
}

@Composable
private fun MailRow(mail: MailSummary, onClick: () -> Unit) {
    val palette = LocalPalette.current
    val senderName = mail.from.name.ifBlank { mail.from.addr }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (!mail.read) palette.primarySoft.copy(alpha = 0.45f) else palette.card)
            .clickable { onClick() }
            .padding(horizontal = 12.dp, vertical = 12.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Avatar(senderName, "", 34.dp)
            Spacer(Modifier.width(9.dp))
            Text(
                senderName,
                fontSize = 12.5.sp,
                fontWeight = FontWeight.Bold,
                color = palette.text,
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (mail.flagged) {
                Pill("星标", palette.amberSoft, palette.amber)
                Spacer(Modifier.width(6.dp))
            }
            Text(formatTime(mail.ts), fontSize = 10.5.sp, color = palette.muted)
        }
        Spacer(Modifier.height(3.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (!mail.read) {
                Box(Modifier.size(6.dp).clip(CircleShape).background(palette.primary))
                Spacer(Modifier.width(5.dp))
            }
            Text(
                mail.subject.ifBlank { "（无主题）" },
                fontSize = 12.sp,
                fontWeight = if (mail.read) FontWeight.Medium else FontWeight.Bold,
                color = palette.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (mail.preview.isNotBlank()) {
            Spacer(Modifier.height(2.dp))
            Text(mail.preview, fontSize = 11.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

// ==================== 邮件阅读 ====================

@Composable
fun MailReadScreen(controller: AppController, mailId: String?) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    var showMore by remember { mutableStateOf(false) }
    var downloadingIndex by remember { mutableStateOf<Int?>(null) }
    LaunchedEffect(mailId) {
        if (mailId != null && controller.currentMail?.summary?.id != mailId) controller.loadMailDetail(mailId)
    }
    val mail = controller.currentMail?.takeIf { mailId == null || it.summary.id == mailId }
    fun archiveMail(id: String) {
        controller.scope.launch {
            val ok = withContext(Dispatchers.IO) {
                runCatching { controller.repo.moveMail(id, "archive") }.isSuccess
            }
            controller.showNotice(if (ok) "邮件已归档" else "归档失败")
            if (ok) controller.back()
        }
    }
    fun trashMail(id: String) {
        controller.scope.launch {
            val ok = withContext(Dispatchers.IO) {
                runCatching { controller.repo.moveMail(id, "trash") }.isSuccess
            }
            controller.showNotice(if (ok) "已移到回收站" else "操作失败")
            if (ok) controller.back()
        }
    }
    ScreenShell(
        title = "邮件详情",
        onBack = { controller.back() },
        actions = {
            if (mail != null) {
                TopActionButton(
                    if (mail.summary.flagged) Icons.Rounded.Star else Icons.Rounded.StarBorder,
                    "星标",
                ) { controller.setMailFlagged(mail.summary.id, !mail.summary.flagged) }
                TopActionButton(Icons.Rounded.Archive, "归档") { archiveMail(mail.summary.id) }
                TopActionButton(Icons.Rounded.MoreVert, "更多") { showMore = true }
            }
        },
    ) {
        if (mail == null) {
            if (!controller.mailError.isNullOrBlank()) EmptyState(controller.mailError ?: "加载失败") else LoadingView()
        } else {
            Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                Text(
                    mail.summary.subject.ifBlank { "（无主题）" },
                    fontSize = 18.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.text,
                    lineHeight = 25.sp,
                    modifier = Modifier.padding(top = 4.dp, bottom = 12.dp),
                )
                SectionCard {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Avatar(mail.summary.from.name.ifBlank { mail.summary.from.addr }, "", 34.dp)
                        Spacer(Modifier.width(9.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    mail.summary.from.name.ifBlank { mail.summary.from.addr },
                                    fontSize = 12.5.sp,
                                    fontWeight = FontWeight.Bold,
                                    color = palette.text,
                                    modifier = Modifier.weight(1f),
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(formatTime(mail.summary.ts), fontSize = 10.5.sp, color = palette.muted)
                            }
                            Text("发件人：${mail.summary.from.addr}", fontSize = 11.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    }
                    if (mail.summary.to.isNotEmpty()) {
                        Spacer(Modifier.height(8.dp))
                        Text(
                            "收件人：${mail.summary.to.joinToString("、") { it.name.ifBlank { it.addr } }}",
                            fontSize = 11.sp,
                            color = palette.muted,
                        )
                    }
                    Spacer(Modifier.height(10.dp))
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    Spacer(Modifier.height(12.dp))
                    val body = mail.body.ifBlank {
                        mail.bodyHtml.replace(Regex("<[^>]+>"), " ").replace(Regex("\\s+"), " ").trim()
                    }
                    Text(body.ifBlank { "（无正文）" }, fontSize = 12.5.sp, color = palette.sub, lineHeight = 22.sp)
                }
                if (mail.attachments.isNotEmpty()) {
                    Spacer(Modifier.height(12.dp))
                    SectionCard {
                        mail.attachments.forEachIndexed { index, att ->
                            AttachmentRow(
                                attachment = att,
                                downloading = downloadingIndex == att.index,
                                onClick = {
                                    if (downloadingIndex == null) {
                                        downloadingIndex = att.index
                                        controller.scope.launch {
                                            val saved = withContext(Dispatchers.IO) {
                                                val dest = controller.prepareSharedFile(
                                                    "mail",
                                                    att.name.ifBlank { "attachment_${att.index}" },
                                                )
                                                runCatching {
                                                    controller.cleanupSharedFiles()
                                                    controller.api.downloadPathToFile(
                                                        "/api/v1/mail/messages/${mail.summary.id}/attachments/${att.index}",
                                                        dest,
                                                        MAX_MAIL_ATTACHMENT_BYTES,
                                                    )
                                                    dest
                                                }.getOrNull()
                                            }
                                            downloadingIndex = null
                                            if (saved == null) {
                                                controller.showNotice("附件下载失败")
                                            } else {
                                                runCatching {
                                                    val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", saved)
                                                    val intent = Intent(Intent.ACTION_VIEW).apply {
                                                        setDataAndType(uri, att.mime.ifBlank { "*/*" })
                                                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                                                    }
                                                    context.startActivity(Intent.createChooser(intent, "打开附件"))
                                                }.onFailure {
                                                    controller.showNotice("附件已下载到缓存：${saved.name}")
                                                }
                                            }
                                        }
                                    }
                                },
                            )
                            if (index != mail.attachments.lastIndex) {
                                Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line).padding(top = 6.dp))
                                Spacer(Modifier.height(6.dp))
                            }
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    PrimaryButton(
                        text = "回复",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.navigate("mail-compose", "reply:${mail.summary.from.addr}") },
                    )
                    GhostButton(
                        text = "转发",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.navigate("mail-compose", "forward:${mail.summary.id}") },
                    )
                }
                Spacer(Modifier.height(18.dp))
            }
        }
    }
    if (showMore && mail != null) {
        AlertDialog(
            onDismissRequest = { showMore = false },
            title = { Text("邮件操作") },
            text = {
                Column {
                    TextButton(onClick = {
                        showMore = false
                        archiveMail(mail.summary.id)
                    }) { Text("归档") }
                    TextButton(onClick = {
                        showMore = false
                        trashMail(mail.summary.id)
                    }) { Text("移到回收站") }
                    TextButton(onClick = {
                        showMore = false
                        controller.deleteMail(mail.summary.id)
                    }) { Text("删除邮件", color = palette.red) }
                }
            },
            confirmButton = { TextButton(onClick = { showMore = false }) { Text("关闭") } },
        )
    }
}

@Composable
private fun AttachmentRow(
    attachment: MailAttachment,
    downloading: Boolean,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    val cat = fileCategoryOf(attachment.name, attachment.mime)
    val color = fileColorFor(cat, palette)
    Row(
        modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).clickable(enabled = !downloading) { onClick() }.padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconBox(fileIconFor(cat), color, color.copy(alpha = 0.12f), 38.dp, 19.dp, 12.dp)
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(attachment.name, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text("${fileTypeLabel(attachment.name, attachment.mime)} · ${formatSize(attachment.size)}", fontSize = 11.sp, color = palette.muted)
        }
        if (downloading) {
            CircularProgressIndicator(modifier = Modifier.size(16.dp), color = palette.primary, strokeWidth = 2.dp)
        } else {
            IconBox(Icons.Rounded.Download, palette.primary, palette.primarySoft, 30.dp, 16.dp, 9.dp)
        }
    }
}

// ==================== 写邮件 ====================

@Composable
fun MailComposeScreen(controller: AppController, arg: String?) {
    val palette = LocalPalette.current
    val forwardSource = remember(arg) {
        val a = arg
        if (a != null && a.startsWith("forward:")) {
            controller.currentMail?.takeIf { it.summary.id == a.removePrefix("forward:") }
        } else {
            null
        }
    }
    var to by remember {
        val a = arg
        mutableStateOf(if (a != null && a.startsWith("reply:")) a.removePrefix("reply:") else "")
    }
    var cc by remember { mutableStateOf("") }
    var subject by remember {
        mutableStateOf(
            when {
                arg?.startsWith("forward:") == true && forwardSource != null -> "Fwd: ${forwardSource.summary.subject}"
                else -> ""
            },
        )
    }
    var body by remember {
        mutableStateOf(
            when {
                arg?.startsWith("forward:") == true && forwardSource != null -> {
                    val original = forwardSource.body.ifBlank {
                        forwardSource.bodyHtml.replace(Regex("<[^>]+>"), " ").replace(Regex("\\s+"), " ").trim()
                    }
                    "\n\n-------- 转发的邮件 --------\n发件人：${forwardSource.summary.from.name.ifBlank { forwardSource.summary.from.addr }}\n主题：${forwardSource.summary.subject}\n\n$original"
                }
                else -> ""
            },
        )
    }
    var sending by remember { mutableStateOf(false) }
    LaunchedEffect(sending) {
        if (sending) {
            delay(8000)
            sending = false
        }
    }
    val canSend = to.isNotBlank() && subject.isNotBlank() && body.isNotBlank()
    fun submit() {
        if (!canSend || sending) return
        sending = true
        controller.sendMail(to, subject, body, cc) {
            sending = false
            controller.back()
        }
    }
    ScreenShell(
        title = "写邮件",
        onBack = { controller.back() },
        actions = {
            Box(
                modifier = Modifier
                    .padding(end = 6.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(if (canSend && !sending) palette.primary else palette.muted)
                    .clickable(enabled = canSend && !sending) { submit() }
                    .padding(horizontal = 12.dp, vertical = 7.dp),
                contentAlignment = Alignment.Center,
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (sending) {
                        CircularProgressIndicator(modifier = Modifier.size(13.dp), color = Color.White, strokeWidth = 2.dp)
                    } else {
                        Icon(Icons.Rounded.Send, contentDescription = null, tint = Color.White, modifier = Modifier.size(14.dp))
                    }
                    Spacer(Modifier.width(4.dp))
                    Text("发送", color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Bold)
                }
            }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
            SectionCard(padding = 0.dp) {
                ComposeFieldRow("收件人") {
                    AppTextField(
                        value = to,
                        onValueChange = { to = it },
                        placeholder = "收件人（多个用逗号分隔）",
                        leadingIcon = Icons.Rounded.Person,
                    )
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                ComposeFieldRow("抄送") {
                    AppTextField(
                        value = cc,
                        onValueChange = { cc = it },
                        placeholder = "抄送（可选）",
                        leadingIcon = Icons.Rounded.Email,
                    )
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                ComposeFieldRow("主题") {
                    AppTextField(
                        value = subject,
                        onValueChange = { subject = it },
                        placeholder = "邮件主题",
                    )
                }
            }
            Spacer(Modifier.height(12.dp))
            SectionCard {
                AppTextField(
                    value = body,
                    onValueChange = { body = it },
                    placeholder = "正文",
                    singleLine = false,
                    minLines = 9,
                )
            }
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                SecondaryButton(
                    text = "添加附件",
                    modifier = Modifier.weight(1f),
                    onClick = { controller.showNotice("当前服务端暂不支持邮件附件") },
                )
                SecondaryButton(
                    text = "插入图片",
                    modifier = Modifier.weight(1f),
                    onClick = { controller.showNotice("当前服务端暂不支持邮件内嵌图片") },
                )
            }
            Spacer(Modifier.height(12.dp))
            if (cc.isNotBlank()) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(18.dp))
                        .background(palette.amberSoft)
                        .padding(14.dp),
                    verticalAlignment = Alignment.Top,
                ) {
                    Icon(Icons.Rounded.WarningAmber, contentDescription = null, tint = palette.amber, modifier = Modifier.size(16.dp).padding(top = 1.dp))
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "提示：当前服务端尚未启用抄送字段，发送时会明确提示且不会静默丢弃",
                        fontSize = 11.sp,
                        color = palette.sub,
                        lineHeight = 16.sp,
                    )
                }
            } else {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(18.dp))
                        .background(palette.amberSoft)
                        .padding(14.dp),
                    verticalAlignment = Alignment.Top,
                ) {
                    Icon(Icons.Rounded.WarningAmber, contentDescription = null, tint = palette.amber, modifier = Modifier.size(16.dp).padding(top = 1.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("发送后将同步到“已发送”文件夹，请确认收件人与主题无误。", fontSize = 11.sp, color = palette.sub, lineHeight = 16.sp)
                }
            }
            Spacer(Modifier.height(14.dp))
            PrimaryButton(
                text = if (sending) "发送中…" else "发送",
                enabled = canSend,
                loading = sending,
                onClick = { submit() },
            )
            Spacer(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun ComposeFieldRow(label: String, content: @Composable () -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 8.dp, top = 4.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label, fontSize = 12.sp, color = palette.muted, modifier = Modifier.width(48.dp))
        Box(modifier = Modifier.weight(1f)) { content() }
    }
}

// ==================== 待办列表 ====================

@Composable
fun TodoListScreen(controller: AppController) {
    val palette = LocalPalette.current
    var segment by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) { if (controller.tasks.isEmpty()) controller.loadTasks("all") }
    val doneCount = controller.tasks.count { it.status == "done" }
    val openCount = controller.tasks.count { it.status != "done" }
    val total = controller.tasks.size
    val progress = if (total > 0) doneCount.toFloat() / total.toFloat() else 0f
    val visibleTasks = when (segment) {
        0 -> controller.tasks.filter { it.status != "done" }
        1 -> controller.tasks.filter { it.status != "done" && it.dueAt != null }.sortedBy { it.dueAt }
        else -> controller.tasks.filter { it.status == "done" }
    }
    ScreenShell(
        title = "待办",
        subtitle = "今天完成 $doneCount / $total",
        onBack = { controller.back() },
        actions = {
            RefreshAction { controller.loadTasks("all") }
            TopActionButton(Icons.Rounded.Add, "新建待办") { controller.navigate("todo-edit") }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            Spacer(Modifier.height(4.dp))
            SegmentedControl(listOf("今天", "即将到期", "已完成"), segment) { segment = it }
            Spacer(Modifier.height(12.dp))
            GradientCard(
                colors = listOf(
                    palette.green.copy(alpha = 0.12f),
                    palette.primary.copy(alpha = 0.06f),
                ),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("今日进度", fontSize = 11.sp, color = palette.muted)
                        Spacer(Modifier.height(2.dp))
                        Text(
                            "已完成 $doneCount 项，剩余 $openCount 项",
                            fontSize = 16.sp,
                            fontWeight = FontWeight.Bold,
                            color = palette.text,
                        )
                    }
                    ProgressRing(progress, "${(progress * 100).toInt()}%", 52.dp)
                }
            }
            Spacer(Modifier.height(12.dp))
            when {
                controller.tasksLoading && controller.tasks.isEmpty() -> LoadingView()
                visibleTasks.isEmpty() -> {
                    EmptyState(
                        when (segment) {
                            0 -> "暂无待办，点击右上角创建"
                            1 -> "暂无即将到期的待办"
                            else -> "暂无已完成的待办"
                        },
                    )
                }
                else -> {
                    visibleTasks.forEach { task ->
                        TodoCard(controller, task)
                        Spacer(Modifier.height(9.dp))
                    }
                }
            }
            if (doneCount > 0) {
                Text(
                    "已完成事项已自动归档",
                    fontSize = 11.sp,
                    color = palette.muted,
                    modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                )
            }
            Spacer(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun TodoCard(controller: AppController, task: TaskItem) {
    val palette = LocalPalette.current
    val done = task.status == "done"
    val (pBg, pFg) = priorityColors(task.priority, palette)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(16.dp))
            .background(palette.card)
            .border(1.dp, palette.line, RoundedCornerShape(16.dp))
            .clickable { controller.openTask(task.id) }
            .padding(12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Box(
            modifier = Modifier
                .padding(top = 1.dp)
                .size(22.dp)
                .clip(CircleShape)
                .background(if (done) palette.green else Color.Transparent)
                .border(1.8.dp, if (done) palette.green else palette.line, CircleShape)
                .clickable { controller.toggleTaskDone(task) },
            contentAlignment = Alignment.Center,
        ) {
            if (done) {
                Icon(Icons.Rounded.Check, contentDescription = "完成", tint = Color.White, modifier = Modifier.size(14.dp))
            }
        }
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                task.title,
                fontSize = 12.8.sp,
                fontWeight = FontWeight.SemiBold,
                color = if (done) palette.muted else palette.text,
                textDecoration = if (done) TextDecoration.LineThrough else null,
                lineHeight = 18.sp,
            )
            Spacer(Modifier.height(7.dp))
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Pill(priorityLabel(task.priority), pBg, pFg)
                if (task.dueAt != null) {
                    Text(formatSmartTime(task.dueAt), fontSize = 11.sp, color = palette.muted)
                }
                if (task.project.isNotBlank()) {
                    Pill(task.project, palette.purpleSoft, palette.purple)
                }
                task.tags.take(3).forEach { tag ->
                    Pill(tag, palette.primarySoft, palette.primary)
                }
            }
        }
        Spacer(Modifier.width(6.dp))
        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp).padding(top = 3.dp))
    }
}

// ==================== 待办详情 ====================

@Composable
fun TodoDetailScreen(controller: AppController, taskId: String?) {
    val palette = LocalPalette.current
    val task = controller.currentTask?.takeIf { taskId == null || it.id == taskId }
    var comment by remember { mutableStateOf("") }
    LaunchedEffect(taskId) {
        if (taskId != null && task?.id != taskId) {
            controller.loadTaskDetail(taskId)
        }
    }
    ScreenShell(
        title = "待办详情",
        onBack = { controller.back() },
        actions = {
            if (task != null) TopActionButton(Icons.Rounded.Edit, "编辑") { controller.navigate("todo-edit", task.id) }
        },
    ) {
        if (task == null) {
            LoadingView()
        } else {
            val done = task.status == "done"
            val (pBg, pFg) = priorityColors(task.priority, palette)
            val assignee = controller.userById(task.assigneeId)?.name
            val group = controller.conversations.firstOrNull { it.isGroup && it.title == task.project }
            Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                SectionCard {
                    Row(verticalAlignment = Alignment.Top) {
                        Box(
                            modifier = Modifier
                                .padding(top = 2.dp)
                                .size(24.dp)
                                .clip(CircleShape)
                                .background(if (done) palette.green else Color.Transparent)
                                .border(1.8.dp, if (done) palette.green else palette.line, CircleShape)
                                .clickable { controller.toggleTaskDone(task) },
                            contentAlignment = Alignment.Center,
                        ) {
                            if (done) Icon(Icons.Rounded.Check, contentDescription = "完成", tint = Color.White, modifier = Modifier.size(15.dp))
                        }
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                task.title,
                                fontSize = 16.sp,
                                fontWeight = FontWeight.Bold,
                                color = palette.text,
                                lineHeight = 22.sp,
                                textDecoration = if (done) TextDecoration.LineThrough else null,
                            )
                            Spacer(Modifier.height(8.dp))
                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                Pill(priorityLabel(task.priority), pBg, pFg)
                                Pill(
                                    when (task.status) { "done" -> "已完成"; "doing" -> "进行中"; else -> "待处理" },
                                    if (done) palette.greenSoft else palette.primarySoft,
                                    if (done) palette.green else palette.primary,
                                )
                            }
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    task.dueAt?.let { due ->
                        KVRow("截止时间", formatDateTime(due))
                    }
                    if (!assignee.isNullOrBlank()) {
                        KVRow("负责人", assignee)
                    }
                    if (task.project.isNotBlank()) {
                        KVRow(if (group != null) "关联群聊" else "关联项目", task.project, palette.primary)
                    }
                    if (task.tags.isNotEmpty()) {
                        KVRow("标签", task.tags.joinToString("、"), showDivider = false)
                    }
                }
                if (task.description.isNotBlank()) {
                    SectionTitle("任务描述")
                    SectionCard {
                        Text(task.description, fontSize = 12.5.sp, color = palette.sub, lineHeight = 20.sp)
                    }
                }
                if (task.subtasks.isNotEmpty()) {
                    val subDone = task.subtasks.count { it.done }
                    SectionTitle("子任务", "$subDone / ${task.subtasks.size}")
                    SectionCard(padding = 0.dp) {
                        task.subtasks.forEachIndexed { index, sub ->
                            Row(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(20.dp)
                                        .clip(CircleShape)
                                        .background(if (sub.done) palette.green else Color.Transparent)
                                        .border(1.6.dp, if (sub.done) palette.green else palette.line, CircleShape),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    if (sub.done) Icon(Icons.Rounded.Check, contentDescription = null, tint = Color.White, modifier = Modifier.size(13.dp))
                                }
                                Spacer(Modifier.width(10.dp))
                                Text(
                                    sub.title,
                                    fontSize = 12.sp,
                                    color = if (sub.done) palette.muted else palette.text,
                                    textDecoration = if (sub.done) TextDecoration.LineThrough else null,
                                    modifier = Modifier.weight(1f),
                                )
                            }
                            if (index != task.subtasks.lastIndex) {
                                Box(Modifier.fillMaxWidth().padding(horizontal = 14.dp).height(1.dp).background(palette.line))
                            }
                        }
                    }
                }
                SectionTitle("评论", "${task.comments.size} 条")
                SectionCard {
                    if (task.comments.isEmpty()) {
                        Text("暂无评论", fontSize = 12.sp, color = palette.muted)
                    } else {
                        task.comments.forEach { c ->
                            Column(modifier = Modifier.padding(vertical = 5.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text(c.author.ifBlank { "成员" }, fontSize = 12.sp, color = palette.primary, fontWeight = FontWeight.Medium)
                                    Spacer(Modifier.width(8.dp))
                                    Text(formatTime(c.ts), fontSize = 10.sp, color = palette.muted)
                                }
                                Spacer(Modifier.height(2.dp))
                                Text(c.text, fontSize = 13.sp, color = palette.text, lineHeight = 19.sp)
                            }
                        }
                    }
                    Spacer(Modifier.height(8.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        AppTextField(value = comment, onValueChange = { comment = it }, placeholder = "添加评论", modifier = Modifier.weight(1f))
                        IconButton(onClick = {
                            if (comment.isNotBlank()) {
                                controller.commentTask(task.id, comment.trim())
                                comment = ""
                            }
                        }) {
                            Icon(Icons.Rounded.Send, contentDescription = "发送评论", tint = palette.primary)
                        }
                    }
                }
                Spacer(Modifier.height(16.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    PrimaryButton(
                        text = if (done) "标记未完成" else "标记完成",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.toggleTaskDone(task) },
                    )
                    SecondaryButton(
                        text = "编辑待办",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.navigate("todo-edit", task.id) },
                    )
                }
                Spacer(Modifier.height(10.dp))
                SecondaryButton(
                    text = "删除待办",
                    modifier = Modifier.fillMaxWidth(),
                    onClick = { controller.deleteTask(task.id) },
                )
                Spacer(Modifier.height(18.dp))
            }
        }
    }
}

// ==================== 新建/编辑待办 ====================

@Composable
fun TodoEditScreen(controller: AppController, taskId: String?) {
    val palette = LocalPalette.current
    val editing = if (taskId != null) controller.currentTask?.takeIf { it.id == taskId } else null
    var title by remember { mutableStateOf(editing?.title ?: "") }
    var description by remember { mutableStateOf(editing?.description ?: "") }
    var priority by remember { mutableStateOf(editing?.priority ?: "normal") }
    var assigneeId by remember { mutableStateOf(editing?.assigneeId ?: "") }
    var dueAt by remember { mutableStateOf(editing?.dueAt) }
    var reminderOn by remember { mutableStateOf((editing?.remindBeforeMin ?: 0) > 0) }
    var reminderTouched by remember { mutableStateOf(false) }
    var selectedGroupId by remember { mutableStateOf("") }
    var groupTouched by remember { mutableStateOf(false) }
    var showAssignee by remember { mutableStateOf(false) }
    var showGroups by remember { mutableStateOf(false) }
    var showDatePicker by remember { mutableStateOf(false) }
    var showTimePicker by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var initialized by remember { mutableStateOf(editing != null) }
    LaunchedEffect(saving) {
        if (saving) {
            delay(8000)
            saving = false
        }
    }
    LaunchedEffect(Unit) {
        if (controller.users.isEmpty()) controller.loadContacts()
        if (controller.conversations.isEmpty()) controller.loadConversations()
    }
    LaunchedEffect(taskId) {
        if (taskId != null && controller.currentTask?.id != taskId) {
            controller.loadTaskDetail(taskId)
        }
    }
    LaunchedEffect(editing?.id) {
        if (!initialized && editing != null) {
            title = editing.title
            description = editing.description
            priority = editing.priority
            assigneeId = editing.assigneeId
            dueAt = editing.dueAt
            reminderOn = editing.remindBeforeMin > 0
            initialized = true
        }
    }
    LaunchedEffect(editing?.id, editing?.project, controller.conversations.size) {
        if (editing != null && selectedGroupId.isBlank()) {
            val matched = controller.conversations.firstOrNull { it.isGroup && it.title == editing.project }
            if (matched != null) selectedGroupId = matched.id
        }
    }
    val groups = controller.conversations.filter { it.isGroup }
    val selectedGroup = groups.firstOrNull { it.id == selectedGroupId }
    fun submit() {
        if (title.isBlank() || saving) return
        saving = true
        val groupTitle = selectedGroup?.title
        val remindValue = if (reminderTouched) (if (reminderOn) 30 else 0) else null
        controller.saveTask(taskId, title.trim(), description.trim(), priority, assigneeId, dueAt, remindValue) {
            val saved = controller.currentTask
            if (saved == null) {
                saving = false
                controller.back()
            } else if (groupTouched) {
                controller.scope.launch {
                    runCatching {
                        withContext(Dispatchers.IO) {
                            controller.repo.patchTask(saved.id, JSONObject().put("project", groupTitle ?: JSONObject.NULL))
                        }
                    }
                    saving = false
                    controller.loadTasks()
                    controller.back()
                }
            } else {
                saving = false
                controller.back()
            }
        }
    }
    ScreenShell(
        title = if (taskId == null) "新建待办" else "编辑待办",
        onBack = { controller.back() },
        actions = {
            Box(
                modifier = Modifier
                    .padding(end = 6.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(if (title.isNotBlank() && !saving) palette.primary else palette.muted)
                    .clickable(enabled = title.isNotBlank() && !saving) { submit() }
                    .padding(horizontal = 12.dp, vertical = 7.dp),
            ) {
                Text("保存", color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Bold)
            }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
            Text("待办标题", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            AppTextField(value = title, onValueChange = { title = it }, placeholder = "输入待办标题")
            Spacer(Modifier.height(10.dp))
            Text("详细描述", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            AppTextField(value = description, onValueChange = { description = it }, placeholder = "补充任务描述（可选）", singleLine = false, minLines = 4)
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth().padding(start = 2.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("截止时间", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.weight(1f))
                if (dueAt != null) {
                    Text(
                        "清除",
                        fontSize = 11.sp,
                        color = palette.primary,
                        modifier = Modifier.clickable { dueAt = null }.padding(horizontal = 4.dp, vertical = 2.dp),
                    )
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(palette.card)
                        .border(1.dp, palette.line, RoundedCornerShape(14.dp))
                        .clickable { showDatePicker = true }
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.CalendarMonth, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(
                        dueAt?.let { formatDay(it) } ?: "选择日期",
                        fontSize = 12.5.sp,
                        fontWeight = if (dueAt != null) FontWeight.SemiBold else FontWeight.Normal,
                        color = if (dueAt != null) palette.text else palette.muted,
                        maxLines = 1,
                    )
                }
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(palette.card)
                        .border(1.dp, palette.line, RoundedCornerShape(14.dp))
                        .clickable { showTimePicker = true }
                        .padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(Icons.Rounded.AccessTime, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text(
                        dueAt?.let { formatClock(it) } ?: "选择时间",
                        fontSize = 12.5.sp,
                        fontWeight = if (dueAt != null) FontWeight.SemiBold else FontWeight.Normal,
                        color = if (dueAt != null) palette.text else palette.muted,
                        maxLines = 1,
                    )
                }
            }
            Spacer(Modifier.height(12.dp))
            SectionCard(padding = 0.dp) {
                Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 2.dp)) {
                    SettingSwitchRow(
                        icon = Icons.Rounded.NotificationsActive,
                        title = "到期提醒",
                        desc = if (reminderOn) "提前 30 分钟通知" else "不提醒",
                        checked = reminderOn,
                        onCheckedChange = { reminderOn = it; reminderTouched = true },
                    )
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    Row(
                        modifier = Modifier.fillMaxWidth().clickable { showGroups = true }.padding(vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconBox(Icons.Rounded.Group, palette.sub, palette.cardAlt, 34.dp, 18.dp, 11.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text("关联群聊", fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                            Text(selectedGroup?.name ?: "未关联群聊", fontSize = 11.sp, color = palette.muted)
                        }
                        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                    }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    Row(
                        modifier = Modifier.fillMaxWidth().clickable { showAssignee = true }.padding(vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconBox(Icons.Rounded.Person, palette.sub, palette.cardAlt, 34.dp, 18.dp, 11.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text("负责人", fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                            Text(controller.userById(assigneeId)?.name ?: "未指定", fontSize = 11.sp, color = palette.muted)
                        }
                        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                    }
                }
            }
            Spacer(Modifier.height(12.dp))
            Text("优先级", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                listOf("high" to "高优先级", "normal" to "中优先级", "low" to "低优先级").forEach { (id, label) ->
                    SelectableChip(label, priority == id) { priority = id }
                }
            }
            Spacer(Modifier.height(16.dp))
            PrimaryButton(
                text = if (taskId == null) "创建待办" else "保存待办",
                enabled = title.isNotBlank(),
                loading = saving,
                onClick = { submit() },
            )
            Spacer(Modifier.height(18.dp))
        }
    }
    if (showDatePicker) {
        TodoDatePickerSheet(
            initial = dueAt ?: todoDefaultDue(),
            onDismiss = { showDatePicker = false },
            onConfirm = {
                dueAt = it
                showDatePicker = false
            },
        )
    }
    if (showTimePicker) {
        TodoTimePickerSheet(
            initial = dueAt ?: todoDefaultDue(),
            onDismiss = { showTimePicker = false },
            onConfirm = { hour, minute ->
                val base = dueAt ?: todoDefaultDue()
                dueAt = Calendar.getInstance().apply {
                    timeInMillis = base
                    set(Calendar.HOUR_OF_DAY, hour)
                    set(Calendar.MINUTE, minute)
                    set(Calendar.SECOND, 0)
                    set(Calendar.MILLISECOND, 0)
                }.timeInMillis
                showTimePicker = false
            },
        )
    }
    if (showAssignee) {
        TodoAssigneeSheet(
            users = controller.users,
            selectedId = assigneeId,
            meId = controller.me?.id.orEmpty(),
            presence = controller.presence,
            onDismiss = { showAssignee = false },
            onSelect = {
                assigneeId = it
                showAssignee = false
            },
        )
    }
    if (showGroups) {
        AlertDialog(
            onDismissRequest = { showGroups = false },
            title = { Text("关联群聊") },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    TextButton(onClick = {
                        selectedGroupId = ""
                        groupTouched = true
                        showGroups = false
                    }) { Text("不关联") }
                    if (groups.isEmpty()) {
                        Text("暂无群聊", fontSize = 12.sp, color = palette.muted)
                    } else {
                        groups.take(20).forEach { conv ->
                            val checked = selectedGroupId == conv.id
                            TextButton(onClick = {
                                selectedGroupId = conv.id
                                groupTouched = true
                                showGroups = false
                            }) {
                                Text("${if (checked) "✓ " else ""}${conv.name}")
                            }
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showGroups = false }) { Text("关闭") } },
        )
    }
}

private fun todoDefaultDue(): Long = Calendar.getInstance().apply {
    set(Calendar.HOUR_OF_DAY, 18)
    set(Calendar.MINUTE, 0)
    set(Calendar.SECOND, 0)
    set(Calendar.MILLISECOND, 0)
}.timeInMillis

private fun sameCalendarDay(a: Long, b: Long): Boolean {
    val ca = Calendar.getInstance().apply { timeInMillis = a }
    val cb = Calendar.getInstance().apply { timeInMillis = b }
    return ca.get(Calendar.YEAR) == cb.get(Calendar.YEAR) &&
        ca.get(Calendar.MONTH) == cb.get(Calendar.MONTH) &&
        ca.get(Calendar.DAY_OF_MONTH) == cb.get(Calendar.DAY_OF_MONTH)
}

@Composable
private fun AppBottomSheet(
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val palette = LocalPalette.current
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .imePadding()
                .background(Color(0xFF0F172A).copy(alpha = 0.32f))
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                ) { onDismiss() },
            contentAlignment = Alignment.BottomCenter,
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .then(modifier)
                    .clip(RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp))
                    .background(palette.card)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                    ) {}
                    .navigationBarsPadding(),
                content = content,
            )
        }
    }
}

@Composable
private fun SheetHeader(title: String, subtitle: String? = null, onClose: () -> Unit) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Box(
            modifier = Modifier
                .padding(top = 10.dp)
                .align(Alignment.CenterHorizontally)
                .width(38.dp)
                .height(4.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(palette.line),
        )
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 18.dp, end = 14.dp, top = 14.dp, bottom = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(title, fontSize = 16.sp, fontWeight = FontWeight.Bold, color = palette.text)
                if (subtitle != null) {
                    Spacer(Modifier.height(2.dp))
                    Text(subtitle, fontSize = 11.sp, color = palette.muted)
                }
            }
            Box(
                modifier = Modifier
                    .size(32.dp)
                    .clip(CircleShape)
                    .background(palette.cardAlt)
                    .clickable { onClose() },
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = palette.sub, modifier = Modifier.size(18.dp))
            }
        }
    }
}

@Composable
private fun TodoDatePickerSheet(
    initial: Long,
    onDismiss: () -> Unit,
    onConfirm: (Long) -> Unit,
) {
    val palette = LocalPalette.current
    var selected by remember { mutableStateOf(initial) }
    val selectedCal = Calendar.getInstance().apply { timeInMillis = selected }
    var displayYear by remember { mutableStateOf(selectedCal.get(Calendar.YEAR)) }
    var displayMonth by remember { mutableStateOf(selectedCal.get(Calendar.MONTH)) }
    fun selectDay(year: Int, month: Int, day: Int) {
        selected = Calendar.getInstance().apply {
            timeInMillis = selected
            set(Calendar.YEAR, year)
            set(Calendar.MONTH, month)
            set(Calendar.DAY_OF_MONTH, day)
        }.timeInMillis
        displayYear = year
        displayMonth = month
    }
    val now = System.currentTimeMillis()
    val tomorrow = Calendar.getInstance().apply { timeInMillis = now; add(Calendar.DAY_OF_YEAR, 1) }.timeInMillis
    val nextMonday = Calendar.getInstance().apply {
        timeInMillis = now
        add(Calendar.DAY_OF_YEAR, 1)
        while (get(Calendar.DAY_OF_WEEK) != Calendar.MONDAY) add(Calendar.DAY_OF_YEAR, 1)
    }.timeInMillis

    AppBottomSheet(onDismiss = onDismiss) {
        SheetHeader("选择日期", "设置待办截止日期", onDismiss)
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier.size(36.dp).clip(CircleShape).clickable {
                    if (displayMonth == 0) {
                        displayMonth = 11
                        displayYear -= 1
                    } else {
                        displayMonth -= 1
                    }
                },
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.ChevronLeft, contentDescription = "上个月", tint = palette.sub, modifier = Modifier.size(22.dp))
            }
            Text(
                if (AppLocale.isEnglish()) "${displayYear}-${(displayMonth + 1).toString().padStart(2, '0')}" else "${displayYear}年${displayMonth + 1}月",
                modifier = Modifier.weight(1f),
                textAlign = TextAlign.Center,
                fontSize = 14.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.text,
            )
            Box(
                modifier = Modifier.size(36.dp).clip(CircleShape).clickable {
                    if (displayMonth == 11) {
                        displayMonth = 0
                        displayYear += 1
                    } else {
                        displayMonth += 1
                    }
                },
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.ChevronRight, contentDescription = "下个月", tint = palette.sub, modifier = Modifier.size(22.dp))
            }
        }
        Spacer(Modifier.height(6.dp))
        Row(modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp)) {
            listOf("日", "一", "二", "三", "四", "五", "六").forEach { label ->
                Text(label, modifier = Modifier.weight(1f), textAlign = TextAlign.Center, fontSize = 11.sp, color = palette.muted)
            }
        }
        Spacer(Modifier.height(4.dp))
        val firstDay = Calendar.getInstance().apply {
            set(displayYear, displayMonth, 1)
            set(Calendar.HOUR_OF_DAY, 0)
            set(Calendar.MINUTE, 0)
            set(Calendar.SECOND, 0)
            set(Calendar.MILLISECOND, 0)
        }
        val offset = firstDay.get(Calendar.DAY_OF_WEEK) - Calendar.SUNDAY
        val daysInMonth = firstDay.getActualMaximum(Calendar.DAY_OF_MONTH)
        val rows = (offset + daysInMonth + 6) / 7
        Column(modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp)) {
            for (row in 0 until rows) {
                Row(modifier = Modifier.fillMaxWidth()) {
                    for (col in 0 until 7) {
                        val day = row * 7 + col - offset + 1
                        Box(modifier = Modifier.weight(1f).height(42.dp), contentAlignment = Alignment.Center) {
                            if (day in 1..daysInMonth) {
                                val date = Calendar.getInstance().apply {
                                    set(displayYear, displayMonth, day)
                                    set(Calendar.HOUR_OF_DAY, 0)
                                    set(Calendar.MINUTE, 0)
                                    set(Calendar.SECOND, 0)
                                    set(Calendar.MILLISECOND, 0)
                                }.timeInMillis
                                val isSelected = sameCalendarDay(date, selected)
                                val isToday = sameCalendarDay(date, now)
                                Box(
                                    modifier = Modifier
                                        .size(34.dp)
                                        .clip(CircleShape)
                                        .background(if (isSelected) palette.primary else Color.Transparent)
                                        .then(
                                            if (!isSelected && isToday) {
                                                Modifier.border(1.dp, palette.primary.copy(alpha = 0.5f), CircleShape)
                                            } else {
                                                Modifier
                                            },
                                        )
                                        .clickable { selectDay(displayYear, displayMonth, day) },
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        day.toString(),
                                        fontSize = 12.5.sp,
                                        fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Normal,
                                        color = when {
                                            isSelected -> Color.White
                                            isToday -> palette.primary
                                            else -> palette.text
                                        },
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            SelectableChip("今天", sameCalendarDay(selected, now)) { selectDay(
                Calendar.getInstance().apply { timeInMillis = now }.get(Calendar.YEAR),
                Calendar.getInstance().apply { timeInMillis = now }.get(Calendar.MONTH),
                Calendar.getInstance().apply { timeInMillis = now }.get(Calendar.DAY_OF_MONTH),
            ) }
            SelectableChip("明天", sameCalendarDay(selected, tomorrow)) { selectDay(
                Calendar.getInstance().apply { timeInMillis = tomorrow }.get(Calendar.YEAR),
                Calendar.getInstance().apply { timeInMillis = tomorrow }.get(Calendar.MONTH),
                Calendar.getInstance().apply { timeInMillis = tomorrow }.get(Calendar.DAY_OF_MONTH),
            ) }
            SelectableChip("下周一", sameCalendarDay(selected, nextMonday)) { selectDay(
                Calendar.getInstance().apply { timeInMillis = nextMonday }.get(Calendar.YEAR),
                Calendar.getInstance().apply { timeInMillis = nextMonday }.get(Calendar.MONTH),
                Calendar.getInstance().apply { timeInMillis = nextMonday }.get(Calendar.DAY_OF_MONTH),
            ) }
        }
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, bottom = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            SecondaryButton("取消", onDismiss, Modifier.weight(1f))
            PrimaryButton("确定", { onConfirm(selected) }, Modifier.weight(1f))
        }
    }
}

@Composable
private fun TodoTimePickerSheet(
    initial: Long,
    onDismiss: () -> Unit,
    onConfirm: (Int, Int) -> Unit,
) {
    val palette = LocalPalette.current
    val initialCal = Calendar.getInstance().apply { timeInMillis = initial }
    var hour by remember { mutableStateOf(initialCal.get(Calendar.HOUR_OF_DAY)) }
    var minute by remember { mutableStateOf(initialCal.get(Calendar.MINUTE)) }
    val hourState = rememberLazyListState(initialFirstVisibleItemIndex = (hour - 2).coerceAtLeast(0))
    val minuteState = rememberLazyListState(initialFirstVisibleItemIndex = (minute - 2).coerceAtLeast(0))

    AppBottomSheet(onDismiss = onDismiss) {
        SheetHeader("选择时间", "设置待办截止时间", onDismiss)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 18.dp)
                .clip(RoundedCornerShape(18.dp))
                .background(palette.primarySoft)
                .padding(vertical = 14.dp),
            contentAlignment = Alignment.Center,
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Text(
                    String.format(Locale.CHINA, "%02d:%02d", hour, minute),
                    fontSize = 34.sp,
                    fontWeight = FontWeight.Bold,
                    color = palette.primary,
                )
                Spacer(Modifier.height(2.dp))
                Text("24 小时制", fontSize = 10.5.sp, color = palette.muted)
            }
        }
        Spacer(Modifier.height(10.dp))
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 18.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text("时", modifier = Modifier.fillMaxWidth(), textAlign = TextAlign.Center, fontSize = 11.sp, color = palette.muted)
                Spacer(Modifier.height(4.dp))
                LazyColumn(
                    state = hourState,
                    modifier = Modifier.fillMaxWidth().height(208.dp),
                ) {
                    items((0..23).toList()) { h ->
                        val active = h == hour
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(40.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(if (active) palette.primarySoft else Color.Transparent)
                                .clickable { hour = h },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                String.format(Locale.CHINA, "%02d", h),
                                fontSize = 14.sp,
                                fontWeight = if (active) FontWeight.Bold else FontWeight.Normal,
                                color = if (active) palette.primary else palette.sub,
                            )
                        }
                    }
                }
            }
            Column(modifier = Modifier.weight(1f)) {
                Text("分", modifier = Modifier.fillMaxWidth(), textAlign = TextAlign.Center, fontSize = 11.sp, color = palette.muted)
                Spacer(Modifier.height(4.dp))
                LazyColumn(
                    state = minuteState,
                    modifier = Modifier.fillMaxWidth().height(208.dp),
                ) {
                    items((0..59).toList()) { m ->
                        val active = m == minute
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(40.dp)
                                .clip(RoundedCornerShape(10.dp))
                                .background(if (active) palette.primarySoft else Color.Transparent)
                                .clickable { minute = m },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                String.format(Locale.CHINA, "%02d", m),
                                fontSize = 14.sp,
                                fontWeight = if (active) FontWeight.Bold else FontWeight.Normal,
                                color = if (active) palette.primary else palette.sub,
                            )
                        }
                    }
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 18.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            listOf(9 to 0, 12 to 0, 18 to 0, 21 to 0).forEach { (h, m) ->
                SelectableChip(
                    String.format(Locale.CHINA, "%02d:%02d", h, m),
                    hour == h && minute == m,
                ) {
                    hour = h
                    minute = m
                }
            }
        }
        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, bottom = 14.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            SecondaryButton("取消", onDismiss, Modifier.weight(1f))
            PrimaryButton("确定", { onConfirm(hour, minute) }, Modifier.weight(1f))
        }
    }
}

@Composable
private fun TodoAssigneeSheet(
    users: List<UserSummary>,
    selectedId: String,
    meId: String,
    presence: Map<String, String>,
    onDismiss: () -> Unit,
    onSelect: (String) -> Unit,
) {
    val palette = LocalPalette.current
    var query by remember { mutableStateOf("") }
    val filtered = remember(users, query) {
        val q = query.trim().lowercase()
        if (q.isEmpty()) {
            users
        } else {
            users.filter { user ->
                user.name.lowercase().contains(q) ||
                    user.department.lowercase().contains(q) ||
                    user.title.lowercase().contains(q)
            }
        }
    }
    AppBottomSheet(onDismiss = onDismiss, modifier = Modifier.fillMaxHeight(0.8f)) {
        SheetHeader("选择负责人", "选择负责此待办的同事", onDismiss)
        AppTextField(
            value = query,
            onValueChange = { query = it },
            placeholder = "搜索姓名、部门或职务",
            leadingIcon = Icons.Rounded.Search,
            modifier = Modifier.padding(horizontal = 18.dp),
        )
        Spacer(Modifier.height(8.dp))
        LazyColumn(modifier = Modifier.fillMaxWidth().weight(1f)) {
            item(key = "none") {
                val selected = selectedId.isBlank()
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(if (selected) palette.primarySoft.copy(alpha = 0.55f) else Color.Transparent)
                        .clickable { onSelect("") }
                        .padding(horizontal = 18.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier.size(38.dp).clip(RoundedCornerShape(12.dp)).background(palette.cardAlt),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.Person, contentDescription = null, tint = palette.muted, modifier = Modifier.size(19.dp))
                    }
                    Spacer(Modifier.width(10.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text("不指定", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                        Spacer(Modifier.height(2.dp))
                        Text("暂不指定负责人", fontSize = 11.sp, color = palette.muted)
                    }
                    if (selected) {
                        Icon(Icons.Rounded.Check, contentDescription = "已选择", tint = palette.primary, modifier = Modifier.size(18.dp))
                    }
                }
            }
            items(filtered, key = { it.id }) { user ->
                val selected = selectedId == user.id
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(if (selected) palette.primarySoft.copy(alpha = 0.55f) else Color.Transparent)
                        .clickable { onSelect(user.id) }
                        .padding(horizontal = 18.dp, vertical = 9.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Avatar(
                        name = user.name,
                        color = user.avatarColor,
                        size = 38.dp,
                        presence = presence[user.id] ?: user.status,
                        avatar = user.avatar,
                    )
                    Spacer(Modifier.width(10.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            user.name + if (user.id == meId) "（我）" else "",
                            fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold,
                            color = palette.text,
                            maxLines = 1,
                        )
                        Spacer(Modifier.height(2.dp))
                        Text(
                            listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "未设置部门" },
                            fontSize = 11.sp,
                            color = palette.muted,
                            maxLines = 1,
                        )
                    }
                    if (selected) {
                        Icon(Icons.Rounded.Check, contentDescription = "已选择", tint = palette.primary, modifier = Modifier.size(18.dp))
                    }
                }
            }
            if (filtered.isEmpty()) {
                item(key = "empty") {
                    Box(modifier = Modifier.fillMaxWidth().padding(vertical = 36.dp), contentAlignment = Alignment.Center) {
                        Text("未找到匹配的同事", fontSize = 12.sp, color = palette.muted)
                    }
                }
            }
        }
        Spacer(Modifier.height(8.dp))
    }
}

// ==================== 会议列表 ====================

private fun formatElapsedSince(startAt: Long): String {
    val diff = (System.currentTimeMillis() - startAt).coerceAtLeast(0L)
    val h = diff / 3600_000L
    val m = (diff % 3600_000L) / 60_000L
    val s = (diff % 60_000L) / 1000L
    return if (h > 0) String.format(Locale.CHINA, "%02d:%02d:%02d", h, m, s) else String.format(Locale.CHINA, "%02d:%02d", m, s)
}

private fun amPmLabel(ts: Long): String {
    val hour = Calendar.getInstance().apply { timeInMillis = ts }.get(Calendar.HOUR_OF_DAY)
    if (AppLocale.isEnglish()) return if (hour < 12) "AM" else "PM"
    return when {
        hour < 12 -> "上午"
        hour < 18 -> "下午"
        else -> "晚上"
    }
}

@Composable
fun MeetingListScreen(controller: AppController) {
    val palette = LocalPalette.current
    var segment by remember { mutableStateOf(0) }
    LaunchedEffect(Unit) { controller.loadMeetings() }
    val todayMeetings = controller.meetings.filter { isToday(it.startAt) && it.status != "cancelled" }.sortedBy { it.startAt }
    val ongoing = controller.meetings.filter { it.phase == "ongoing" }.sortedBy { it.startAt }
    val upcoming = controller.meetings.filter { it.phase == "upcoming" }.sortedBy { it.startAt }
    val ended = controller.meetings.filter { it.phase == "ended" || it.status == "cancelled" }.sortedByDescending { it.endAt }
    val visible = when (segment) {
        0 -> ongoing
        1 -> todayMeetings
        2 -> upcoming
        else -> ended
    }
    ScreenShell(
        title = "会议",
        subtitle = "${todayMeetings.size} 场今日会议",
        onBack = { controller.back() },
        actions = {
            RefreshAction { controller.loadMeetings() }
            TopActionButton(Icons.Rounded.Add, "预约会议") { controller.navigate("meeting-schedule") }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            Spacer(Modifier.height(4.dp))
            SegmentedControl(listOf("进行中", "今日", "即将开始", "已结束"), segment) { segment = it }
            Spacer(Modifier.height(12.dp))
            when {
                controller.meetingsLoading && controller.meetings.isEmpty() -> LoadingView()
                visible.isEmpty() -> {
                    EmptyState(
                        when (segment) {
                            0 -> "当前没有进行中的会议"
                            1 -> "今日暂无会议，点击右上角预约"
                            2 -> "暂无即将开始的会议"
                            else -> "暂无历史会议"
                        },
                    )
                }
                else -> {
                    when (segment) {
                        0 -> {
                            SectionTitle("进行中会议", "${ongoing.size} 场")
                            ongoing.forEach { meeting ->
                                OngoingMeetingCard(controller, meeting)
                                Spacer(Modifier.height(10.dp))
                            }
                        }
                        1 -> {
                            SectionTitle("今日会议", "${todayMeetings.size} 场")
                            todayMeetings.forEach { meeting ->
                                if (meeting.phase == "ongoing") {
                                    OngoingMeetingCard(controller, meeting)
                                } else {
                                    ScheduledMeetingCard(controller, meeting)
                                }
                                Spacer(Modifier.height(10.dp))
                            }
                        }
                        2 -> {
                            SectionTitle("即将开始", "${upcoming.size} 场")
                            upcoming.forEach { meeting ->
                                ScheduledMeetingCard(controller, meeting)
                                Spacer(Modifier.height(10.dp))
                            }
                        }
                        else -> {
                            SectionTitle("历史会议", "${ended.size} 场")
                            SectionCard(padding = 0.dp) {
                                ended.forEachIndexed { index, meeting ->
                                    HistoryMeetingRow(meeting) { controller.navigate("meeting-record", meeting.id) }
                                    if (index != ended.lastIndex) {
                                        Box(Modifier.fillMaxWidth().padding(start = 56.dp, end = 12.dp).height(1.dp).background(palette.line))
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun OngoingMeetingCard(controller: AppController, meeting: Meeting) {
    val people = meeting.participants.ifEmpty { listOf(meeting.organizer) }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(Brush.linearGradient(listOf(Color(0xFF1E293B), Color(0xFF0F172A))))
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Pill("进行中", Color(0x2E34D399), Color(0xFF34D399))
            Spacer(Modifier.weight(1f))
            Text("已进行 ${formatElapsedSince(meeting.startAt)}", fontSize = 10.sp, color = Color.White.copy(alpha = 0.65f))
        }
        Spacer(Modifier.height(10.dp))
        Text(meeting.title, fontSize = 17.sp, fontWeight = FontWeight.Bold, color = Color.White)
        Spacer(Modifier.height(4.dp))
        Text(
            "会议号 ${meeting.meetingNo.ifBlank { "-" }} · ${people.size} 人参会",
            fontSize = 11.sp,
            color = Color.White.copy(alpha = 0.68f),
        )
        Spacer(Modifier.height(12.dp))
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            people.take(5).forEach { person ->
                Avatar(person.name.ifBlank { "成员" }, person.color, 28.dp)
            }
            if (people.size > 5) {
                Text("+${people.size - 5}", fontSize = 10.sp, color = Color.White.copy(alpha = 0.65f))
            }
            Spacer(Modifier.weight(1f))
            Text(formatClock(meeting.startAt), fontSize = 11.sp, color = Color.White.copy(alpha = 0.65f))
        }
        Spacer(Modifier.height(12.dp))
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(44.dp)
                .clip(RoundedCornerShape(14.dp))
                .background(Color.White)
                .clickable { controller.joinMeeting(meeting) },
            contentAlignment = Alignment.Center,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.Videocam, contentDescription = null, tint = Color(0xFF0F172A), modifier = Modifier.size(17.dp))
                Spacer(Modifier.width(6.dp))
                Text("立即入会", fontSize = 13.5.sp, fontWeight = FontWeight.Bold, color = Color(0xFF0F172A))
            }
        }
        Spacer(Modifier.height(8.dp))
        Text(
            "取消会议",
            fontSize = 11.sp,
            color = Color.White.copy(alpha = 0.65f),
            modifier = Modifier
                .align(Alignment.CenterHorizontally)
                .clip(RoundedCornerShape(8.dp))
                .clickable { controller.cancelMeeting(meeting.id) }
                .padding(horizontal = 10.dp, vertical = 4.dp),
        )
    }
}

@Composable
private fun ScheduledMeetingCard(controller: AppController, meeting: Meeting) {
    val palette = LocalPalette.current
    val ongoing = meeting.phase == "ongoing"
    val phaseLabel = when (meeting.phase) {
        "ongoing" -> "进行中"
        "upcoming" -> "待开始"
        "cancelled" -> "已取消"
        else -> "已结束"
    }
    val phaseBg = when (meeting.phase) {
        "ongoing" -> palette.greenSoft
        "upcoming" -> palette.primarySoft
        "cancelled" -> palette.redSoft
        else -> palette.cardAlt
    }
    val phaseFg = when (meeting.phase) {
        "ongoing" -> palette.green
        "upcoming" -> palette.primary
        "cancelled" -> palette.red
        else -> palette.sub
    }
    val locationText = if (meeting.locationType == "online") {
        "线上会议" + if (meeting.meetingNo.isNotBlank()) " · ${meeting.meetingNo}" else ""
    } else {
        meeting.location.ifBlank { "线下会议" }
    }
    SectionCard {
        Row(
            modifier = Modifier.fillMaxWidth().clickable {
                when {
                    meeting.phase == "ended" || meeting.phase == "cancelled" -> controller.navigate("meeting-record", meeting.id)
                    meeting.locationType == "online" -> controller.joinMeeting(meeting)
                    else -> controller.showNotice("线下会议：${meeting.location.ifBlank { "会议室" }}")
                }
            },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (ongoing) palette.greenSoft else palette.primarySoft),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text(
                        formatClock(meeting.startAt),
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Bold,
                        color = if (ongoing) palette.green else palette.primary,
                    )
                    Text(
                        amPmLabel(meeting.startAt),
                        fontSize = 8.sp,
                        color = if (ongoing) palette.green else palette.primary,
                    )
                }
            }
            Spacer(Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(meeting.title, fontSize = 13.sp, fontWeight = FontWeight.Bold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Spacer(Modifier.height(2.dp))
                Text(
                    "${formatMeetingRange(meeting.startAt, meeting.endAt)} · $locationText",
                    fontSize = 11.sp,
                    color = palette.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(5.dp), verticalAlignment = Alignment.CenterVertically) {
                    Pill(phaseLabel, phaseBg, phaseFg)
                    Pill("${meeting.participants.size} 人", palette.cardAlt, palette.sub)
                }
            }
            Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
        }
        if (meeting.phase == "ongoing" || meeting.phase == "upcoming") {
            Spacer(Modifier.height(10.dp))
            if (meeting.phase == "upcoming") {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    SecondaryButton("接受", { controller.rsvpMeeting(meeting.id, "accepted") }, Modifier.weight(1f))
                    SecondaryButton("拒绝", { controller.rsvpMeeting(meeting.id, "declined") }, Modifier.weight(1f))
                    SecondaryButton("取消", { controller.cancelMeeting(meeting.id) }, Modifier.weight(1f))
                }
                if (meeting.locationType == "online") {
                    Spacer(Modifier.height(8.dp))
                    PrimaryButton(text = "入会", onClick = { controller.joinMeeting(meeting) })
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (meeting.locationType == "online") {
                        PrimaryButton(text = "入会", onClick = { controller.joinMeeting(meeting) }, modifier = Modifier.weight(1f))
                    }
                    SecondaryButton("取消会议", { controller.cancelMeeting(meeting.id) }, Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun HistoryMeetingRow(meeting: Meeting, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier.fillMaxWidth().clickable { onClick() }.padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconBox(Icons.Rounded.VideoFile, palette.sub, palette.cardAlt, 34.dp, 18.dp, 11.dp)
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(meeting.title, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(
                "${formatSmartTime(meeting.startAt)} · ${formatDurationMinutes(meetingDurationMinutes(meeting))} · ${meeting.participants.size} 人参会",
                fontSize = 11.sp,
                color = palette.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Pill(if (meeting.status == "cancelled") "已取消" else "已结束", palette.cardAlt, palette.sub)
        Spacer(Modifier.width(4.dp))
        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
    }
}

// ==================== 预约会议 ====================

@Composable
private fun PickerBox(icon: ImageVector, text: String, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = modifier
            .height(44.dp)
            .clip(RoundedCornerShape(13.dp))
            .background(palette.card)
            .border(1.dp, palette.line, RoundedCornerShape(13.dp))
            .clickable { onClick() }
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
        Spacer(Modifier.width(8.dp))
        Text(text, fontSize = 13.sp, color = palette.text, maxLines = 1)
    }
}

@Composable
fun MeetingScheduleScreen(controller: AppController) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    var title by remember { mutableStateOf("") }
    var agenda by remember { mutableStateOf("") }
    var locationType by remember { mutableStateOf("online") }
    var location by remember { mutableStateOf("") }
    var startAt by remember { mutableStateOf(System.currentTimeMillis() + 10 * 60_000L) }
    var durationMinutes by remember { mutableStateOf(60) }
    var selectedParticipants by remember { mutableStateOf(setOf<String>()) }
    var showParticipants by remember { mutableStateOf(false) }
    var defaultMute by remember { mutableStateOf(true) }
    var cameraOn by remember { mutableStateOf(false) }
    var allowRecord by remember { mutableStateOf(true) }
    var meetingReminder by remember { mutableStateOf(true) }

    LaunchedEffect(Unit) { if (controller.users.isEmpty()) controller.loadContacts() }

    fun pickDate() {
        val cal = Calendar.getInstance().apply { timeInMillis = startAt }
        DatePickerDialog(
            context,
            { _, year, month, day ->
                val updated = Calendar.getInstance().apply {
                    timeInMillis = startAt
                    set(Calendar.YEAR, year)
                    set(Calendar.MONTH, month)
                    set(Calendar.DAY_OF_MONTH, day)
                }
                startAt = updated.timeInMillis
            },
            cal.get(Calendar.YEAR),
            cal.get(Calendar.MONTH),
            cal.get(Calendar.DAY_OF_MONTH),
        ).show()
    }
    fun pickTime() {
        val cal = Calendar.getInstance().apply { timeInMillis = startAt }
        TimePickerDialog(
            context,
            { _, hour, minute ->
                val updated = Calendar.getInstance().apply {
                    timeInMillis = startAt
                    set(Calendar.HOUR_OF_DAY, hour)
                    set(Calendar.MINUTE, minute)
                    set(Calendar.SECOND, 0)
                    set(Calendar.MILLISECOND, 0)
                }
                startAt = updated.timeInMillis
            },
            cal.get(Calendar.HOUR_OF_DAY),
            cal.get(Calendar.MINUTE),
            true,
        ).show()
    }
    fun submit() {
        if (title.isBlank()) return
        val endAt = startAt + durationMinutes * 60_000L
        controller.scheduleMeeting(
            title.trim(),
            agenda.trim(),
            startAt,
            endAt,
            locationType,
            location.trim().ifBlank { if (locationType == "online") "在线会议" else "会议室" },
            selectedParticipants.toList(),
        ) { controller.back() }
    }
    ScreenShell(
        title = "预约会议",
        onBack = { controller.back() },
        actions = {
            Box(
                modifier = Modifier
                    .padding(end = 6.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(if (title.isNotBlank()) palette.primary else palette.muted)
                    .clickable(enabled = title.isNotBlank()) { submit() }
                    .padding(horizontal = 12.dp, vertical = 7.dp),
            ) {
                Text("预约", color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.Bold)
            }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)) {
            Text("会议主题", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            AppTextField(value = title, onValueChange = { title = it }, placeholder = "输入会议主题")
            Spacer(Modifier.height(10.dp))
            Text("会议议程", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            AppTextField(value = agenda, onValueChange = { agenda = it }, placeholder = "会议议程（可选）", singleLine = false, minLines = 3)
            Spacer(Modifier.height(10.dp))
            Text("会议时间", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PickerBox(Icons.Rounded.CalendarMonth, formatDay(startAt), Modifier.weight(1f)) { pickDate() }
                PickerBox(Icons.Rounded.Schedule, formatClock(startAt), Modifier.weight(1f)) { pickTime() }
            }
            Spacer(Modifier.height(10.dp))
            Text("预计时长", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            Row(modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                listOf(30 to "30 分钟", 45 to "45 分钟", 60 to "1 小时", 120 to "2 小时").forEach { (minutes, label) ->
                    SelectableChip(label, durationMinutes == minutes) { durationMinutes = minutes }
                }
            }
            Spacer(Modifier.height(10.dp))
            Text("会议类型", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                listOf("online" to "线上会议", "offline" to "线下会议").forEach { (id, label) ->
                    SelectableChip(label, locationType == id) { locationType = id }
                }
            }
            Spacer(Modifier.height(8.dp))
            AppTextField(
                value = location,
                onValueChange = { location = it },
                placeholder = if (locationType == "online") "会议号（留空自动生成）" else "会议室",
            )
            Spacer(Modifier.height(10.dp))
            Text("参会人", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            SectionCard(padding = 12.dp) {
                Row(
                    modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(7.dp),
                ) {
                    val selectedUsers = controller.users.filter { selectedParticipants.contains(it.id) }
                    if (selectedUsers.isEmpty()) {
                        Text("未选择参会人", fontSize = 12.sp, color = palette.muted)
                    } else {
                        selectedUsers.forEach { user ->
                            Row(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(999.dp))
                                    .background(palette.primarySoft)
                                    .padding(horizontal = 7.dp, vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Avatar(user.name, user.avatarColor, 22.dp, avatar = user.avatar)
                                Spacer(Modifier.width(5.dp))
                                Text(user.name, fontSize = 11.sp, color = palette.primary)
                            }
                        }
                    }
                    Box(
                        modifier = Modifier
                            .clip(RoundedCornerShape(999.dp))
                            .border(1.dp, palette.line, RoundedCornerShape(999.dp))
                            .clickable { showParticipants = true }
                            .padding(horizontal = 10.dp, vertical = 5.dp),
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Rounded.Add, contentDescription = null, tint = palette.primary, modifier = Modifier.size(14.dp))
                            Spacer(Modifier.width(3.dp))
                            Text("添加", fontSize = 11.sp, color = palette.primary)
                        }
                    }
                }
            }
            Spacer(Modifier.height(10.dp))
            Text("会议设置", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.sub, modifier = Modifier.padding(start = 2.dp, bottom = 6.dp))
            SectionCard(padding = 0.dp) {
                Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 2.dp)) {
                    SettingSwitchRow(Icons.Rounded.MicOff, "入会默认静音", "参会人入会后保持静音", defaultMute) { defaultMute = it }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    SettingSwitchRow(Icons.Rounded.Videocam, "开启摄像头", "入会时默认打开视频", cameraOn) { cameraOn = it }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    SettingSwitchRow(Icons.Rounded.VideoFile, "允许录制", "主持人可录制会议", allowRecord) { allowRecord = it }
                    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                    SettingSwitchRow(Icons.Rounded.NotificationsActive, "会议提醒", "开始前 15 分钟提醒", meetingReminder) { meetingReminder = it }
                }
            }
            Spacer(Modifier.height(6.dp))
            Text(
                "提示：入会选项为客户端本地设置，当前服务端未提供对应提交字段。",
                fontSize = 10.5.sp,
                color = palette.muted,
                modifier = Modifier.padding(horizontal = 2.dp),
            )
            Spacer(Modifier.height(14.dp))
            PrimaryButton(
                text = "预约并通知参会人",
                enabled = title.isNotBlank(),
                onClick = { submit() },
            )
            Spacer(Modifier.height(18.dp))
        }
    }
    if (showParticipants) {
        AlertDialog(
            onDismissRequest = { showParticipants = false },
            title = { Text("选择参会人") },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    if (controller.users.isEmpty()) {
                        Text("暂无可选联系人", fontSize = 12.sp, color = palette.muted)
                    } else {
                        controller.users.take(20).forEach { user ->
                            val checked = selectedParticipants.contains(user.id)
                            TextButton(onClick = {
                                selectedParticipants = if (checked) selectedParticipants - user.id else selectedParticipants + user.id
                            }) {
                                Text("${if (checked) "✓ " else ""}${user.name} · ${user.department}")
                            }
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showParticipants = false }) { Text("完成") } },
        )
    }
}

// ==================== 会中界面 ====================

@Composable
fun MeetingRoomScreen(controller: AppController, meetingId: String?) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    val meeting = controller.currentMeeting ?: controller.meetings.firstOrNull { it.id == meetingId }
    val ticket = controller.joinTicket
    var micOn by remember { mutableStateOf(true) }
    var camOn by remember { mutableStateOf(true) }
    var sharing by remember { mutableStateOf(false) }
    var showMembers by remember { mutableStateOf(false) }
    var showMore by remember { mutableStateOf(false) }
    val meId = controller.me?.id
    val basePeople = buildList {
        val m = meeting
        if (m != null) {
            add(m.organizer)
            addAll(m.participants)
        }
    }.filter { it.userId.isNotBlank() || it.name.isNotBlank() }
        .distinctBy { if (it.userId.isNotBlank()) it.userId else it.name }
    val people = if (basePeople.none { !meId.isNullOrBlank() && it.userId == meId }) {
        listOf(MeetingPerson(meId ?: "me", controller.me?.name ?: "我", controller.me?.avatarColor ?: "")) + basePeople
    } else {
        basePeople
    }
    val statusLabel = when {
        ticket != null -> "已连接"
        meeting?.locationType == "offline" -> "线下会议"
        else -> "连接中"
    }
    val statusBg = when {
        ticket != null -> Color(0x2E34D399)
        meeting?.locationType == "offline" -> Color(0x33FBBF24)
        else -> Color(0x33FBBF24)
    }
    val statusFg = when {
        ticket != null -> Color(0xFF34D399)
        else -> Color(0xFFFBBF24)
    }
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF0B1220))
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 8.dp, top = 8.dp, bottom = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        meeting?.title ?: "会议",
                        color = Color.White,
                        fontSize = 13.5.sp,
                        fontWeight = FontWeight.Bold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Spacer(Modifier.height(2.dp))
                    Text(
                        if (meeting != null) {
                            "会议中 ${formatElapsedSince(meeting.startAt)} · ${people.size} 人参会"
                        } else {
                            "正在获取会议信息…"
                        },
                        color = Color.White.copy(alpha = 0.65f),
                        fontSize = 10.sp,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Pill(statusLabel, statusBg, statusFg)
                IconButton(onClick = { showMore = true }) {
                    Icon(Icons.Rounded.MoreVert, contentDescription = "更多", tint = Color.White, modifier = Modifier.size(22.dp))
                }
            }
            LazyColumn(
                modifier = Modifier.weight(1f).padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(people.chunked(2)) { rowPeople ->
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        rowPeople.forEach { person ->
                            VideoTile(
                                person = person,
                                isMe = !meId.isNullOrBlank() && person.userId == meId,
                                micOn = micOn,
                                modifier = Modifier.weight(1f),
                            )
                        }
                        if (rowPeople.size == 1) Spacer(Modifier.weight(1f))
                    }
                }
                item {
                    Spacer(Modifier.height(2.dp))
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(18.dp))
                            .background(Color.White.copy(alpha = 0.08f))
                            .border(1.dp, Color.White.copy(alpha = 0.12f), RoundedCornerShape(18.dp))
                            .padding(14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            modifier = Modifier.size(30.dp).clip(RoundedCornerShape(10.dp)).background(Color(0x2E34D399)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(Icons.Rounded.ScreenShare, contentDescription = null, tint = Color(0xFF34D399), modifier = Modifier.size(16.dp))
                        }
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                if (sharing) "本地共享状态已开启" else "暂无共享屏幕",
                                color = Color.White,
                                fontSize = 11.5.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                meeting?.agenda?.takeIf { it.isNotBlank() }?.let { "会议议程：$it" }
                                    ?: "当前服务端未提供实时共享屏幕状态",
                                color = Color.White.copy(alpha = 0.6f),
                                fontSize = 10.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
                item { Spacer(Modifier.height(4.dp)) }
            }
            if (ticket != null) {
                Text(
                    "已连接房间 ${ticket.roomName} · 身份 ${ticket.name}",
                    color = Color.White.copy(alpha = 0.55f),
                    fontSize = 10.sp,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp),
                )
            } else if (meeting?.locationType == "offline") {
                Text(
                    "线下会议无需连接 LiveKit，当前为会议信息展示",
                    color = Color.White.copy(alpha = 0.55f),
                    fontSize = 10.sp,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp),
                )
            } else {
                Text(
                    "正在向 meet-service 申请 LiveKit 入会凭证…",
                    color = Color.White.copy(alpha = 0.55f),
                    fontSize = 10.sp,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp),
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(Color(0xFF0F172A))
                    .padding(horizontal = 10.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.SpaceEvenly,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RoomControl(
                    icon = if (micOn) Icons.Rounded.Mic else Icons.Rounded.MicOff,
                    label = "麦克风",
                    background = if (micOn) Color.White.copy(alpha = 0.10f) else Color(0xFF3A1A1D),
                    tint = if (micOn) Color.White else Color(0xFFF87171),
                ) { micOn = !micOn }
                RoomControl(
                    icon = if (camOn) Icons.Rounded.Videocam else Icons.Rounded.VideocamOff,
                    label = "摄像头",
                    background = if (camOn) Color.White.copy(alpha = 0.10f) else Color(0xFF3A1A1D),
                    tint = if (camOn) Color.White else Color(0xFFF87171),
                ) { camOn = !camOn }
                RoomControl(
                    icon = Icons.Rounded.ScreenShare,
                    label = "共享",
                    background = if (sharing) Color(0xFF2F6BFF).copy(alpha = 0.28f) else Color.White.copy(alpha = 0.10f),
                    tint = if (sharing) Color(0xFF7AA2FF) else Color.White,
                ) {
                    sharing = !sharing
                    controller.showNotice(if (sharing) "当前客户端未集成屏幕共享能力，仅本地切换状态" else "已关闭共享状态")
                }
                RoomControl(
                    icon = Icons.Rounded.People,
                    label = "成员 ${people.size}",
                    background = Color.White.copy(alpha = 0.10f),
                    tint = Color.White,
                ) { showMembers = true }
                RoomControl(
                    icon = Icons.Rounded.CallEnd,
                    label = "离开",
                    background = Color(0xFFEF4444),
                    tint = Color.White,
                ) { controller.leaveMeeting() }
            }
        }
    }
    if (showMembers) {
        AlertDialog(
            onDismissRequest = { showMembers = false },
            title = { Text("参会成员（${people.size}）") },
            text = {
                Column(modifier = Modifier.verticalScroll(rememberScrollState())) {
                    people.forEach { person ->
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(vertical = 5.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Avatar(person.name.ifBlank { "成员" }, person.color, 32.dp)
                            Spacer(Modifier.width(8.dp))
                            Text(
                                if (!meId.isNullOrBlank() && person.userId == meId) "${person.name}（我）" else person.name,
                                fontSize = 13.sp,
                                color = palette.text,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { showMembers = false }) { Text("关闭") } },
        )
    }
    if (showMore && meeting != null) {
        AlertDialog(
            onDismissRequest = { showMore = false },
            title = { Text("会议信息") },
            text = {
                Column {
                    KVRow("会议主题", meeting.title)
                    KVRow("会议号", meeting.meetingNo.ifBlank { "-" })
                    KVRow("会议时间", formatMeetingRange(meeting.startAt, meeting.endAt))
                    KVRow("组织者", meeting.organizer.name.ifBlank { "-" })
                    KVRow(
                        "会议地点",
                        if (meeting.locationType == "online") "线上会议" else meeting.location.ifBlank { "会议室" },
                        showDivider = false,
                    )
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    showMore = false
                    copyToClipboard(context, "会议号", meeting.meetingNo)
                    controller.showNotice("会议号已复制")
                }) { Text("复制会议号") }
            },
        )
    }
}

@Composable
private fun VideoTile(
    person: MeetingPerson,
    isMe: Boolean,
    micOn: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = listOf(
        listOf(Color(0xFF3B78FF), Color(0xFF1D4ED8)),
        listOf(Color(0xFFFB7185), Color(0xFFBE123C)),
        listOf(Color(0xFFFBBF24), Color(0xFFB45309)),
        listOf(Color(0xFFA78BFA), Color(0xFF5B21B6)),
    )
    val idx = (person.name.ifBlank { "成员" }.hashCode().let { if (it < 0) -it else it }) % colors.size
    Box(
        modifier = modifier
            .height(150.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(Brush.linearGradient(colors[idx]))
            .then(if (isMe) Modifier.border(2.dp, Color(0xFF34D399), RoundedCornerShape(16.dp)) else Modifier),
        contentAlignment = Alignment.Center,
    ) {
        Avatar(person.name.ifBlank { "成员" }, person.color, 54.dp)
        Row(
            modifier = Modifier
                .align(Alignment.BottomStart)
                .padding(9.dp)
                .clip(RoundedCornerShape(6.dp))
                .background(Color.Black.copy(alpha = 0.35f))
                .padding(horizontal = 7.dp, vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (isMe && !micOn) {
                Icon(Icons.Rounded.MicOff, contentDescription = null, tint = Color.White, modifier = Modifier.size(12.dp))
                Spacer(Modifier.width(3.dp))
            }
            Text(
                if (isMe) "${person.name.ifBlank { "我" }}（我）" else person.name.ifBlank { "成员" },
                color = Color.White,
                fontSize = 10.5.sp,
                fontWeight = FontWeight.SemiBold,
            )
        }
    }
}

@Composable
private fun RoomControl(
    icon: ImageVector,
    label: String,
    background: Color,
    tint: Color,
    onClick: () -> Unit,
) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Box(
            modifier = Modifier
                .size(46.dp)
                .clip(CircleShape)
                .background(background)
                .clickable { onClick() },
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = label, tint = tint, modifier = Modifier.size(22.dp))
        }
        Spacer(Modifier.height(5.dp))
        Text(label, color = Color.White.copy(alpha = 0.7f), fontSize = 9.sp, maxLines = 1)
    }
}

// ==================== 会议记录 ====================

@Composable
fun MeetingRecordScreen(controller: AppController) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    LaunchedEffect(Unit) { if (controller.meetings.isEmpty()) controller.loadMeetings() }
    val routeArg = controller.route.arg
    val ended = controller.meetings.filter { it.phase == "ended" }.sortedByDescending { it.endAt }
    val meeting = controller.meetings.firstOrNull { it.id == routeArg } ?: ended.firstOrNull()
    ScreenShell(
        title = "会议记录",
        onBack = { controller.back() },
        actions = {
            TopActionButton(Icons.Rounded.Share, "分享") {
                if (meeting == null) {
                    controller.showNotice("暂无可分享的会议")
                } else {
                    val text = buildString {
                        append("会议：${meeting.title}\n")
                        append("时间：${formatMeetingRange(meeting.startAt, meeting.endAt)}\n")
                        if (meeting.meetingNo.isNotBlank()) append("会议号：${meeting.meetingNo}\n")
                        append("参会人数：${meeting.participants.size} 人")
                    }
                    val share = Intent(Intent.ACTION_SEND).apply {
                        type = "text/plain"
                        putExtra(Intent.EXTRA_TEXT, text)
                    }
                    runCatching { context.startActivity(Intent.createChooser(share, "分享会议信息")) }
                        .onFailure { controller.showNotice("无法调起系统分享") }
                }
            }
        },
    ) {
        if (controller.meetingsLoading && controller.meetings.isEmpty()) {
            LoadingView()
        } else if (meeting == null) {
            EmptyState("暂无会议记录")
        } else {
            Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                GradientCard(
                    colors = listOf(
                        palette.purple.copy(alpha = 0.12f),
                        palette.primary.copy(alpha = 0.06f),
                    ),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        IconBox(Icons.Rounded.Videocam, palette.purple, palette.card, 40.dp, 20.dp, 13.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(meeting.title, fontSize = 13.sp, fontWeight = FontWeight.Bold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(
                                "${formatSmartTime(meeting.startAt)} · ${formatDurationMinutes(meetingDurationMinutes(meeting))} · ${meeting.participants.size} 人参会",
                                fontSize = 11.sp,
                                color = palette.muted,
                            )
                        }
                        Pill(if (meeting.status == "cancelled") "已取消" else "已结束", palette.greenSoft, palette.green)
                    }
                    if (meeting.organizer.name.isNotBlank()) {
                        Spacer(Modifier.height(8.dp))
                        Text("组织者：${meeting.organizer.name}", fontSize = 11.sp, color = palette.muted)
                    }
                    if (meeting.agenda.isNotBlank()) {
                        Spacer(Modifier.height(4.dp))
                        Text("会议议程：${meeting.agenda}", fontSize = 11.sp, color = palette.sub, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    }
                    Spacer(Modifier.height(12.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        SecondaryButton(
                            text = "播放回放",
                            modifier = Modifier.weight(1f),
                            onClick = { controller.showNotice("当前服务端未提供会议录制回放接口") },
                        )
                        SecondaryButton(
                            text = "下载录制",
                            modifier = Modifier.weight(1f),
                            onClick = { controller.showNotice("当前服务端未提供会议录制下载接口") },
                        )
                    }
                }
                SectionTitle("AI 会议摘要")
                SectionCard {
                    Text(
                        "当前服务端未提供会议纪要接口，暂无 AI 摘要。",
                        fontSize = 12.sp,
                        color = palette.sub,
                        lineHeight = 18.sp,
                    )
                }
                SectionTitle("提取待办")
                SectionCard {
                    Text(
                        "当前服务端未提供会议转写与待办提取接口，暂无提取待办。",
                        fontSize = 12.sp,
                        color = palette.sub,
                        lineHeight = 18.sp,
                    )
                }
                SectionTitle("逐字稿")
                SectionCard {
                    Text(
                        "当前服务端未提供会议逐字稿接口，暂无逐字稿。",
                        fontSize = 12.sp,
                        color = palette.sub,
                        lineHeight = 18.sp,
                    )
                }
                Spacer(Modifier.height(16.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    PrimaryButton(
                        text = "发送到群聊",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.showNotice("暂无会议纪要可发送") },
                    )
                    GhostButton(
                        text = "发送邮件",
                        modifier = Modifier.weight(1f),
                        onClick = { controller.showNotice("暂无会议纪要可发送") },
                    )
                }
                Spacer(Modifier.height(18.dp))
            }
        }
    }
}

// ==================== AI 助手 ====================

@Composable
fun AiChatScreen(controller: AppController) {
    val palette = LocalPalette.current
    var input by remember { mutableStateOf("") }
    var scope by remember { mutableStateOf("all") }
    var showMore by remember { mutableStateOf(false) }
    val turns = controller.aiTurns
    val listState = rememberLazyListState()
    val busy = turns.lastOrNull()?.loading == true
    LaunchedEffect(Unit) { if (controller.kbDocs.isEmpty()) controller.loadKbDocs() }
    LaunchedEffect(turns.size, turns.lastOrNull()?.answer?.length) {
        if (turns.isNotEmpty()) listState.animateScrollToItem(turns.lastIndex)
    }
    val publicCount = controller.kbDocs.count { it.visibilityMode == "all" }
    val roleCount = controller.kbDocs.count { it.visibilityMode != "all" }
    fun ask(question: String) {
        val q = question.trim()
        if (q.isEmpty()) return
        controller.askAi(q)
    }
    ScreenShell(
        title = "AI 助手",
        subtitle = "已连接企业知识库",
        onBack = { controller.back() },
        actions = {
            TopActionButton(Icons.Rounded.MoreVert, "更多") { showMore = true }
        },
        scrollable = false,
        bottom = {
            Column(modifier = Modifier.fillMaxWidth().background(palette.card)) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState())
                        .padding(horizontal = 14.dp, vertical = 6.dp),
                    horizontalArrangement = Arrangement.spacedBy(7.dp),
                ) {
                    listOf("总结未读消息", "查看本周会议", "搜索研发规范").forEach { sample ->
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(999.dp))
                                .background(palette.cardAlt)
                                .border(1.dp, palette.line, RoundedCornerShape(999.dp))
                                .clickable { ask(sample) }
                                .padding(horizontal = 11.dp, vertical = 6.dp),
                        ) {
                            Text(sample, fontSize = 11.sp, color = palette.sub, maxLines = 1)
                        }
                    }
                }
                Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(onClick = { controller.showNotice("当前版本暂不支持添加附件提问") }) {
                        Icon(Icons.Rounded.Add, contentDescription = "更多", tint = palette.sub, modifier = Modifier.size(22.dp))
                    }
                    AppTextField(
                        value = input,
                        onValueChange = { input = it },
                        placeholder = "向 AI 助手提问…",
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(onClick = { controller.showNotice("当前版本暂不支持语音提问") }) {
                        Icon(Icons.Rounded.Mic, contentDescription = "语音", tint = palette.sub, modifier = Modifier.size(20.dp))
                    }
                    Box(
                        modifier = Modifier
                            .size(36.dp)
                            .clip(RoundedCornerShape(11.dp))
                            .background(if (input.isNotBlank() && !busy) palette.primary else palette.muted)
                            .clickable(enabled = input.isNotBlank() && !busy) {
                                val q = input
                                input = ""
                                ask(q)
                            },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.Send, contentDescription = "发送", tint = Color.White, modifier = Modifier.size(18.dp))
                    }
                }
            }
        },
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState())
                    .padding(horizontal = 14.dp, vertical = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                SelectableChip("全部知识库", scope == "all") { scope = "all" }
                if (controller.kbDocs.isNotEmpty()) {
                    SelectableChip("全员可见 $publicCount", scope == "public") { scope = "public" }
                    SelectableChip("指定角色 $roleCount", scope == "role") { scope = "role" }
                }
            }
            if (turns.isEmpty()) {
                Column(
                    modifier = Modifier.weight(1f).fillMaxWidth().padding(horizontal = 20.dp),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(
                        modifier = Modifier.size(62.dp).clip(RoundedCornerShape(18.dp)).background(
                            Brush.linearGradient(listOf(Color(0xFF7C5CFC), Color(0xFF4F46E5))),
                        ),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.SmartToy, contentDescription = null, tint = Color.White, modifier = Modifier.size(32.dp))
                    }
                    Spacer(Modifier.height(14.dp))
                    Text("有什么可以帮你？", fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                    Spacer(Modifier.height(6.dp))
                    Text("回答将引用你有权限访问的知识库文档", fontSize = 12.sp, color = palette.sub)
                }
            } else {
                LazyColumn(
                    state = listState,
                    modifier = Modifier.weight(1f).fillMaxWidth().padding(horizontal = 14.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    item { Spacer(Modifier.height(4.dp)) }
                    items(turns, key = { it.id }) { turn ->
                        AiTurnCard(controller, turn)
                    }
                    item { Spacer(Modifier.height(4.dp)) }
                }
            }
        }
    }
    if (showMore) {
        AlertDialog(
            onDismissRequest = { showMore = false },
            title = { Text("AI 助手") },
            text = {
                Column {
                    TextButton(onClick = {
                        showMore = false
                        controller.navigate("kb")
                    }) { Text("查看知识库") }
                    TextButton(onClick = {
                        showMore = false
                        controller.loadKbDocs()
                        controller.showNotice("正在刷新知识库文档")
                    }) { Text("刷新知识库文档") }
                }
            },
            confirmButton = { TextButton(onClick = { showMore = false }) { Text("关闭") } },
        )
    }
}

@Composable
private fun AiTurnCard(controller: AppController, turn: AiTurn) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(horizontalArrangement = Arrangement.End, modifier = Modifier.fillMaxWidth()) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(0.8f)
                    .clip(RoundedCornerShape(topStart = 16.dp, topEnd = 4.dp, bottomEnd = 16.dp, bottomStart = 16.dp))
                    .background(Brush.linearGradient(listOf(Color(0xFF3B78FF), Color(0xFF2F6BFF))))
                    .padding(horizontal = 12.dp, vertical = 9.dp),
            ) {
                Text(turn.question, fontSize = 13.sp, color = Color.White, lineHeight = 20.sp)
            }
        }
        Spacer(Modifier.height(10.dp))
        Row(verticalAlignment = Alignment.Top) {
            Box(
                modifier = Modifier
                    .size(30.dp)
                    .clip(RoundedCornerShape(10.dp))
                    .background(Brush.linearGradient(listOf(Color(0xFF7C5CFC), Color(0xFF4F46E5)))),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.SmartToy, contentDescription = null, tint = Color.White, modifier = Modifier.size(17.dp))
            }
            Spacer(Modifier.width(9.dp))
            Column(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(topStart = 4.dp, topEnd = 16.dp, bottomEnd = 16.dp, bottomStart = 16.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(topStart = 4.dp, topEnd = 16.dp, bottomEnd = 16.dp, bottomStart = 16.dp))
                    .padding(12.dp),
            ) {
                if (turn.loading && turn.answer.isBlank()) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        CircularProgressIndicator(modifier = Modifier.size(14.dp), color = palette.primary, strokeWidth = 2.dp)
                        Spacer(Modifier.width(8.dp))
                        Text("正在检索知识库…", fontSize = 12.sp, color = palette.muted)
                    }
                } else if (!turn.error.isNullOrBlank()) {
                    Text(turn.error ?: "AI 服务异常", fontSize = 13.sp, color = palette.red, lineHeight = 20.sp)
                } else {
                    Text(turn.answer.ifBlank { "暂无回答" }, fontSize = 12.5.sp, color = palette.text, lineHeight = 20.sp)
                    if (turn.loading) {
                        Spacer(Modifier.height(4.dp))
                        Text("生成中…", fontSize = 10.sp, color = palette.muted)
                    }
                    if (turn.citations.isNotEmpty()) {
                        Spacer(Modifier.height(8.dp))
                        Row(
                            modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            turn.citations.forEach { citation ->
                                Row(
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(6.dp))
                                        .background(palette.primarySoft)
                                        .clickable {
                                            val matchedDoc = controller.kbDocs.firstOrNull {
                                                it.name == citation.docName || it.name.contains(citation.docName) || citation.docName.contains(it.name)
                                            }
                                            if (matchedDoc != null) {
                                                controller.navigate("kb-detail", matchedDoc.docId)
                                            } else {
                                                val matchedMeeting = controller.meetings.firstOrNull {
                                                    it.title == citation.docName || citation.docName.contains(it.title)
                                                }
                                                if (matchedMeeting != null) {
                                                    controller.navigate("meeting-record", matchedMeeting.id)
                                                } else if (citation.docName.contains("会议")) {
                                                    controller.navigate("meeting-record")
                                                } else {
                                                    controller.showNotice("未找到引用文档：${citation.docName}")
                                                }
                                            }
                                        }
                                        .padding(horizontal = 6.dp, vertical = 3.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Icon(Icons.Rounded.Description, contentDescription = null, tint = palette.primary, modifier = Modifier.size(12.dp))
                                    Spacer(Modifier.width(4.dp))
                                    Text(
                                        "[${citation.n}] ${citation.docName}",
                                        fontSize = 10.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = palette.primary,
                                        maxLines = 1,
                                    )
                                }
                            }
                        }
                        Spacer(Modifier.height(4.dp))
                        Text(
                            "置信度 ${(turn.confidence * 100).toInt()}% · 模式 ${turn.mode}",
                            fontSize = 10.sp,
                            color = palette.muted,
                        )
                    }
                    if (!turn.loading && turn.error.isNullOrBlank() && turn.answer.isNotBlank()) {
                        Spacer(Modifier.height(8.dp))
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            Row(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(6.dp))
                                    .background(palette.cardAlt)
                                    .clickable {
                                        copyToClipboard(context, "AI 回答", turn.answer)
                                        controller.showNotice("已复制回答")
                                    }
                                    .padding(horizontal = 7.dp, vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(Icons.Rounded.ContentCopy, contentDescription = null, tint = palette.sub, modifier = Modifier.size(12.dp))
                                Spacer(Modifier.width(4.dp))
                                Text("复制", fontSize = 10.sp, color = palette.sub, fontWeight = FontWeight.SemiBold)
                            }
                            Row(
                                modifier = Modifier
                                    .clip(RoundedCornerShape(6.dp))
                                    .background(palette.cardAlt)
                                    .clickable {
                                        copyToClipboard(context, "AI 回答", turn.answer)
                                        controller.showNotice("已复制回答内容，可前往待办中粘贴创建")
                                    }
                                    .padding(horizontal = 7.dp, vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(Icons.Rounded.TaskAlt, contentDescription = null, tint = palette.sub, modifier = Modifier.size(12.dp))
                                Spacer(Modifier.width(4.dp))
                                Text("生成待办", fontSize = 10.sp, color = palette.sub, fontWeight = FontWeight.SemiBold)
                            }
                        }
                    }
                }
            }
        }
    }
}

// ==================== 知识库 ====================

@Composable
fun KbScreen(controller: AppController) {
    val palette = LocalPalette.current
    var query by remember { mutableStateOf("") }
    var showSearch by remember { mutableStateOf(false) }
    var category by remember { mutableStateOf("全部") }
    LaunchedEffect(Unit) { controller.loadKbDocs() }
    val filtered = controller.kbDocs
        .filter { doc ->
            val queryOk = query.isBlank() || doc.name.contains(query, ignoreCase = true) || doc.uploader.contains(query, ignoreCase = true)
            val catOk = when (category) {
                "全员可见" -> doc.visibilityMode == "all"
                "指定角色" -> doc.visibilityMode != "all"
                else -> true
            }
            queryOk && catOk
        }
        .sortedByDescending { it.createdAt }
    ScreenShell(
        title = "知识库",
        subtitle = "可访问 ${controller.kbDocs.size} 篇文档",
        onBack = { controller.back() },
        actions = {
            RefreshAction { controller.loadKbDocs() }
            TopActionButton(Icons.Rounded.Search, "搜索") { showSearch = !showSearch }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            if (showSearch) {
                Spacer(Modifier.height(6.dp))
                AppTextField(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = "搜索文档名称或上传者",
                    leadingIcon = Icons.Rounded.Search,
                )
            }
            Spacer(Modifier.height(8.dp))
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                listOf("全部", "全员可见", "指定角色").forEach { label ->
                    SelectableChip(label, category == label) { category = label }
                }
            }
            Spacer(Modifier.height(10.dp))
            GradientCard(
                colors = listOf(
                    palette.primary.copy(alpha = 0.12f),
                    palette.purple.copy(alpha = 0.06f),
                ),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().clickable { controller.navigate("ai-chat") },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconBox(Icons.Rounded.SmartToy, palette.primary, palette.card, 40.dp, 20.dp, 13.dp)
                    Spacer(Modifier.width(10.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text("问知识库", fontSize = 12.5.sp, fontWeight = FontWeight.Bold, color = palette.text)
                        Text("用自然语言搜索企业文档", fontSize = 11.sp, color = palette.muted)
                    }
                    Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.primary, modifier = Modifier.size(16.dp))
                }
            }
            SectionTitle("最近更新", "${filtered.size} 篇")
            when {
                controller.kbLoading && controller.kbDocs.isEmpty() -> LoadingView()
                controller.kbDocs.isEmpty() -> EmptyState("暂无可访问的知识库文档")
                filtered.isEmpty() -> EmptyState("没有符合条件的文档")
                else -> {
                    val colors = listOf(palette.primary, palette.purple, palette.green, palette.amber, palette.red)
                    SectionCard(padding = 0.dp) {
                        filtered.forEachIndexed { index, doc ->
                            val color = colors[(doc.name.hashCode().let { if (it < 0) -it else it }) % colors.size]
                            KbRow(doc, color) { controller.navigate("kb-detail", doc.docId) }
                            if (index != filtered.lastIndex) {
                                Box(Modifier.fillMaxWidth().padding(start = 58.dp, end = 12.dp).height(1.dp).background(palette.line))
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun KbRow(doc: KbDoc, color: Color, onClick: () -> Unit) {
    val palette = LocalPalette.current
    val visibleAll = doc.visibilityMode == "all"
    val visibilityLabel = if (visibleAll) "全员可见" else "指定角色"
    Row(
        modifier = Modifier.fillMaxWidth().clickable { onClick() }.padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconBox(Icons.Rounded.Description, Color.White, color, 36.dp, 18.dp, 12.dp)
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(doc.name, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(2.dp))
            Text(
                "$visibilityLabel · ${doc.uploader.ifBlank { "系统" }} · ${formatDateTime(doc.createdAt)}",
                fontSize = 11.sp,
                color = palette.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.width(6.dp))
        Pill(
            visibilityLabel,
            if (visibleAll) palette.greenSoft else palette.primarySoft,
            if (visibleAll) palette.green else palette.primary,
        )
    }
}

// ==================== 知识库文档详情 ====================

@Composable
fun KbDetailScreen(controller: AppController, docId: String?) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    var showMore by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { if (controller.kbDocs.isEmpty()) controller.loadKbDocs() }
    val doc: KbDoc? = controller.kbDocs.firstOrNull { it.docId == docId }
    ScreenShell(
        title = "文档详情",
        onBack = { controller.back() },
        actions = {
            TopActionButton(Icons.Rounded.MoreVert, "更多") { showMore = true }
        },
    ) {
        if (doc == null) {
            if (controller.kbLoading) LoadingView() else EmptyState("文档不存在或暂无权限")
        } else {
            run {
                val visibleAll = doc.visibilityMode == "all"
                Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 6.dp)) {
                    SectionCard {
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                            Pill(
                                if (visibleAll) "全员可见" else "指定角色",
                                if (visibleAll) palette.greenSoft else palette.primarySoft,
                                if (visibleAll) palette.green else palette.primary,
                            )
                            Pill(fileTypeLabel(doc.name, ""), palette.cardAlt, palette.sub)
                            Pill("${doc.chunkCount} 个片段", palette.cardAlt, palette.sub)
                        }
                        Spacer(Modifier.height(10.dp))
                        Text(doc.name, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = palette.text, lineHeight = 25.sp)
                        Spacer(Modifier.height(6.dp))
                        Text(
                            "${doc.uploader.ifBlank { "系统" }} · 更新于 ${formatDateTime(doc.createdAt)}" +
                                if (doc.size > 0) " · ${formatSize(doc.size)}" else "",
                            fontSize = 11.sp,
                            color = palette.muted,
                        )
                    }
                    Spacer(Modifier.height(12.dp))
                    GradientCard(
                        colors = listOf(
                            palette.primary.copy(alpha = 0.10f),
                            palette.purple.copy(alpha = 0.05f),
                        ),
                    ) {
                        Row(verticalAlignment = Alignment.Top) {
                            IconBox(Icons.Rounded.SmartToy, palette.primary, palette.card, 32.dp, 16.dp, 11.dp)
                            Spacer(Modifier.width(9.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text("AI 摘要", fontSize = 11.5.sp, fontWeight = FontWeight.Bold, color = palette.text)
                                Spacer(Modifier.height(2.dp))
                                Text(
                                    "当前服务端未提供文档摘要接口，可点击下方“问 AI 助手”获取相关内容。",
                                    fontSize = 11.sp,
                                    color = palette.sub,
                                    lineHeight = 16.sp,
                                )
                            }
                        }
                    }
                    Spacer(Modifier.height(12.dp))
                    SectionCard {
                        Text("文档正文", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                        Spacer(Modifier.height(8.dp))
                        Text(
                            "当前服务端未提供文档正文接口，暂无法在线预览正文。",
                            fontSize = 12.sp,
                            color = palette.sub,
                            lineHeight = 18.sp,
                        )
                    }
                    Spacer(Modifier.height(16.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        PrimaryButton(
                            text = "问 AI 助手",
                            modifier = Modifier.weight(1f),
                            onClick = { controller.navigate("ai-chat") },
                        )
                        GhostButton(
                            text = "分享到群聊",
                            modifier = Modifier.weight(1f),
                            onClick = {
                                copyToClipboard(context, "文档名称", doc.name)
                                controller.showNotice("文档名称已复制，可在群聊中分享")
                            },
                        )
                    }
                    Spacer(Modifier.height(18.dp))
                }
            }
        }
    }
    if (showMore && doc != null) {
        AlertDialog(
            onDismissRequest = { showMore = false },
            title = { Text("文档操作") },
            text = {
                Column {
                    TextButton(onClick = {
                        showMore = false
                        controller.loadKbDocs()
                        controller.showNotice("正在刷新文档列表")
                    }) { Text("刷新文档列表") }
                    TextButton(onClick = {
                        showMore = false
                        copyToClipboard(context, "文档名称", doc.name)
                        controller.showNotice("文档名称已复制")
                    }) { Text("复制文档名称") }
                    TextButton(onClick = {
                        showMore = false
                        controller.navigate("ai-chat")
                    }) { Text("问 AI 助手") }
                }
            },
            confirmButton = { TextButton(onClick = { showMore = false }) { Text("关闭") } },
        )
    }
}

// ==================== 通知中心 ====================

@Composable
fun NotificationsScreen(controller: AppController) {
    val palette = LocalPalette.current
    var filter by remember { mutableStateOf("all") }
    LaunchedEffect(Unit) { controller.loadNotifications() }
    val localUnread = controller.notifications.count { !it.read }
    val unreadCount = if (controller.notifications.isNotEmpty()) localUnread else controller.unreadNotifications
    val filtered = controller.notifications.filter { item ->
        when (filter) {
            "unread" -> !item.read
            "meeting" -> item.category == "meeting" || item.type.contains("meeting", ignoreCase = true)
            "todo" -> item.category == "task" || item.type.contains("task", ignoreCase = true) || item.type.contains("todo", ignoreCase = true)
            "mail" -> item.category == "mail" || item.type.contains("mail", ignoreCase = true)
            "system" -> item.category == "system" || item.category == "security" || item.category == "announcement" || item.category == "conversation"
            else -> true
        }
    }
    fun openNotification(item: NotificationItem) {
        if (!item.read) controller.markNotificationRead(item.id)
        val cat = item.category.lowercase(Locale.ROOT)
        val type = item.type.lowercase(Locale.ROOT)
        when {
            cat == "task" || type.contains("task") || type.contains("todo") -> controller.navigate("todo-list")
            cat == "meeting" || type.contains("meeting") -> controller.navigate("meeting-list")
            cat == "mail" || type.contains("mail") -> controller.navigate("mail-list")
            cat == "conversation" -> controller.switchTab("chats")
            cat == "security" -> controller.navigate("security")
            else -> controller.showNotice(item.title.ifBlank { "通知已读" })
        }
    }
    ScreenShell(
        title = "通知中心",
        onBack = { controller.back() },
        actions = {
            Box(
                modifier = Modifier
                    .padding(end = 8.dp)
                    .clip(RoundedCornerShape(9.dp))
                    .clickable(enabled = unreadCount > 0) { controller.markAllNotificationsRead() }
                    .padding(horizontal = 6.dp, vertical = 6.dp),
            ) {
                Text(
                    "全部已读",
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = if (unreadCount > 0) palette.primary else palette.muted,
                )
            }
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            Spacer(Modifier.height(6.dp))
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                listOf(
                    "all" to "全部",
                    "unread" to "未读 $unreadCount",
                    "meeting" to "会议",
                    "todo" to "待办",
                    "mail" to "邮件",
                    "system" to "系统",
                ).forEach { (id, label) ->
                    SelectableChip(label, filter == id) { filter = id }
                }
            }
            Spacer(Modifier.height(10.dp))
            when {
                controller.notificationsLoading && controller.notifications.isEmpty() -> LoadingView()
                controller.notifications.isEmpty() -> EmptyState("暂无通知")
                filtered.isEmpty() -> EmptyState("暂无符合条件的通知")
                else -> {
                    SectionCard(padding = 0.dp) {
                        filtered.forEachIndexed { index, item ->
                            NotificationRow(
                                item = item,
                                onClick = { openNotification(item) },
                                onDelete = { controller.deleteNotification(item.id) },
                            )
                            if (index != filtered.lastIndex) {
                                Box(Modifier.fillMaxWidth().padding(start = 58.dp, end = 12.dp).height(1.dp).background(palette.line))
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.height(18.dp))
        }
    }
}

@Composable
private fun NotificationRow(
    item: NotificationItem,
    onClick: () -> Unit,
    onDelete: () -> Unit,
) {
    val palette = LocalPalette.current
    val cat = item.category.lowercase(Locale.ROOT)
    val type = item.type.lowercase(Locale.ROOT)
    val icon: ImageVector
    val color: Color
    when {
        cat == "task" || type.contains("task") || type.contains("todo") -> {
            icon = Icons.Rounded.TaskAlt
            color = palette.green
        }
        cat == "meeting" || type.contains("meeting") -> {
            icon = Icons.Rounded.Videocam
            color = palette.purple
        }
        cat == "mail" || type.contains("mail") -> {
            icon = Icons.Rounded.Email
            color = palette.red
        }
        cat == "security" -> {
            icon = Icons.Rounded.Shield
            color = palette.amber
        }
        cat == "conversation" -> {
            icon = Icons.Rounded.ChatBubbleOutline
            color = palette.primary
        }
        cat == "announcement" || type.contains("announce") -> {
            icon = Icons.Rounded.NotificationsActive
            color = palette.amber
        }
        else -> {
            icon = Icons.Rounded.NotificationsNone
            color = palette.sub
        }
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (!item.read) palette.primarySoft.copy(alpha = 0.40f) else palette.card)
            .clickable { onClick() }
            .padding(start = 12.dp, end = 4.dp, top = 11.dp, bottom = 11.dp),
        verticalAlignment = Alignment.Top,
    ) {
        IconBox(icon, Color.White, color, 36.dp, 18.dp, 12.dp)
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (!item.read) {
                    Box(Modifier.size(6.dp).clip(CircleShape).background(palette.primary))
                    Spacer(Modifier.width(5.dp))
                }
                Text(
                    item.title,
                    fontSize = 12.5.sp,
                    fontWeight = if (item.read) FontWeight.Medium else FontWeight.Bold,
                    color = palette.text,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.width(6.dp))
                Text(formatSmartTime(item.createdAt), fontSize = 10.sp, color = palette.muted)
            }
            if (item.body.isNotBlank()) {
                Spacer(Modifier.height(3.dp))
                Text(item.body, fontSize = 11.5.sp, color = palette.sub, maxLines = 2, overflow = TextOverflow.Ellipsis, lineHeight = 16.sp)
            }
        }
        IconButton(onClick = onDelete, modifier = Modifier.size(32.dp)) {
            Icon(Icons.Rounded.Delete, contentDescription = "删除通知", tint = palette.muted, modifier = Modifier.size(16.dp))
        }
    }
}

