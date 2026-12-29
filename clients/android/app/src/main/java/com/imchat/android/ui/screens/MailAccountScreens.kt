package com.imchat.android.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.KeyboardArrowUp
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.imchat.android.data.AppController
import com.imchat.android.data.MailAccount
import com.imchat.android.data.MailAccountInput
import com.imchat.android.data.MailTestResult
import com.imchat.android.ui.AppTextField
import com.imchat.android.ui.ErrorRetry
import com.imchat.android.ui.LoadingView
import com.imchat.android.ui.LocalPalette
import com.imchat.android.ui.PrimaryButton
import com.imchat.android.ui.ScreenShell
import com.imchat.android.ui.SecondaryButton
import com.imchat.android.ui.SectionCard
import com.imchat.android.ui.Text
import com.imchat.android.ui.tr
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private data class MailFormNotice(val ok: Boolean, val text: String)

private fun serverPreset(email: String): Pair<String, String>? {
    val domain = email.substringAfter('@', "").trim().lowercase()
    return when (domain) {
        "qq.com" -> "imap.qq.com" to "smtp.qq.com"
        "163.com" -> "imap.163.com" to "smtp.163.com"
        "126.com" -> "imap.126.com" to "smtp.126.com"
        "gmail.com" -> "imap.gmail.com" to "smtp.gmail.com"
        "outlook.com", "hotmail.com" -> "outlook.office365.com" to "smtp.office365.com"
        else -> null
    }
}

private fun parsePort(text: String, fallback: Int): Int =
    text.trim().toIntOrNull()?.takeIf { it in 1..65535 } ?: fallback

private fun mailTestKindLabel(kind: String): String = when (kind) {
    "auth" -> "账号或密码/授权码错误"
    "dns" -> "服务器地址无法解析"
    "port" -> "无法连接服务器（端口或地址不正确）"
    "tls" -> "TLS/SSL 握手失败（端口与加密方式不匹配）"
    "timeout" -> "连接超时"
    else -> "连接失败"
}

private fun mailTestMessage(result: MailTestResult): String {
    val label = tr(mailTestKindLabel(result.kind))
    return if (result.error.isBlank()) label else "$label - ${result.error}"
}

@Composable
private fun MailFieldLabel(text: String) {
    Text(text, fontSize = 11.5.sp, color = LocalPalette.current.muted, fontWeight = FontWeight.Medium)
}

@Composable
private fun MailNoticeBox(notice: MailFormNotice) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .background(if (notice.ok) palette.greenSoft else palette.redSoft)
            .padding(horizontal = 12.dp, vertical = 10.dp),
    ) {
        Text(
            notice.text,
            fontSize = 12.sp,
            color = if (notice.ok) palette.green else palette.red,
        )
    }
}

@Composable
private fun MailHeroCard(title: String, description: String) {
    val palette = LocalPalette.current
    SectionCard {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                modifier = Modifier
                    .size(42.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(palette.primarySoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Email, contentDescription = null, tint = palette.primary, modifier = Modifier.size(22.dp))
            }
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(title, fontSize = 15.sp, fontWeight = FontWeight.Bold, color = palette.text)
                Spacer(Modifier.height(3.dp))
                Text(description, fontSize = 11.5.sp, color = palette.muted)
            }
        }
    }
}

@Composable
fun MailLoginScreen(controller: AppController, onBound: (() -> Unit)? = null) {
    val scope = rememberCoroutineScope()
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var imapHost by remember { mutableStateOf("") }
    var imapPort by remember { mutableStateOf("993") }
    var smtpHost by remember { mutableStateOf("") }
    var smtpPort by remember { mutableStateOf("465") }
    var advanced by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<MailFormNotice?>(null) }

    fun changeEmail(value: String) {
        val previous = serverPreset(email)
        val preset = serverPreset(value)
        email = value
        if (preset != null) {
            if (imapHost.isBlank() || imapHost == previous?.first) imapHost = preset.first
            if (smtpHost.isBlank() || smtpHost == previous?.second) smtpHost = preset.second
        }
    }

    fun submit() {
        if (busy) return
        val trimmedEmail = email.trim()
        if (trimmedEmail.isBlank() || password.isBlank()) {
            notice = MailFormNotice(false, "请填写邮箱地址与密码/授权码")
            return
        }
        if (imapHost.isBlank() || smtpHost.isBlank()) {
            advanced = true
            notice = MailFormNotice(false, "请展开“服务器设置”，填写 IMAP / SMTP 服务器地址")
            return
        }
        val input = MailAccountInput(
            email = trimmedEmail,
            password = password,
            username = username.trim(),
            imapHost = imapHost.trim(),
            imapPort = parsePort(imapPort, 993),
            smtpHost = smtpHost.trim(),
            smtpPort = parsePort(smtpPort, 465),
        )
        busy = true
        notice = null
        scope.launch {
            try {
                val result = withContext(Dispatchers.IO) { controller.repo.testMailAccount(input) }
                if (!result.ok) {
                    notice = MailFormNotice(false, mailTestMessage(result))
                } else {
                    val saved = withContext(Dispatchers.IO) { controller.repo.saveMailAccount(input) }
                    controller.applyMailAccount(saved)
                    notice = MailFormNotice(true, "已保存，邮箱页即可收发真实邮件")
                    if (onBound != null) onBound() else controller.back()
                }
            } catch (e: Exception) {
                notice = MailFormNotice(false, e.message ?: "邮箱登录失败")
            } finally {
                busy = false
            }
        }
    }

    ScreenShell(
        title = "登录邮箱",
        subtitle = "IMAP / SMTP 代理",
        onBack = { controller.back() },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(top = 6.dp, bottom = 24.dp)) {
            MailHeroCard(
                title = "登录你的邮箱",
                description = "imchat 仅代理 IMAP/SMTP，不部署邮件服务器。账号凭据加密保存，邮件正文与附件不落库。",
            )
            Spacer(Modifier.height(12.dp))
            SectionCard {
                MailFieldLabel("邮箱地址")
                Spacer(Modifier.height(6.dp))
                AppTextField(
                    value = email,
                    onValueChange = { changeEmail(it) },
                    placeholder = "you@example.com",
                    keyboardType = KeyboardType.Email,
                )
                Spacer(Modifier.height(10.dp))
                MailFieldLabel("密码 / 授权码")
                Spacer(Modifier.height(6.dp))
                AppTextField(
                    value = password,
                    onValueChange = { password = it },
                    placeholder = "QQ 邮箱请填写授权码",
                    password = true,
                )
                Spacer(Modifier.height(6.dp))
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { advanced = !advanced }
                        .padding(vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(
                        Icons.Rounded.Settings,
                        contentDescription = null,
                        tint = LocalPalette.current.primary,
                        modifier = Modifier.size(16.dp),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        if (advanced) "收起服务器设置" else "服务器设置（IMAP / SMTP）",
                        fontSize = 12.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = LocalPalette.current.primary,
                        modifier = Modifier.weight(1f),
                    )
                    Icon(
                        if (advanced) Icons.Rounded.KeyboardArrowUp else Icons.Rounded.KeyboardArrowDown,
                        contentDescription = null,
                        tint = LocalPalette.current.muted,
                        modifier = Modifier.size(20.dp),
                    )
                }
                if (advanced) {
                    MailFieldLabel("登录账号（选填）")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = username,
                        onValueChange = { username = it },
                        placeholder = "默认同邮箱地址",
                    )
                    Spacer(Modifier.height(10.dp))
                    MailFieldLabel("IMAP 服务器")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = imapHost,
                        onValueChange = { imapHost = it },
                        placeholder = "imap.qq.com",
                    )
                    Spacer(Modifier.height(10.dp))
                    MailFieldLabel("SMTP 服务器")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = smtpHost,
                        onValueChange = { smtpHost = it },
                        placeholder = "smtp.qq.com",
                    )
                    Spacer(Modifier.height(10.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Column(modifier = Modifier.weight(1f)) {
                            MailFieldLabel("IMAP 端口")
                            Spacer(Modifier.height(6.dp))
                            AppTextField(
                                value = imapPort,
                                onValueChange = { imapPort = it },
                                placeholder = "993",
                                keyboardType = KeyboardType.Number,
                            )
                        }
                        Column(modifier = Modifier.weight(1f)) {
                            MailFieldLabel("SMTP 端口（465 / 587）")
                            Spacer(Modifier.height(6.dp))
                            AppTextField(
                                value = smtpPort,
                                onValueChange = { smtpPort = it },
                                placeholder = "465",
                                keyboardType = KeyboardType.Number,
                            )
                        }
                    }
                }
                notice?.let {
                    Spacer(Modifier.height(10.dp))
                    MailNoticeBox(it)
                }
                Spacer(Modifier.height(12.dp))
                PrimaryButton(
                    text = "登录邮箱",
                    onClick = { submit() },
                    enabled = !busy,
                    loading = busy,
                )
                Spacer(Modifier.height(8.dp))
                SecondaryButton(
                    text = "配置邮件服务",
                    onClick = { controller.navigate("mail-account") },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
fun MailAccountScreen(controller: AppController) {
    val palette = LocalPalette.current
    val scope = rememberCoroutineScope()
    var email by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var imapHost by remember { mutableStateOf("") }
    var imapPort by remember { mutableStateOf("993") }
    var smtpHost by remember { mutableStateOf("") }
    var smtpPort by remember { mutableStateOf("465") }
    var initialized by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf<String?>(null) }
    var notice by remember { mutableStateOf<MailFormNotice?>(null) }
    var showUnbindConfirm by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) { controller.loadMailAccount() }
    val account = controller.mailAccount
    LaunchedEffect(account) {
        val current = account
        if (current != null && !initialized) {
            if (current.configured) {
                email = current.email
                username = current.username
                imapHost = current.imapHost
                imapPort = current.imapPort.toString()
                smtpHost = current.smtpHost
                smtpPort = current.smtpPort.toString()
            }
            initialized = true
        }
    }

    fun changeEmail(value: String) {
        val previous = serverPreset(email)
        val preset = serverPreset(value)
        email = value
        if (preset != null) {
            if (imapHost.isBlank() || imapHost == previous?.first) imapHost = preset.first
            if (smtpHost.isBlank() || smtpHost == previous?.second) smtpHost = preset.second
        }
    }

    fun buildInput(): MailAccountInput = MailAccountInput(
        email = email.trim(),
        password = password,
        username = username.trim(),
        imapHost = imapHost.trim(),
        imapPort = parsePort(imapPort, 993),
        smtpHost = smtpHost.trim(),
        smtpPort = parsePort(smtpPort, 465),
    )

    fun validate(input: MailAccountInput): String? = when {
        input.email.isBlank() || input.imapHost.isBlank() || input.smtpHost.isBlank() ->
            "请填写邮箱地址与 IMAP / SMTP 服务器地址"
        input.password.isBlank() && account?.passwordSet != true ->
            "首次绑定请填写邮箱密码或授权码"
        else -> null
    }

    fun testConnection() {
        if (busy != null) return
        val input = buildInput()
        val error = validate(input)
        if (error != null) {
            notice = MailFormNotice(false, error)
            return
        }
        busy = "test"
        notice = null
        scope.launch {
            try {
                val result = withContext(Dispatchers.IO) { controller.repo.testMailAccount(input) }
                notice = if (result.ok) {
                    MailFormNotice(true, "连接成功：IMAP 登录与 SMTP 连接均正常")
                } else {
                    MailFormNotice(false, mailTestMessage(result))
                }
            } catch (e: Exception) {
                notice = MailFormNotice(false, e.message ?: "连接测试失败")
            } finally {
                busy = null
            }
        }
    }

    fun save() {
        if (busy != null) return
        val input = buildInput()
        val error = validate(input)
        if (error != null) {
            notice = MailFormNotice(false, error)
            return
        }
        busy = "save"
        notice = null
        scope.launch {
            try {
                val saved = withContext(Dispatchers.IO) { controller.repo.saveMailAccount(input) }
                controller.applyMailAccount(saved)
                password = ""
                notice = MailFormNotice(true, "已保存，邮箱页即可收发真实邮件")
            } catch (e: Exception) {
                notice = MailFormNotice(false, e.message ?: "保存失败")
            } finally {
                busy = null
            }
        }
    }

    fun unbind() {
        if (busy != null || account?.configured != true) return
        busy = "unbind"
        notice = null
        scope.launch {
            try {
                withContext(Dispatchers.IO) { controller.repo.deleteMailAccount() }
                controller.applyMailAccount(MailAccount())
                email = ""
                password = ""
                username = ""
                imapHost = ""
                imapPort = "993"
                smtpHost = ""
                smtpPort = "465"
                initialized = true
                notice = MailFormNotice(true, "已解绑邮箱账号")
            } catch (e: Exception) {
                notice = MailFormNotice(false, e.message ?: "解绑失败")
            } finally {
                busy = null
            }
        }
    }

    ScreenShell(
        title = "配置邮件服务",
        subtitle = "IMAP / SMTP 邮箱账号",
        onBack = { controller.back() },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(top = 6.dp, bottom = 24.dp)) {
            if (controller.mailAccountLoading && account == null) {
                LoadingView()
            } else if (account == null && !controller.mailAccountError.isNullOrBlank()) {
                ErrorRetry(controller.mailAccountError ?: "邮箱配置加载失败") { controller.loadMailAccount() }
            } else {
                SectionCard {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Box(
                            modifier = Modifier
                                .size(42.dp)
                                .clip(RoundedCornerShape(14.dp))
                                .background(if (account?.configured == true) palette.greenSoft else palette.amberSoft),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                Icons.Rounded.Email,
                                contentDescription = null,
                                tint = if (account?.configured == true) palette.green else palette.amber,
                                modifier = Modifier.size(22.dp),
                            )
                        }
                        Spacer(Modifier.width(11.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                if (account?.configured == true) "已绑定：${account?.email.orEmpty()}" else "未绑定",
                                fontSize = 14.sp,
                                fontWeight = FontWeight.Bold,
                                color = palette.text,
                            )
                            Spacer(Modifier.height(3.dp))
                            Text(
                                if (account?.configured == true) {
                                    "${account?.imapHost.orEmpty()} · ${account?.smtpHost.orEmpty()}"
                                } else {
                                    "配置 IMAP/SMTP 邮箱账号"
                                },
                                fontSize = 11.5.sp,
                                color = palette.muted,
                            )
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                SectionCard {
                    Text(
                        "imchat 不部署邮件服务器：填写你自己的邮箱账号与 IMAP/SMTP 地址即可收发。密码/授权码加密保存，邮件正文与附件不落库。QQ 邮箱请使用授权码。",
                        fontSize = 11.5.sp,
                        color = palette.muted,
                    )
                    Spacer(Modifier.height(12.dp))
                    MailFieldLabel("邮箱地址")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = email,
                        onValueChange = { changeEmail(it) },
                        placeholder = "you@example.com",
                        keyboardType = KeyboardType.Email,
                    )
                    Spacer(Modifier.height(10.dp))
                    MailFieldLabel("密码 / 授权码")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = password,
                        onValueChange = { password = it },
                        placeholder = if (account?.passwordSet == true) "留空表示不修改" else "请输入邮箱密码或授权码",
                        password = true,
                    )
                    Spacer(Modifier.height(10.dp))
                    MailFieldLabel("登录账号（选填）")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = username,
                        onValueChange = { username = it },
                        placeholder = "默认同邮箱地址",
                    )
                    Spacer(Modifier.height(10.dp))
                    MailFieldLabel("IMAP 服务器")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = imapHost,
                        onValueChange = { imapHost = it },
                        placeholder = "imap.qq.com",
                    )
                    Spacer(Modifier.height(10.dp))
                    MailFieldLabel("SMTP 服务器")
                    Spacer(Modifier.height(6.dp))
                    AppTextField(
                        value = smtpHost,
                        onValueChange = { smtpHost = it },
                        placeholder = "smtp.qq.com",
                    )
                    Spacer(Modifier.height(10.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Column(modifier = Modifier.weight(1f)) {
                            MailFieldLabel("IMAP 端口")
                            Spacer(Modifier.height(6.dp))
                            AppTextField(
                                value = imapPort,
                                onValueChange = { imapPort = it },
                                placeholder = "993",
                                keyboardType = KeyboardType.Number,
                            )
                        }
                        Column(modifier = Modifier.weight(1f)) {
                            MailFieldLabel("SMTP 端口（465 / 587）")
                            Spacer(Modifier.height(6.dp))
                            AppTextField(
                                value = smtpPort,
                                onValueChange = { smtpPort = it },
                                placeholder = "465",
                                keyboardType = KeyboardType.Number,
                            )
                        }
                    }
                    notice?.let {
                        Spacer(Modifier.height(12.dp))
                        MailNoticeBox(it)
                    }
                    Spacer(Modifier.height(12.dp))
                    PrimaryButton(
                        text = "保存",
                        onClick = { save() },
                        enabled = busy == null,
                        loading = busy == "save",
                    )
                    Spacer(Modifier.height(8.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        SecondaryButton(
                            text = if (busy == "test") "测试中…" else "测试连接",
                            onClick = { testConnection() },
                            modifier = Modifier.weight(1f),
                        )
                        if (account?.configured == true) {
                            SecondaryButton(
                                text = if (busy == "unbind") "解绑中…" else "解绑",
                                onClick = { if (busy == null) showUnbindConfirm = true },
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
        }
    }

    if (showUnbindConfirm) {
        AlertDialog(
            onDismissRequest = { if (busy != "unbind") showUnbindConfirm = false },
            title = { Text("解绑邮箱") },
            text = { Text("解绑邮箱 ${account?.email.orEmpty()}？解绑后邮件页将无法收发，直到重新登录。") },
            confirmButton = {
                TextButton(
                    onClick = {
                        showUnbindConfirm = false
                        unbind()
                    },
                ) {
                    Text("解绑", color = palette.red)
                }
            },
            dismissButton = {
                TextButton(onClick = { showUnbindConfirm = false }) {
                    Text("取消")
                }
            },
        )
    }
}
