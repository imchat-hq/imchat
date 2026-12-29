package com.imchat.android.ui.screens

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.drag
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AlternateEmail
import androidx.compose.material.icons.rounded.Assignment
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Bedtime
import androidx.compose.material.icons.rounded.Business
import androidx.compose.material.icons.rounded.CameraAlt
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Campaign
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.Fingerprint
import androidx.compose.material.icons.rounded.Folder
import androidx.compose.material.icons.rounded.HelpOutline
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Language
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Logout
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PhotoLibrary
import androidx.compose.material.icons.rounded.PrivacyTip
import androidx.compose.material.icons.rounded.Restore
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.Smartphone
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.TaskAlt
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.Vibration
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material.icons.rounded.VolumeUp
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import com.imchat.android.ui.Text
import com.imchat.android.ui.tr
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import com.imchat.android.BuildConfig
import com.imchat.android.data.AppController
import com.imchat.android.ui.AppTextField
import com.imchat.android.ui.Avatar
import com.imchat.android.ui.BottomNav
import com.imchat.android.ui.LoadingView
import com.imchat.android.ui.LocalPalette
import com.imchat.android.ui.PrimaryButton
import com.imchat.android.ui.ScreenShell
import com.imchat.android.ui.SectionCard
import com.imchat.android.ui.TopActionButton
import com.imchat.android.ui.formatSize
import com.imchat.android.ui.presenceColor
import com.imchat.android.ui.presenceLabel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.ByteArrayOutputStream

@Composable
fun MeScreen(controller: AppController) {
    val palette = LocalPalette.current
    var showLanguageDialog by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (controller.profile == null) controller.refreshProfile()
        controller.refreshTotpStatus()
        if (controller.tasks.isEmpty()) controller.loadTasks()
        if (controller.meetings.isEmpty()) controller.loadMeetings()
        if (controller.files.isEmpty()) controller.loadFiles()
        if (controller.mailAccount == null) controller.loadMailAccount()
    }
    val user = controller.profile?.user ?: controller.me
    val status = user?.status ?: "online"
    val todoCount = controller.tasks.count { it.status != "done" }
    val meetingCount = controller.meetings.count { it.phase == "upcoming" || it.phase == "ongoing" }
    val fileCount = controller.files.size
    ScreenShell(
        title = "我的",
        actions = {
            TopActionButton(Icons.Rounded.Settings, "设置") { controller.navigate("settings") }
        },
        bottom = {
            BottomNav(
                current = "me",
                unreadChats = controller.conversations.sumOf { it.unread },
                unreadNotifications = controller.unreadNotifications,
                onSelect = { controller.switchTab(it) },
            )
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(top = 8.dp, bottom = 16.dp)) {
            GradientCard(
                colors = listOf(palette.primary.copy(alpha = 0.10f), palette.purple.copy(alpha = 0.06f)),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Avatar(
                        user?.name ?: "我",
                        user?.avatarColor ?: "",
                        64.dp,
                        presence = status,
                        avatar = user?.avatar ?: "",
                    )
                    Spacer(Modifier.width(12.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            user?.name ?: "未登录",
                            fontSize = 17.sp,
                            fontWeight = FontWeight.Bold,
                            color = palette.text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Spacer(Modifier.height(2.dp))
                        Text(
                            listOf(user?.department.orEmpty(), user?.title.orEmpty())
                                .filter { it.isNotBlank() }
                                .joinToString(" · ")
                                .ifBlank { "未设置部门与职位" },
                            fontSize = 11.sp,
                            color = palette.muted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Spacer(Modifier.height(8.dp))
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Tag(presenceLabel(status), palette.greenSoft, palette.green, dot = presenceColor(status))
                            controller.roles.take(2).forEach { role ->
                                Tag(role, palette.primarySoft, palette.primary)
                            }
                        }
                    }
                    Spacer(Modifier.width(6.dp))
                    IconButton(onClick = { controller.navigate("profile-edit") }) {
                        Icon(Icons.Rounded.Edit, contentDescription = "编辑资料", tint = palette.sub, modifier = Modifier.size(20.dp))
                    }
                }
                Spacer(Modifier.height(16.dp))
                Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.line))
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceAround,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    StatItem(todoCount.toString(), "待办") { controller.navigate("todo-list") }
                    StatItem(meetingCount.toString(), "会议") { controller.navigate("meeting-list") }
                    StatItem(fileCount.toString(), "文件") { controller.navigate("files") }
                }
            }
            SectionLabel("账号与安全")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Shield,
                    title = "安全设置",
                    subtitle = "登录设备、修改密码、动码令",
                    showChevron = true,
                    onClick = { controller.navigate("security") },
                )
                val bound = controller.totpStatus.bound
                MeRow(
                    icon = Icons.Rounded.Key,
                    title = "动码令",
                    subtitle = when {
                        bound -> "已绑定 · 30 秒动态验证码"
                        controller.totpStatus.required -> "未绑定 · 管理员已要求绑定"
                        else -> "未绑定 · 点击完成绑定"
                    },
                    showChevron = true,
                    showDivider = false,
                    trailing = {
                        Tag(
                            if (bound) "已开启" else "未绑定",
                            if (bound) palette.greenSoft else palette.amberSoft,
                            if (bound) palette.green else palette.amber,
                        )
                    },
                    onClick = {
                        if (bound) controller.navigate("security") else controller.navigate("bind-totp")
                    },
                )
            }
            SectionLabel("偏好设置")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Email,
                    title = "邮箱绑定",
                    subtitle = controller.mailAccount?.takeIf { it.configured }?.email
                        ?: "配置 IMAP/SMTP 邮箱账号",
                    showChevron = true,
                    onClick = { controller.navigate("mail-account") },
                )
                MeRow(
                    icon = Icons.Rounded.NotificationsNone,
                    title = "通知设置",
                    subtitle = "消息提醒、邮件通知、免打扰",
                    showChevron = true,
                    onClick = { controller.navigate("notification-settings") },
                )
                MeRow(
                    icon = Icons.Rounded.Tune,
                    title = "通用设置",
                    subtitle = "主题、字体、存储与语言",
                    showChevron = true,
                    onClick = { controller.navigate("settings") },
                )
                MeRow(
                    icon = Icons.Rounded.Language,
                    title = "语言",
                    subtitle = if (controller.language == "en-US") "English" else "简体中文",
                    showChevron = true,
                    showDivider = false,
                    onClick = { showLanguageDialog = true },
                )
            }
            SectionLabel("其他")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.HelpOutline,
                    title = "帮助与反馈",
                    subtitle = "使用指南、问题反馈",
                    showChevron = true,
                    onClick = { controller.showNotice("帮助与反馈：请联系企业管理员或通过工单提交问题") },
                )
                MeRow(
                    icon = Icons.Rounded.Info,
                    title = "关于 IM-Chat",
                    subtitle = "版本 ${BuildConfig.VERSION_NAME}",
                    showChevron = true,
                    showDivider = false,
                    onClick = { controller.navigate("settings") },
                )
            }
            Spacer(Modifier.height(16.dp))
            DangerButton("退出登录", onClick = { controller.logout() }, icon = Icons.Rounded.Logout)
            Spacer(Modifier.height(12.dp))
            Text(
                "IM-Chat Android v${BuildConfig.VERSION_NAME}",
                fontSize = 11.sp,
                color = palette.muted,
                modifier = Modifier.fillMaxWidth(),
                textAlign = TextAlign.Center,
            )
        }
    }
    if (showLanguageDialog) {
        LanguagePickerDialog(controller) { showLanguageDialog = false }
    }
}

@Composable
fun ProfileEditScreen(controller: AppController) {
    val palette = LocalPalette.current
    val profile = controller.profile
    val user = profile?.user ?: controller.me
    var displayName by remember(profile) { mutableStateOf(profile?.user?.displayName ?: "") }
    var title by remember(profile) { mutableStateOf(profile?.user?.title ?: "") }
    var bio by remember(profile) { mutableStateOf(profile?.bio ?: "") }
    var gender by remember(profile) { mutableStateOf(profile?.gender ?: "") }
    var birthday by remember(profile) { mutableStateOf(profile?.birthday ?: "") }
    var phone by remember(profile) { mutableStateOf(profile?.phone ?: "") }
    var landline by remember(profile) { mutableStateOf(profile?.landline ?: "") }
    var email by remember(profile) { mutableStateOf(profile?.email ?: "") }
    var avatar by remember(profile) { mutableStateOf(profile?.user?.avatar ?: "") }
    var avatarColor by remember(profile) { mutableStateOf(profile?.user?.avatarColor ?: "") }
    var avatarBusy by remember { mutableStateOf(false) }
    var showAvatarDialog by remember { mutableStateOf(false) }
    var presetTab by remember { mutableStateOf(0) }
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val avatarPicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) {
            avatarBusy = true
            scope.launch {
                val dataUrl = withContext(Dispatchers.IO) { encodeAvatarDataUrl(context, uri) }
                avatarBusy = false
                if (dataUrl != null) {
                    avatar = dataUrl
                    controller.showNotice("头像已选择，点击保存后生效")
                } else {
                    controller.showNotice("头像处理失败，请更换图片重试")
                }
            }
        }
    }

    LaunchedEffect(Unit) { if (controller.profile == null) controller.refreshProfile() }

    val save: () -> Unit = {
        val patch = JSONObject().apply {
            put("display_name", displayName.trim())
            put("title", title.trim())
            put("bio", bio.trim())
            put("gender", gender)
            put("birthday", birthday.trim())
            put("phone", phone.trim())
            put("landline", landline.trim())
            put("email", email.trim())
            put("avatar", avatar)
            put("avatar_color", avatarColor)
        }
        controller.updateProfile(patch)
    }
    val notifyApproval: () -> Unit = {
        controller.showNotice("修改部门或职位需提交管理员审批，请联系管理员")
    }

    ScreenShell(
        title = "编辑资料",
        onBack = { controller.back() },
        actions = { SaveChip("保存") { save() } },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 20.dp)) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 6.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Box(
                    modifier = Modifier.clickable(enabled = !avatarBusy) { showAvatarDialog = true },
                ) {
                    Avatar(
                        user?.name ?: "我",
                        avatarColor,
                        88.dp,
                        presence = user?.status ?: "online",
                        avatar = avatar,
                    )
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .size(28.dp)
                            .clip(CircleShape)
                            .background(palette.primary)
                            .border(2.dp, palette.bg, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            Icons.Rounded.CameraAlt,
                            contentDescription = "更换头像",
                            tint = Color.White,
                            modifier = Modifier.size(15.dp),
                        )
                    }
                }
                Spacer(Modifier.height(8.dp))
                Text(
                    if (avatarBusy) "正在处理头像…" else "点击更换头像",
                    fontSize = 11.sp,
                    color = palette.muted,
                )
            }
            SectionCard(padding = 0.dp) {
                Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 2.dp)) {
                    KvRow("姓名", user?.name?.takeIf { it.isNotBlank() } ?: "未设置")
                    KvRow("手机号", profile?.phone?.takeIf { it.isNotBlank() } ?: "未设置")
                    KvRow("办公座机", profile?.landline?.takeIf { it.isNotBlank() } ?: "未设置")
                    KvRow(
                        "企业邮箱",
                        profile?.email?.takeIf { it.isNotBlank() } ?: "未设置",
                        valueColor = if (!profile?.email.isNullOrBlank()) palette.primary else null,
                        showDivider = false,
                    )
                }
            }
            SectionLabel("部门与职位")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Business,
                    title = "所属部门",
                    subtitle = user?.departmentPath?.takeIf { it.isNotBlank() }
                        ?: user?.department?.takeIf { it.isNotBlank() }
                        ?: "未设置",
                    showChevron = true,
                    trailing = { Tag("需审批", palette.amberSoft, palette.amber) },
                    onClick = notifyApproval,
                )
                MeRow(
                    icon = Icons.Rounded.Person,
                    title = "职位",
                    subtitle = user?.title?.takeIf { it.isNotBlank() } ?: "未设置",
                    showChevron = true,
                    showDivider = false,
                    trailing = { Tag("需审批", palette.amberSoft, palette.amber) },
                    onClick = notifyApproval,
                )
            }
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 12.dp)
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.amberSoft)
                    .padding(14.dp),
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {
                    Icon(Icons.Rounded.Info, contentDescription = null, tint = palette.amber, modifier = Modifier.size(16.dp))
                    Text(
                        "修改部门或职位需提交管理员审批，审批通过后自动生效。姓名、手机号等实名信息请联系管理员修改。",
                        fontSize = 10.5.sp,
                        color = palette.sub,
                        lineHeight = 16.sp,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
            SectionLabel("个人签名")
            AppTextField(
                value = bio,
                onValueChange = { bio = it },
                placeholder = "写一句个人签名",
                singleLine = false,
                minLines = 3,
            )
            SectionLabel("修改个人资料")
            SectionCard {
                AppTextField(value = displayName, onValueChange = { displayName = it }, placeholder = "姓名")
                Spacer(Modifier.height(8.dp))
                AppTextField(value = phone, onValueChange = { phone = it }, placeholder = "手机号", keyboardType = KeyboardType.Phone)
                Spacer(Modifier.height(8.dp))
                AppTextField(value = landline, onValueChange = { landline = it }, placeholder = "办公座机", keyboardType = KeyboardType.Phone)
                Spacer(Modifier.height(8.dp))
                AppTextField(value = email, onValueChange = { email = it }, placeholder = "企业邮箱", keyboardType = KeyboardType.Email)
                Spacer(Modifier.height(8.dp))
                AppTextField(value = title, onValueChange = { title = it }, placeholder = "职位")
                Spacer(Modifier.height(10.dp))
                Text("性别", fontSize = 12.sp, color = palette.sub)
                Spacer(Modifier.height(6.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf("" to "不设置", "male" to "男", "female" to "女").forEach { (id, label) ->
                        val selected = gender == id
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(999.dp))
                                .background(if (selected) palette.primary else palette.cardAlt)
                                .clickable { gender = id }
                                .padding(horizontal = 14.dp, vertical = 7.dp),
                        ) {
                            Text(label, fontSize = 12.sp, color = if (selected) Color.White else palette.sub)
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                AppTextField(value = birthday, onValueChange = { birthday = it }, placeholder = "生日 YYYY-MM-DD")
            }
            Spacer(Modifier.height(16.dp))
            OutlineButton(
                text = "申请修改部门 / 职位",
                icon = Icons.Rounded.Edit,
                onClick = notifyApproval,
            )
        }
    }
    if (showAvatarDialog) {
        Dialog(onDismissRequest = { showAvatarDialog = false }) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(20.dp))
                    .background(palette.card)
                    .padding(16.dp),
            ) {
                Text("更换头像", fontSize = 16.sp, fontWeight = FontWeight.Bold, color = palette.text)
                Spacer(Modifier.height(4.dp))
                Text("选择系统头像或上传图片，保存资料后生效", fontSize = 11.sp, color = palette.muted)
                Spacer(Modifier.height(10.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(
                        modifier = Modifier
                            .weight(1f)
                            .clip(RoundedCornerShape(12.dp))
                            .background(palette.cardAlt)
                            .clickable {
                                showAvatarDialog = false
                                avatarPicker.launch("image/*")
                            }
                            .padding(horizontal = 10.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        Icon(Icons.Rounded.PhotoLibrary, contentDescription = null, tint = palette.primary, modifier = Modifier.size(17.dp))
                        Spacer(Modifier.width(5.dp))
                        Text("相册上传", fontSize = 12.5.sp, color = palette.text)
                    }
                    Row(
                        modifier = Modifier
                            .weight(1f)
                            .clip(RoundedCornerShape(12.dp))
                            .background(palette.cardAlt)
                            .clickable {
                                showAvatarDialog = false
                                avatar = ""
                                avatarColor = ""
                            }
                            .padding(horizontal = 10.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        Icon(Icons.Rounded.Restore, contentDescription = null, tint = palette.sub, modifier = Modifier.size(17.dp))
                        Spacer(Modifier.width(5.dp))
                        Text("默认头像", fontSize = 12.5.sp, color = palette.text)
                    }
                }
                Spacer(Modifier.height(10.dp))
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    AvatarPresetGroups.forEachIndexed { index, group ->
                        val active = index == presetTab
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(999.dp))
                                .background(if (active) palette.primary else palette.cardAlt)
                                .clickable { presetTab = index }
                                .padding(horizontal = 10.dp, vertical = 6.dp),
                        ) {
                            Text(
                                group.first,
                                fontSize = 11.5.sp,
                                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                                color = if (active) Color.White else palette.sub,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(10.dp))
                val presetPaths = AvatarPresetGroups.getOrNull(presetTab)?.second.orEmpty()
                presetPaths.chunked(4).forEach { rowItems ->
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(bottom = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        rowItems.forEach { path ->
                            val selected = avatar == path
                            Box(
                                modifier = Modifier
                                    .weight(1f)
                                    .clip(RoundedCornerShape(14.dp))
                                    .border(
                                        if (selected) 2.dp else 0.dp,
                                        if (selected) palette.primary else Color.Transparent,
                                        RoundedCornerShape(14.dp),
                                    )
                                    .clickable {
                                        avatar = path
                                        avatarColor = ""
                                        showAvatarDialog = false
                                        controller.showNotice("头像已选择，点击保存后生效")
                                    }
                                    .padding(3.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                Avatar(
                                    name = user?.name ?: "我",
                                    color = "",
                                    size = 54.dp,
                                    avatar = path,
                                )
                            }
                        }
                        repeat(4 - rowItems.size) {
                            Spacer(Modifier.weight(1f))
                        }
                    }
                }
                Spacer(Modifier.height(2.dp))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(palette.cardAlt)
                        .clickable { showAvatarDialog = false }
                        .padding(vertical = 11.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text("取消", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = palette.sub)
                }
            }
        }
    }
}

@Composable
private fun LanguagePickerDialog(controller: AppController, onDismiss: () -> Unit) {
    val palette = LocalPalette.current
    Dialog(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(20.dp))
                .background(palette.card)
                .padding(16.dp),
        ) {
            Text("选择语言", fontSize = 16.sp, fontWeight = FontWeight.Bold, color = palette.text)
            Spacer(Modifier.height(10.dp))
            listOf("zh-CN" to "简体中文", "en-US" to "English").forEach { (code, label) ->
                val active = controller.language == code
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(if (active) palette.primary.copy(alpha = 0.10f) else Color.Transparent)
                        .clickable {
                            controller.switchLanguage(code)
                            onDismiss()
                        }
                        .padding(horizontal = 12.dp, vertical = 13.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        label,
                        fontSize = 14.sp,
                        color = palette.text,
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Normal,
                        modifier = Modifier.weight(1f),
                        translate = false,
                    )
                    if (active) {
                        Icon(Icons.Rounded.Check, contentDescription = null, tint = palette.primary, modifier = Modifier.size(18.dp))
                    }
                }
            }
            Spacer(Modifier.height(6.dp))
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(12.dp))
                    .background(palette.cardAlt)
                    .clickable(onClick = onDismiss)
                    .padding(vertical = 11.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text("取消", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = palette.sub)
            }
        }
    }
}

private val AvatarPresetGroups: List<Pair<String, List<String>>> = listOf(
    "动漫" to (1..6).map { "/avatars/anime-${it.toString().padStart(2, '0')}.png" },
    "可爱" to (1..10).map { "/avatars/cute-${it.toString().padStart(2, '0')}.png" },
    "美女" to (1..5).map { "/avatars/beauty-${it.toString().padStart(2, '0')}.png" },
    "魅力" to (1..10).map { "/avatars/glamour-${it.toString().padStart(2, '0')}.png" },
    "帅哥" to (1..10).map { "/avatars/handsome-${it.toString().padStart(2, '0')}.png" },
    "强壮" to (1..10).map { "/avatars/strong-${it.toString().padStart(2, '0')}.png" },
    "风景" to (1..4).map { "/avatars/scenery-${it.toString().padStart(2, '0')}.png" },
    "卡通" to (1..4).map { "/avatars/cartoon-${it.toString().padStart(2, '0')}.png" },
)

private fun encodeAvatarDataUrl(context: Context, uri: Uri): String? {
    return try {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (bounds.outWidth / sample > 1024 || bounds.outHeight / sample > 1024) sample *= 2
        val decodeOptions = BitmapFactory.Options().apply { inSampleSize = sample }
        val source = context.contentResolver.openInputStream(uri)?.use {
            BitmapFactory.decodeStream(it, null, decodeOptions)
        } ?: return null
        val side = minOf(source.width, source.height)
        val cropped = Bitmap.createBitmap(source, (source.width - side) / 2, (source.height - side) / 2, side, side)
        val scaled = Bitmap.createScaledBitmap(cropped, 256, 256, true)
        if (scaled !== cropped) cropped.recycle()
        if (source !== cropped) source.recycle()
        val out = ByteArrayOutputStream()
        var quality = 88
        scaled.compress(Bitmap.CompressFormat.JPEG, quality, out)
        while (out.size() > 280_000 && quality > 40) {
            out.reset()
            quality -= 10
            scaled.compress(Bitmap.CompressFormat.JPEG, quality, out)
        }
        scaled.recycle()
        "data:image/jpeg;base64," + Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    } catch (_: Exception) {
        null
    }
}

@Composable
fun SecurityScreen(controller: AppController) {
    val palette = LocalPalette.current
    var oldPassword by remember { mutableStateOf("") }
    var newPassword by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var localError by remember { mutableStateOf<String?>(null) }
    var showPasswordForm by remember { mutableStateOf(false) }
    var biometric by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) { controller.refreshTotpStatus() }

    val bound = controller.totpStatus.bound
    val required = controller.totpStatus.required
    val statusColor = if (bound) palette.green else palette.amber
    val statusText = when {
        bound -> "安全"
        required -> "待绑定"
        else -> "待完善"
    }
    val statusDesc = when {
        bound -> "已开启保护"
        required -> "管理员已要求绑定动码令"
        else -> "建议绑定动码令"
    }

    ScreenShell(title = "安全设置", onBack = { controller.back() }) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(top = 8.dp, bottom = 20.dp)) {
            GradientCard(
                colors = listOf(palette.green.copy(alpha = 0.10f), palette.primary.copy(alpha = 0.06f)),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text("账号安全状态", fontSize = 11.sp, color = palette.muted)
                        Spacer(Modifier.height(2.dp))
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(statusText, fontSize = 20.sp, fontWeight = FontWeight.Bold, color = statusColor)
                            Spacer(Modifier.width(6.dp))
                            Text(statusDesc, fontSize = 11.sp, color = statusColor)
                        }
                    }
                    Box(
                        modifier = Modifier
                            .size(52.dp)
                            .clip(CircleShape)
                            .background(statusColor.copy(alpha = 0.16f)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            modifier = Modifier
                                .size(40.dp)
                                .clip(CircleShape)
                                .background(palette.card),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(Icons.Rounded.Shield, contentDescription = null, tint = statusColor, modifier = Modifier.size(20.dp))
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (bound) {
                        Tag("已绑定动码令", palette.greenSoft, palette.green)
                    } else {
                        Tag("未绑定动码令", palette.amberSoft, palette.amber)
                    }
                    if (required) {
                        Tag(
                            if (bound) "已满足管理员要求" else "管理员要求绑定",
                            palette.amberSoft,
                            palette.amber,
                        )
                    }
                    Tag("建议开启生物识别", palette.amberSoft, palette.amber)
                }
            }
            SectionLabel("账号安全")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Lock,
                    title = "修改登录密码",
                    subtitle = "定期更换登录密码，保障账号安全",
                    showChevron = true,
                    showDivider = !showPasswordForm,
                    onClick = { showPasswordForm = !showPasswordForm },
                )
                if (showPasswordForm) {
                    Column(modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 6.dp)) {
                        AppTextField(value = oldPassword, onValueChange = { oldPassword = it }, placeholder = "当前密码", password = true)
                        Spacer(Modifier.height(8.dp))
                        AppTextField(value = newPassword, onValueChange = { newPassword = it }, placeholder = "新密码（至少 8 位）", password = true)
                        Spacer(Modifier.height(8.dp))
                        AppTextField(value = confirm, onValueChange = { confirm = it }, placeholder = "确认新密码", password = true)
                        if (!localError.isNullOrBlank()) {
                            Spacer(Modifier.height(8.dp))
                            Text(localError ?: "", fontSize = 12.sp, color = palette.red)
                        }
                        Spacer(Modifier.height(12.dp))
                        PrimaryButton(
                            text = "修改密码",
                            enabled = oldPassword.isNotBlank() && newPassword.isNotBlank() && confirm.isNotBlank(),
                            onClick = {
                                localError = when {
                                    newPassword.length < 8 -> "新密码至少 8 位"
                                    newPassword != confirm -> "两次输入的新密码不一致"
                                    else -> null
                                }
                                if (localError == null) {
                                    controller.changePassword(oldPassword, newPassword)
                                    oldPassword = ""
                                    newPassword = ""
                                    confirm = ""
                                }
                            },
                        )
                        Spacer(Modifier.height(8.dp))
                    }
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 14.dp, end = 14.dp)
                            .height(1.dp)
                            .background(palette.line),
                    )
                }
                MeRow(
                    icon = Icons.Rounded.Key,
                    title = "动码令",
                    subtitle = when {
                        bound -> "已绑定 · 30 秒动态验证码"
                        required -> "未绑定 · 管理员已要求绑定"
                        else -> "未绑定 · 点击完成绑定"
                    },
                    iconColor = palette.primary,
                    iconBg = palette.primarySoft,
                    showChevron = true,
                    trailing = {
                        Tag(
                            if (bound) "已开启" else "未绑定",
                            if (bound) palette.greenSoft else palette.amberSoft,
                            if (bound) palette.green else palette.amber,
                        )
                    },
                    onClick = {
                        if (bound) controller.showNotice("动码令已绑定，登录时将校验 30 秒动态验证码")
                        else controller.navigate("bind-totp")
                    },
                )
                MeRow(
                    icon = Icons.Rounded.Fingerprint,
                    title = "生物识别登录",
                    subtitle = "指纹 / 面容快速解锁",
                    showDivider = false,
                    trailing = {
                        MeSwitch(biometric) { on ->
                            if (on) controller.showNotice("生物识别登录暂未开放，敬请期待")
                            biometric = false
                        }
                    },
                )
            }
            SectionLabel("登录设备")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Smartphone,
                    title = "当前设备 · Android 客户端",
                    subtitle = "IM-Chat Android v${BuildConfig.VERSION_NAME}",
                    iconColor = palette.primary,
                    iconBg = palette.primarySoft,
                    showDivider = false,
                    trailing = { Tag("当前", palette.greenSoft, palette.green) },
                )
            }
            Spacer(Modifier.height(16.dp))
            DangerButton("退出登录", onClick = { controller.logout() }, icon = Icons.Rounded.Logout)
        }
    }
}

@Composable
fun NotificationSettingsScreen(controller: AppController) {
    val palette = LocalPalette.current
    var loading by remember { mutableStateOf(true) }
    var categories by remember { mutableStateOf(setOf("system", "chat", "announcement", "task", "meeting", "mail", "todo")) }
    var quietEnabled by remember { mutableStateOf(false) }
    var quietStart by remember { mutableStateOf("22:00") }
    var quietEnd by remember { mutableStateOf("08:00") }
    var sound by remember { mutableStateOf(true) }
    var vibrate by remember { mutableStateOf(true) }
    var mentionAlert by remember { mutableStateOf(true) }
    var showQuietEdit by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) {
        controller.loadNotifyPrefs()
        delay(600)
        loading = false
    }
    LaunchedEffect(controller.notifyPrefs.toString()) {
        val prefs = controller.notifyPrefs
        if (prefs.length() > 0) {
            loading = false
            val cats = prefs.optJSONObject("categories")
            if (cats != null) {
                val enabled = mutableSetOf<String>()
                listOf("system", "chat", "announcement", "task", "meeting", "mail", "todo").forEach { key ->
                    if (cats.optBoolean(key, true)) enabled.add(key)
                }
                categories = enabled
            }
            prefs.optJSONObject("quiet_hours")?.let { qh ->
                quietEnabled = qh.optBoolean("enabled", false)
                quietStart = qh.optString("start", "22:00")
                quietEnd = qh.optString("end", "08:00")
            }
            sound = prefs.optBoolean("sound", true)
            vibrate = prefs.optBoolean("vibrate", true)
            mentionAlert = prefs.optBoolean("mention_alert", true)
        }
    }

    val quietRange = if (quietEnd <= quietStart) "$quietStart - 次日 $quietEnd" else "$quietStart - $quietEnd"

    ScreenShell(title = "通知设置", onBack = { controller.back() }) {
        if (loading) {
            LoadingView()
        } else {
            Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 20.dp)) {
                SectionLabel("消息通知", top = 6.dp)
                SectionCard(padding = 0.dp) {
                    MeRow(
                        icon = Icons.Rounded.ChatBubbleOutline,
                        title = "新消息通知",
                        subtitle = "接收单聊与群聊消息提醒",
                        trailing = {
                            MeSwitch(categories.contains("chat")) { on ->
                                categories = if (on) categories + "chat" else categories - "chat"
                            }
                        },
                    )
                    MeRow(
                        icon = Icons.Rounded.AlternateEmail,
                        title = "@我时强提醒",
                        subtitle = "群聊中被 @ 时单独提醒",
                        trailing = { MeSwitch(mentionAlert) { mentionAlert = it } },
                    )
                    MeRow(
                        icon = Icons.Rounded.Email,
                        title = "邮件通知",
                        subtitle = "新邮件到达时提醒",
                        trailing = {
                            MeSwitch(categories.contains("mail")) { on ->
                                categories = if (on) categories + "mail" else categories - "mail"
                            }
                        },
                    )
                    MeRow(
                        icon = Icons.Rounded.Videocam,
                        title = "会议提醒",
                        subtitle = "会议开始前 15 分钟提醒",
                        trailing = {
                            MeSwitch(categories.contains("meeting")) { on ->
                                categories = if (on) categories + "meeting" else categories - "meeting"
                            }
                        },
                    )
                    MeRow(
                        icon = Icons.Rounded.TaskAlt,
                        title = "待办提醒",
                        subtitle = "待办到期前提醒",
                        trailing = {
                            MeSwitch(categories.contains("todo")) { on ->
                                categories = if (on) categories + "todo" else categories - "todo"
                            }
                        },
                    )
                    MeRow(
                        icon = Icons.Rounded.Campaign,
                        title = "系统公告",
                        subtitle = "重要公告与制度通知",
                        trailing = {
                            MeSwitch(categories.contains("announcement")) { on ->
                                categories = if (on) categories + "announcement" else categories - "announcement"
                            }
                        },
                    )
                    MeRow(
                        icon = Icons.Rounded.NotificationsNone,
                        title = "系统通知",
                        subtitle = "系统消息与账号提醒",
                        trailing = {
                            MeSwitch(categories.contains("system")) { on ->
                                categories = if (on) categories + "system" else categories - "system"
                            }
                        },
                    )
                    MeRow(
                        icon = Icons.Rounded.Assignment,
                        title = "任务提醒",
                        subtitle = "任务指派与进度变更",
                        showDivider = false,
                        trailing = {
                            MeSwitch(categories.contains("task")) { on ->
                                categories = if (on) categories + "task" else categories - "task"
                            }
                        },
                    )
                }
                SectionLabel("免打扰")
                SectionCard(padding = 0.dp) {
                    MeRow(
                        icon = Icons.Rounded.Bedtime,
                        title = "开启免打扰",
                        subtitle = quietRange,
                        trailing = { MeSwitch(quietEnabled) { quietEnabled = it } },
                    )
                    MeRow(
                        icon = Icons.Rounded.Schedule,
                        title = "免打扰时段",
                        subtitle = "$quietStart - $quietEnd",
                        showChevron = true,
                        showDivider = !showQuietEdit,
                        onClick = { showQuietEdit = !showQuietEdit },
                    )
                    if (showQuietEdit) {
                        Column(modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 8.dp)) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                AppTextField(value = quietStart, onValueChange = { quietStart = it }, placeholder = "开始 HH:mm", modifier = Modifier.weight(1f))
                                AppTextField(value = quietEnd, onValueChange = { quietEnd = it }, placeholder = "结束 HH:mm", modifier = Modifier.weight(1f))
                            }
                            Spacer(Modifier.height(6.dp))
                            Text("免打扰期间仅紧急公告穿透提醒", fontSize = 11.sp, color = palette.muted)
                        }
                    }
                }
                SectionLabel("提醒方式")
                SectionCard(padding = 0.dp) {
                    MeRow(
                        icon = Icons.Rounded.VolumeUp,
                        title = "声音提醒",
                        subtitle = "跟随系统提示音",
                        trailing = { MeSwitch(sound) { sound = it } },
                    )
                    MeRow(
                        icon = Icons.Rounded.Vibration,
                        title = "振动提醒",
                        subtitle = "收到消息时振动",
                        showDivider = false,
                        trailing = { MeSwitch(vibrate) { vibrate = it } },
                    )
                }
                Spacer(Modifier.height(16.dp))
                PrimaryButton(
                    text = "保存通知设置",
                    onClick = {
                        val prefsObj = JSONObject(controller.notifyPrefs.toString())
                        val cats = prefsObj.optJSONObject("categories")?.let { JSONObject(it.toString()) } ?: JSONObject()
                        listOf("system", "chat", "announcement", "task", "meeting", "mail", "todo").forEach { key ->
                            cats.put(key, categories.contains(key))
                        }
                        prefsObj.put("categories", cats)
                        prefsObj.put("quiet_hours", JSONObject().apply {
                            put("enabled", quietEnabled)
                            put("start", quietStart.trim())
                            put("end", quietEnd.trim())
                        })
                        prefsObj.put("sound", sound)
                        prefsObj.put("vibrate", vibrate)
                        prefsObj.put("mention_alert", mentionAlert)
                        if (!prefsObj.has("desktop")) prefsObj.put("desktop", true)
                        controller.saveNotifyPrefs(prefsObj)
                    },
                )
            }
        }
    }
}

@Composable
fun SettingsScreen(controller: AppController) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    var showLanguageDialog by remember { mutableStateOf(false) }
    var wifiOnly by remember { mutableStateOf(true) }
    var cacheBytes by remember { mutableStateOf(cacheDirSize(context)) }
    val themeLabel = when (controller.themeMode) {
        "dark" -> tr("深色")
        "system" -> tr("跟随系统")
        else -> tr("浅色")
    }

    LaunchedEffect(Unit) { controller.loadEmojiEffectPref() }
    ScreenShell(title = "通用设置", onBack = { controller.back() }) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 20.dp)) {
            SectionLabel("外观", top = 6.dp)
            SectionCard {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("主题模式", fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text, modifier = Modifier.weight(1f))
                    Text("当前：$themeLabel", fontSize = 11.sp, color = palette.muted)
                }
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .background(palette.bg)
                        .padding(3.dp),
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    listOf("light" to "浅色", "dark" to "深色", "system" to "跟随系统").forEach { (id, label) ->
                        val selected = controller.themeMode == id
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(32.dp)
                                .clip(RoundedCornerShape(9.dp))
                                .background(if (selected) palette.card else Color.Transparent)
                                .clickable { controller.setTheme(id) },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                label,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = if (selected) palette.text else palette.muted,
                            )
                        }
                    }
                }
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 12.dp)
                        .height(1.dp)
                        .background(palette.line),
                )
                FontSizeSection(controller)
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 12.dp)
                        .height(1.dp)
                        .background(palette.line),
                )
                MeRow(
                    icon = Icons.Rounded.AutoAwesome,
                    title = "表情特效",
                    subtitle = "发送或接收动态表情时播放动画特效",
                    showDivider = false,
                    trailing = {
                        MeSwitch(controller.emojiEffectEnabled) { controller.updateEmojiEffectEnabled(it) }
                    },
                )
            }
            SectionLabel("语言与地区")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Language,
                    title = "语言",
                    subtitle = if (controller.language == "en-US") "English" else "简体中文",
                    showChevron = true,
                    onClick = { showLanguageDialog = true },
                )
                MeRow(
                    icon = Icons.Rounded.Schedule,
                    title = "时间格式",
                    subtitle = "24 小时制",
                    showChevron = true,
                    showDivider = false,
                    onClick = { controller.showNotice("当前固定为 24 小时制") },
                )
            }
            SectionLabel("存储")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Folder,
                    title = "清理缓存",
                    subtitle = "图片、视频与临时文件",
                    showChevron = true,
                    trailing = { Text(formatSize(cacheBytes), fontSize = 11.sp, color = palette.muted) },
                    onClick = {
                        if (cacheBytes > 0) {
                            runCatching { context.cacheDir?.listFiles()?.forEach { it.deleteRecursively() } }
                            cacheBytes = 0
                            controller.showNotice("缓存已清理")
                        } else {
                            controller.showNotice("暂无可清理的缓存")
                        }
                    },
                )
                MeRow(
                    icon = Icons.Rounded.Download,
                    title = "文件下载位置",
                    subtitle = "仅 Wi-Fi 下自动下载",
                    showDivider = false,
                    trailing = { MeSwitch(wifiOnly) { wifiOnly = it } },
                )
            }
            SectionLabel("关于")
            SectionCard(padding = 0.dp) {
                MeRow(
                    icon = Icons.Rounded.Settings,
                    title = "服务器地址",
                    subtitle = controller.serverUrl,
                    showChevron = true,
                    onClick = { controller.navigate("server") },
                )
                MeRow(
                    icon = Icons.Rounded.SystemUpdate,
                    title = "版本与更新",
                    subtitle = "当前版本 ${BuildConfig.VERSION_NAME}",
                    showChevron = true,
                    trailing = { Tag("已是最新", palette.greenSoft, palette.green) },
                    onClick = { controller.showNotice("当前已是最新版本 ${BuildConfig.VERSION_NAME}") },
                )
                MeRow(
                    icon = Icons.Rounded.PrivacyTip,
                    title = "隐私与权限",
                    subtitle = "相机、存储、麦克风权限管理",
                    showChevron = true,
                    showDivider = false,
                    onClick = { controller.showNotice("请在系统设置中管理应用权限") },
                )
            }
            Spacer(Modifier.height(16.dp))
            DangerButton("退出登录", onClick = { controller.logout() }, icon = Icons.Rounded.Logout)
            Spacer(Modifier.height(12.dp))
            Text(
                "IM-Chat Android v${BuildConfig.VERSION_NAME}",
                fontSize = 11.sp,
                color = palette.muted,
                modifier = Modifier.fillMaxWidth(),
                textAlign = TextAlign.Center,
            )
        }
    }
    if (showLanguageDialog) {
        LanguagePickerDialog(controller) { showLanguageDialog = false }
    }
}

private fun cacheDirSize(context: Context): Long {
    val dir = context.cacheDir ?: return 0L
    return runCatching {
        dir.walkTopDown().filter { it.isFile }.sumOf { it.length() }
    }.getOrDefault(0L)
}

@Composable
private fun SectionLabel(text: String, top: Dp = 16.dp) {
    val palette = LocalPalette.current
    Text(
        text,
        fontSize = 11.5.sp,
        fontWeight = FontWeight.SemiBold,
        color = palette.sub,
        modifier = Modifier.padding(start = 4.dp, top = top, bottom = 6.dp),
    )
}

@Composable
private fun GradientCard(
    colors: List<Color>,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(Brush.linearGradient(colors))
            .padding(14.dp),
        content = content,
    )
}

@Composable
private fun Tag(
    text: String,
    bg: Color,
    fg: Color,
    dot: Color? = null,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(6.dp))
            .background(bg)
            .padding(horizontal = 7.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (dot != null) {
            Box(modifier = Modifier.size(6.dp).clip(CircleShape).background(dot))
            Spacer(Modifier.width(4.dp))
        }
        Text(text, fontSize = 10.sp, fontWeight = FontWeight.SemiBold, color = fg)
    }
}

@Composable
private fun StatItem(value: String, label: String, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Column(
        modifier = Modifier
            .clip(RoundedCornerShape(10.dp))
            .clickable { onClick() }
            .padding(horizontal = 18.dp, vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(value, fontSize = 18.sp, fontWeight = FontWeight.Bold, color = palette.text)
        Spacer(Modifier.height(2.dp))
        Text(label, fontSize = 10.5.sp, color = palette.muted)
    }
}

@Composable
private fun MeRow(
    icon: ImageVector,
    title: String,
    subtitle: String = "",
    onClick: (() -> Unit)? = null,
    showChevron: Boolean = false,
    showDivider: Boolean = true,
    iconColor: Color? = null,
    iconBg: Color? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .then(if (onClick != null) Modifier.clickable { onClick?.invoke() } else Modifier)
                .padding(horizontal = 14.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(34.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(iconBg ?: palette.cardAlt),
                contentAlignment = Alignment.Center,
            ) {
                Icon(icon, contentDescription = null, tint = iconColor ?: palette.sub, modifier = Modifier.size(18.dp))
            }
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    title,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle.isNotBlank()) {
                    Spacer(Modifier.height(2.dp))
                    Text(
                        subtitle,
                        fontSize = 11.sp,
                        color = palette.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (trailing != null) {
                Spacer(Modifier.width(8.dp))
                trailing()
            }
            if (showChevron) {
                Spacer(Modifier.width(4.dp))
                Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(18.dp))
            }
        }
        if (showDivider) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 59.dp, end = 14.dp)
                    .height(1.dp)
                    .background(palette.line),
            )
        }
    }
}

@Composable
private fun KvRow(
    label: String,
    value: String,
    valueColor: Color? = null,
    showDivider: Boolean = true,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(label, fontSize = 12.5.sp, color = palette.muted, modifier = Modifier.width(72.dp))
            Text(
                value,
                fontSize = 12.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = valueColor ?: palette.text,
                textAlign = TextAlign.End,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
        }
        if (showDivider) {
            Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.line))
        }
    }
}

@Composable
private fun MeSwitch(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    val palette = LocalPalette.current
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        colors = SwitchDefaults.colors(
            checkedThumbColor = Color.White,
            checkedTrackColor = palette.primary,
            uncheckedThumbColor = Color.White,
            uncheckedTrackColor = palette.muted.copy(alpha = 0.45f),
            uncheckedBorderColor = Color.Transparent,
        ),
    )
}

@Composable
private fun DangerButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
) {
    val palette = LocalPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(44.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(palette.redSoft)
            .clickable { onClick() },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, tint = palette.red, modifier = Modifier.size(18.dp))
            Spacer(Modifier.width(6.dp))
        }
        Text(text, fontSize = 13.5.sp, fontWeight = FontWeight.Bold, color = palette.red)
    }
}

@Composable
private fun OutlineButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
) {
    val palette = LocalPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(44.dp)
            .clip(RoundedCornerShape(14.dp))
            .border(1.dp, palette.line, RoundedCornerShape(14.dp))
            .clickable { onClick() },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, tint = palette.sub, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
        }
        Text(text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
    }
}

@Composable
private fun SaveChip(text: String, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .padding(end = 6.dp)
            .height(34.dp)
            .clip(RoundedCornerShape(11.dp))
            .background(palette.primary)
            .clickable { onClick() }
            .padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = Color.White)
    }
}

@Composable
private fun FontSizeSection(controller: AppController) {
    val palette = LocalPalette.current
    fun toSlider(scale: Float): Float = (((scale - 1.0f) / 0.5f) + 0.5f).coerceIn(0f, 1f)
    var value by remember { mutableStateOf(toSlider(controller.fontScale)) }
    LaunchedEffect(controller.fontScale) {
        val target = toSlider(controller.fontScale)
        if (kotlin.math.abs(target - value) > 0.001f) value = target
    }
    val label = when {
        value < 0.4f -> "小"
        value <= 0.6f -> "标准"
        else -> "大"
    }
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("字体大小", fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text, modifier = Modifier.weight(1f))
            Text(label, fontSize = 11.sp, color = palette.muted)
        }
        Spacer(Modifier.height(12.dp))
        Slider(
            value = value,
            onValueChange = { value = it },
            onValueChangeFinished = { controller.updateFontScale(1.0f + (value - 0.5f) * 0.5f) },
            valueRange = 0f..1f,
            modifier = Modifier
                .fillMaxWidth()
                .height(32.dp),
            colors = SliderDefaults.colors(
                thumbColor = palette.primary,
                activeTrackColor = palette.primary,
                inactiveTrackColor = palette.cardAlt,
            ),
        )
        Spacer(Modifier.height(4.dp))
    }
}
