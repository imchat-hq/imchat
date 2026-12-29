package com.imchat.android.ui.screens

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Color as AndroidColor
import android.os.Build
import android.os.PersistableBundle
import android.view.WindowManager
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Business
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.Email
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.WarningAmber
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import com.imchat.android.ui.Text
import com.imchat.android.ui.tr
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import com.imchat.android.BuildConfig
import com.imchat.android.data.ApiClient
import com.imchat.android.data.AppController
import com.imchat.android.data.ServerTestResult
import com.imchat.android.ui.AppTextField
import com.imchat.android.ui.EmptyState
import com.imchat.android.ui.LocalPalette
import com.imchat.android.ui.PrimaryButton
import com.imchat.android.ui.ScreenShell
import com.imchat.android.ui.SecondaryButton
import kotlinx.coroutines.delay

@Composable
fun SplashScreen(controller: AppController) {
    val palette = LocalPalette.current
    LaunchedEffect(Unit) { controller.bootstrap() }
    val dark = palette.text.luminance() > 0.5f
    val background = if (dark) {
        Brush.linearGradient(
            colors = listOf(palette.darkBg, palette.card, palette.darkBg),
            start = Offset.Zero,
            end = Offset(0f, 1f),
        )
    } else {
        Brush.linearGradient(
            0f to Color(0xFFEEF4FF),
            0.55f to Color(0xFFF8FBFF),
            1f to Color(0xFFEEFAF5),
            start = Offset.Zero,
            end = Offset(0f, 1f),
        )
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(background)
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        Column(
            modifier = Modifier.align(Alignment.Center),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            BrandMark(size = 84.dp, corner = 26.dp, iconSize = 38.dp)
            Spacer(Modifier.height(18.dp))
            Text(
                "IM-Chat",
                color = palette.text,
                fontSize = 22.sp,
                fontWeight = FontWeight.ExtraBold,
                letterSpacing = 0.4.sp,
            )
            Spacer(Modifier.height(3.dp))
            Text("企业通讯助手", color = palette.muted, fontSize = 12.sp)
        }
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .padding(bottom = 46.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text("正在连接企业服务…", color = palette.muted, fontSize = 11.sp)
            Spacer(Modifier.height(12.dp))
            Box(
                modifier = Modifier
                    .width(140.dp)
                    .height(4.dp)
                    .clip(RoundedCornerShape(999.dp))
                    .background(palette.primary.copy(alpha = 0.14f)),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(0.62f)
                        .height(4.dp)
                        .clip(RoundedCornerShape(999.dp))
                        .background(Brush.horizontalGradient(listOf(Color(0xFF2F6BFF), Color(0xFF10B981)))),
                )
            }
            Spacer(Modifier.height(16.dp))
            Text("v${BuildConfig.VERSION_NAME} · 企业级安全连接", color = palette.muted, fontSize = 10.sp)
        }
    }
}

@Composable
fun LoginScreen(controller: AppController) {
    val palette = LocalPalette.current
    var tab by remember { mutableStateOf("login") }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var rememberAccount by remember { mutableStateOf(true) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.bg)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp),
    ) {
        Spacer(Modifier.height(6.dp))
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 2.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                BrandMark(size = 34.dp, corner = 11.dp, iconSize = 18.dp)
                Spacer(Modifier.width(8.dp))
                Text("IM-Chat", fontSize = 14.sp, fontWeight = FontWeight.Bold, color = palette.text)
            }
            Row(
                modifier = Modifier
                    .height(30.dp)
                    .clip(RoundedCornerShape(999.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(999.dp))
                    .clickable { controller.navigate("server") }
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.Dns, contentDescription = null, tint = palette.sub, modifier = Modifier.size(15.dp))
                Spacer(Modifier.width(5.dp))
                Text("企业服务", fontSize = 11.5.sp, color = palette.sub)
                Spacer(Modifier.width(2.dp))
                Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(15.dp))
            }
        }

        Spacer(Modifier.height(34.dp))
        Text(
            "欢迎回来",
            fontSize = 25.sp,
            fontWeight = FontWeight.ExtraBold,
            color = palette.text,
            lineHeight = 31.sp,
            letterSpacing = (-0.3).sp,
        )
        Spacer(Modifier.height(7.dp))
        Text("使用企业账号登录，继续高效协作", fontSize = 12.5.sp, color = palette.muted)

        Spacer(Modifier.height(20.dp))
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(palette.line)
                .padding(3.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            SegTab("登录", selected = tab == "login", modifier = Modifier.weight(1f)) { tab = "login" }
            SegTab("注册", selected = tab == "register", modifier = Modifier.weight(1f)) { tab = "register" }
        }

        Spacer(Modifier.height(20.dp))
        if (tab == "login") {
            Column(modifier = Modifier.fillMaxWidth()) {
                FieldLabel("企业账号")
                AppTextField(
                    value = username,
                    onValueChange = { username = it },
                    placeholder = "name@example.com",
                    leadingIcon = Icons.Rounded.Person,
                )
                Spacer(Modifier.height(10.dp))
                FieldLabel("登录密码")
                AppTextField(
                    value = password,
                    onValueChange = { password = it },
                    placeholder = "请输入登录密码",
                    leadingIcon = Icons.Rounded.Lock,
                    password = true,
                )
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Row(
                        modifier = Modifier.clickable { rememberAccount = !rememberAccount },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Box(
                            modifier = Modifier
                                .size(16.dp)
                                .clip(RoundedCornerShape(5.dp))
                                .background(if (rememberAccount) palette.primary else Color.Transparent)
                                .border(
                                    1.5.dp,
                                    if (rememberAccount) palette.primary else palette.muted.copy(alpha = 0.5f),
                                    RoundedCornerShape(5.dp),
                                ),
                            contentAlignment = Alignment.Center,
                        ) {
                            if (rememberAccount) {
                                Icon(Icons.Rounded.Check, contentDescription = null, tint = Color.White, modifier = Modifier.size(12.dp))
                            }
                        }
                        Spacer(Modifier.width(6.dp))
                        Text("记住账号", fontSize = 11.sp, color = palette.muted)
                    }
                    Text(
                        "忘记密码？",
                        fontSize = 11.sp,
                        color = palette.primary,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.clickable { controller.showNotice("请联系企业管理员重置密码") },
                    )
                }
                val loginError = controller.loginError
                if (!loginError.isNullOrBlank()) {
                    Spacer(Modifier.height(12.dp))
                    ErrorCard(loginError)
                }
                Spacer(Modifier.height(14.dp))
                PrimaryButton(
                    text = "登录",
                    onClick = { controller.login(username.trim(), password) },
                    enabled = username.isNotBlank() && password.isNotBlank(),
                    loading = controller.authBusy,
                )
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("登录即表示同意 ", fontSize = 11.sp, color = palette.muted)
                    Text(
                        "服务协议",
                        fontSize = 11.sp,
                        color = palette.primary,
                        modifier = Modifier.clickable { controller.showNotice("请阅读企业服务协议") },
                    )
                    Text(" 与 ", fontSize = 11.sp, color = palette.muted)
                    Text(
                        "隐私政策",
                        fontSize = 11.sp,
                        color = palette.primary,
                        modifier = Modifier.clickable { controller.showNotice("请阅读企业隐私政策") },
                    )
                }
            }
        } else {
            RegisterContent(controller, onBackToLogin = { tab = "login" })
        }

        Spacer(Modifier.height(26.dp))
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(18.dp))
                .background(
                    Brush.linearGradient(
                        listOf(palette.primary.copy(alpha = 0.07f), palette.green.copy(alpha = 0.05f)),
                    ),
                )
                .border(1.dp, palette.line, RoundedCornerShape(18.dp))
                .padding(14.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Rounded.Shield, contentDescription = null, tint = palette.sub, modifier = Modifier.size(15.dp))
                Spacer(Modifier.width(6.dp))
                Text("企业级安全保障", fontSize = 11.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
            }
            Spacer(Modifier.height(4.dp))
            Text("TLS 加密传输 · 设备登录审计 · 动码令自动验证", fontSize = 10.5.sp, color = palette.muted)
        }
        Spacer(Modifier.height(24.dp))
    }
}

@Composable
private fun SegTab(text: String, selected: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = modifier
            .height(32.dp)
            .clip(RoundedCornerShape(9.dp))
            .background(if (selected) palette.card else Color.Transparent)
            .clickable { onClick() },
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text,
            color = if (selected) palette.text else palette.muted,
            fontSize = 12.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
        )
    }
}

@Composable
private fun BrandMark(size: Dp, corner: Dp, iconSize: Dp, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .size(size)
            .shadow(16.dp, RoundedCornerShape(corner), spotColor = Color(0x802F6BFF))
            .clip(RoundedCornerShape(corner))
            .background(
                Brush.linearGradient(
                    listOf(Color(0xFF6F8BFF), Color(0xFF2F6BFF), Color(0xFF7C3AED)),
                ),
            ),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            Icons.Rounded.ChatBubbleOutline,
            contentDescription = null,
            tint = Color.White,
            modifier = Modifier.size(iconSize),
        )
    }
}

@Composable
private fun FieldLabel(text: String) {
    val palette = LocalPalette.current
    Text(
        text,
        color = palette.sub,
        fontSize = 11.5.sp,
        fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(start = 2.dp, bottom = 6.dp),
    )
}

@Composable
private fun TagChip(
    text: String,
    bg: Color,
    fg: Color,
    icon: ImageVector? = null,
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
) {
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(6.dp))
            .background(bg)
            .then(if (onClick != null) Modifier.clickable { onClick() } else Modifier)
            .padding(horizontal = 7.dp, vertical = 3.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (icon != null) {
            Icon(icon, contentDescription = null, tint = fg, modifier = Modifier.size(12.dp))
            Spacer(Modifier.width(3.dp))
        }
        Text(text, color = fg, fontSize = 10.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun ErrorCard(text: String, modifier: Modifier = Modifier) {
    val palette = LocalPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(palette.redSoft)
            .padding(14.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Icon(Icons.Rounded.WarningAmber, contentDescription = null, tint = palette.red, modifier = Modifier.size(15.dp))
        Spacer(Modifier.width(8.dp))
        Text(text, color = palette.sub, fontSize = 10.5.sp, lineHeight = 16.sp)
    }
}

@Composable
fun RegisterContent(controller: AppController, onBackToLogin: () -> Unit = {}) {
    val palette = LocalPalette.current
    var username by remember { mutableStateOf("") }
    var displayName by remember { mutableStateOf("") }
    var department by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var localError by remember { mutableStateOf<String?>(null) }

    if (!controller.publicConfig.registrationEnabled) {
        EmptyState("当前未开放自助注册，请联系管理员创建账号")
        return
    }
    Column(modifier = Modifier.fillMaxWidth()) {
        FieldLabel("姓名")
        AppTextField(
            value = displayName,
            onValueChange = { displayName = it },
            placeholder = "请输入真实姓名",
            leadingIcon = Icons.Rounded.Person,
        )
        Spacer(Modifier.height(10.dp))
        FieldLabel("企业邮箱")
        AppTextField(
            value = username,
            onValueChange = { username = it },
            placeholder = "name@example.com",
            leadingIcon = Icons.Rounded.Email,
            keyboardType = KeyboardType.Email,
        )
        Spacer(Modifier.height(10.dp))
        FieldLabel("所属部门")
        AppTextField(
            value = department,
            onValueChange = { department = it },
            placeholder = "请选择所属部门",
            leadingIcon = Icons.Rounded.Business,
            trailing = {
                Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(18.dp))
            },
        )
        Spacer(Modifier.height(10.dp))
        FieldLabel("设置密码")
        AppTextField(
            value = password,
            onValueChange = { password = it },
            placeholder = "至少 8 位，包含字母与数字",
            leadingIcon = Icons.Rounded.Lock,
            password = true,
        )
        Spacer(Modifier.height(8.dp))
        PasswordStrength(password)

        val error = localError ?: controller.registerError
        if (!error.isNullOrBlank()) {
            Spacer(Modifier.height(10.dp))
            ErrorCard(error)
        }
        val message = controller.registerMessage
        if (!message.isNullOrBlank()) {
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.greenSoft)
                    .padding(14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.Check, contentDescription = null, tint = palette.green, modifier = Modifier.size(15.dp))
                Spacer(Modifier.width(8.dp))
                Text(message, color = palette.text, fontSize = 10.5.sp, lineHeight = 16.sp)
            }
        }
        Spacer(Modifier.height(10.dp))
        PrimaryButton(
            text = "提交注册申请",
            onClick = {
                localError = when {
                    displayName.isBlank() -> "请输入真实姓名"
                    username.isBlank() -> "请输入企业邮箱"
                    password.length < 8 -> "密码至少 8 位"
                    password.none { it.isLetter() } || password.none { it.isDigit() } -> "密码需包含字母与数字"
                    else -> null
                }
                if (localError == null) {
                    controller.register(username.trim(), password, displayName.trim(), department.trim())
                }
            },
            enabled = username.isNotBlank() && password.isNotBlank() && displayName.isNotBlank(),
            loading = controller.registerBusy,
        )
        Spacer(Modifier.height(10.dp))
        Text(
            "注册申请将提交给部门管理员审核，审核期间无法登录。请确保姓名与邮箱与企业通讯录一致。",
            fontSize = 10.5.sp,
            color = palette.sub,
            lineHeight = 16.sp,
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(18.dp))
                .background(palette.amberSoft)
                .padding(14.dp),
        )
        Spacer(Modifier.height(10.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("已有账号？", fontSize = 11.sp, color = palette.muted)
            Text(
                "返回登录",
                fontSize = 11.sp,
                color = palette.primary,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clickable { onBackToLogin() },
            )
        }
    }
}

@Composable
private fun PasswordStrength(password: String) {
    val palette = LocalPalette.current
    val strength = when {
        password.isEmpty() -> 0
        password.length < 8 || password.none { it.isLetter() } || password.none { it.isDigit() } -> 1
        password.length < 12 -> 2
        else -> 3
    }
    val label = when (strength) {
        0 -> "—"
        1 -> "弱"
        2 -> "中"
        else -> "强"
    }
    val activeColor = when (strength) {
        1 -> palette.red
        2, 3 -> palette.green
        else -> palette.line
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        for (i in 0 until 3) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(3.dp)
                    .clip(RoundedCornerShape(999.dp))
                    .background(if (i < strength) activeColor else palette.line),
            )
        }
        Spacer(Modifier.width(1.dp))
        Text("强度：$label", fontSize = 10.5.sp, color = palette.muted)
    }
}

@Composable
fun RegisterScreen(controller: AppController) {
    val palette = LocalPalette.current
    ScreenShell(title = "注册", onBack = { controller.back() }) {
        Column(
            modifier = Modifier
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
        ) {
            Spacer(Modifier.height(8.dp))
            Text("创建企业账号", fontSize = 19.sp, fontWeight = FontWeight.Bold, color = palette.text)
            Spacer(Modifier.height(4.dp))
            Text("提交后需管理员审核，审核通过即可登录", fontSize = 11.sp, color = palette.muted)
            Spacer(Modifier.height(16.dp))
            RegisterContent(
                controller = controller,
                onBackToLogin = {
                    if (controller.canGoBack()) controller.back() else controller.navigate("login", replace = true)
                },
            )
        }
    }
}

@Composable
fun ServerScreen(controller: AppController) {
    val palette = LocalPalette.current
    var url by remember { mutableStateOf(controller.serverUrl) }
    var result by remember { mutableStateOf<ServerTestResult?>(null) }
    var testing by remember { mutableStateOf(false) }
    var allowSelfSigned by remember { mutableStateOf(false) }
    var autoDetect by remember { mutableStateOf(true) }

    ScreenShell(title = "服务器设置", onBack = { controller.back() }) {
        Column(
            modifier = Modifier
                .padding(horizontal = 14.dp)
                .padding(bottom = 24.dp),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(18.dp))
                    .padding(14.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        modifier = Modifier
                            .size(38.dp)
                            .clip(RoundedCornerShape(12.dp))
                            .background(palette.primarySoft),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.Dns, contentDescription = null, tint = palette.primary, modifier = Modifier.size(20.dp))
                    }
                    Spacer(Modifier.width(9.dp))
                    Column(modifier = Modifier.weight(1f)) {
                        Text("企业服务地址", fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                        Spacer(Modifier.height(2.dp))
                        Text("请输入管理员提供的服务入口", fontSize = 10.5.sp, color = palette.muted)
                    }
                }
                Spacer(Modifier.height(12.dp))
                AppTextField(
                    value = url,
                    onValueChange = {
                        url = it
                        result = null
                    },
                    placeholder = "https://im.example.com",
                    leadingIcon = Icons.Rounded.Link,
                    trailing = if (result?.ok == true) {
                        {
                            Icon(
                                Icons.Rounded.Check,
                                contentDescription = null,
                                tint = palette.green,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    } else {
                        null
                    },
                )
                Spacer(Modifier.height(12.dp))
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val current = result
                    when {
                        current == null -> TagChip("未检测", palette.cardAlt, palette.muted)
                        current.ok -> TagChip("连接正常", palette.greenSoft, palette.green, icon = Icons.Rounded.Check)
                        else -> TagChip("连接失败", palette.redSoft, palette.red, icon = Icons.Rounded.WarningAmber)
                    }
                    TagChip(
                        text = if (testing) "测试中…" else "测试连接",
                        bg = palette.primarySoft,
                        fg = palette.primary,
                        icon = if (testing) null else Icons.Rounded.Refresh,
                        onClick = {
                            if (!testing) {
                                testing = true
                                controller.testServer(url) { res ->
                                    result = res
                                    testing = false
                                }
                            }
                        },
                    )
                }
                val current = result
                if (current != null) {
                    Spacer(Modifier.height(8.dp))
                    Text(
                        current.message,
                        fontSize = 11.sp,
                        color = if (current.ok) palette.sub else palette.red,
                    )
                }
            }

            Spacer(Modifier.height(16.dp))
            Text(
                "高级选项",
                fontSize = 11.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.sub,
                modifier = Modifier.padding(start = 2.dp, bottom = 6.dp),
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(18.dp)),
            ) {
                SwitchSettingRow(
                    icon = Icons.Rounded.Shield,
                    title = "允许自签名证书",
                    desc = "仅内网测试环境使用",
                    checked = allowSelfSigned,
                    onCheckedChange = { allowSelfSigned = it },
                )
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(start = 57.dp, end = 12.dp)
                        .height(1.dp)
                        .background(palette.line),
                )
                SwitchSettingRow(
                    icon = Icons.Rounded.Refresh,
                    title = "自动检测网络",
                    desc = "切换 Wi-Fi / 蜂窝网络时重试",
                    checked = autoDetect,
                    onCheckedChange = { autoDetect = it },
                )
            }

            Spacer(Modifier.height(16.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.primarySoft)
                    .padding(14.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Icon(Icons.Rounded.Info, contentDescription = null, tint = palette.primary, modifier = Modifier.size(15.dp))
                Spacer(Modifier.width(9.dp))
                Text(
                    "当前服务端已开启邮箱、会议、待办与 AI 助手能力。若无法连接，请联系企业管理员确认服务地址。",
                    fontSize = 10.5.sp,
                    color = palette.sub,
                    lineHeight = 16.sp,
                )
            }
            Spacer(Modifier.height(16.dp))
            PrimaryButton(
                text = "保存并返回登录",
                onClick = {
                    val normalized = ApiClient.normalizeServer(url)
                    when {
                        normalized.isBlank() -> controller.showNotice("请输入服务地址")
                        !ApiClient.isValidServerUrl(normalized) -> controller.showNotice("服务器地址格式不正确")
                        else -> {
                            controller.saveServerUrl(normalized)
                            controller.back()
                        }
                    }
                },
            )
        }
    }
}

@Composable
private fun SwitchSettingRow(
    icon: ImageVector,
    title: String,
    desc: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(34.dp)
                .clip(RoundedCornerShape(11.dp))
                .background(palette.bg),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = palette.sub, modifier = Modifier.size(18.dp))
        }
        Spacer(Modifier.width(11.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(title, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
            Spacer(Modifier.height(2.dp))
            Text(desc, fontSize = 11.5.sp, color = palette.muted)
        }
        Spacer(Modifier.width(10.dp))
        ToggleSwitch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun ToggleSwitch(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .width(42.dp)
            .height(25.dp)
            .clip(RoundedCornerShape(999.dp))
            .background(if (checked) palette.primary else palette.muted.copy(alpha = 0.45f))
            .clickable { onCheckedChange(!checked) }
            .padding(2.5.dp),
        contentAlignment = if (checked) Alignment.CenterEnd else Alignment.CenterStart,
    ) {
        Box(
            modifier = Modifier
                .size(20.dp)
                .shadow(2.dp, CircleShape)
                .clip(CircleShape)
                .background(Color.White),
        )
    }
}

@Composable
private fun OtpBoxes(
    code: String,
    onCodeChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    onDone: (() -> Unit)? = null,
) {
    val palette = LocalPalette.current
    val focusRequester = remember { FocusRequester() }
    var focused by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(80)
        runCatching { focusRequester.requestFocus() }
    }
    val focusIndex = if (focused) code.length.coerceAtMost(5) else -1

    Box(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            for (i in 0 until 6) {
                val isFocused = i == focusIndex
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(48.dp)
                        .clip(RoundedCornerShape(13.dp))
                        .background(palette.card)
                        .border(
                            width = if (isFocused) 1.5.dp else 1.dp,
                            color = if (isFocused) palette.primary else palette.line,
                            shape = RoundedCornerShape(13.dp),
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    val ch = code.getOrNull(i)
                    if (ch != null) {
                        Text(
                            text = ch.toString(),
                            color = palette.text,
                            fontSize = 20.sp,
                            fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace,
                        )
                    }
                }
            }
        }
        BasicTextField(
            value = code,
            onValueChange = { raw -> onCodeChange(raw.filter { it.isDigit() }.take(6)) },
            modifier = Modifier
                .matchParentSize()
                .alpha(0f)
                .focusRequester(focusRequester)
                .onFocusChanged { focused = it.isFocused },
            singleLine = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number, imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { onDone?.invoke() }),
            cursorBrush = SolidColor(Color.Transparent),
            textStyle = TextStyle(color = Color.Transparent, fontSize = 1.sp),
        )
    }
}

@Composable
fun TotpScreen(controller: AppController) {
    val palette = LocalPalette.current
    var code by remember { mutableStateOf("") }
    var secondsLeft by remember { mutableStateOf(30 - ((System.currentTimeMillis() / 1000) % 30).toInt()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(1000)
            secondsLeft = 30 - ((System.currentTimeMillis() / 1000) % 30).toInt()
        }
    }

    DisposableEffect(Unit) {
        onDispose { controller.clearPendingAuth() }
    }
    ScreenShell(
        title = "动码令验证",
        onBack = { controller.cancelTotpLogin() },
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 22.dp, end = 22.dp, bottom = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Spacer(Modifier.height(18.dp))
            Box(
                modifier = Modifier
                    .size(64.dp)
                    .clip(RoundedCornerShape(20.dp))
                    .background(palette.primarySoft),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Key, contentDescription = null, tint = palette.primary, modifier = Modifier.size(30.dp))
            }
            Spacer(Modifier.height(12.dp))
            TagChip("账号密码校验通过", palette.greenSoft, palette.green, icon = Icons.Rounded.Check)
            Spacer(Modifier.height(12.dp))
            Text("输入动态验证码", fontSize = 18.sp, fontWeight = FontWeight.Bold, color = palette.text)
            Spacer(Modifier.height(6.dp))
            val account = controller.pendingUsername
            val description = buildAnnotatedString {
                append(tr("该账号已开启动码令保护，请使用验证器应用"))
                if (account.isNotBlank()) {
                    append(" ")
                    withStyle(SpanStyle(color = palette.text, fontWeight = FontWeight.SemiBold)) {
                        append("IM-Chat · $account")
                    }
                }
                append(tr(" 查看 6 位验证码"))
            }
            Text(
                description,
                fontSize = 12.sp,
                color = palette.muted,
                textAlign = TextAlign.Center,
                lineHeight = 18.sp,
            )
            Spacer(Modifier.height(20.dp))
            OtpBoxes(
                code = code,
                onCodeChange = { code = it },
                onDone = {
                    if (code.length == 6 && !controller.authBusy) controller.submitTotp(code)
                },
            )
            Spacer(Modifier.height(12.dp))
            val countdown = buildAnnotatedString {
                append(tr("验证码每 30 秒刷新 · 剩余 "))
                withStyle(SpanStyle(color = palette.primary, fontWeight = FontWeight.Bold)) {
                    append("${secondsLeft}s")
                }
            }
            Text(countdown, fontSize = 11.sp, color = palette.muted, textAlign = TextAlign.Center)

            val totpError = controller.totpError
            if (!totpError.isNullOrBlank()) {
                Spacer(Modifier.height(20.dp))
                ErrorCard(totpError)
            }
            Spacer(Modifier.height(16.dp))
            PrimaryButton(
                text = "验证并登录",
                onClick = { controller.submitTotp(code) },
                enabled = code.length == 6,
                loading = controller.authBusy,
            )
            Spacer(Modifier.height(12.dp))
            SecondaryButton(
                text = "返回账号登录",
                onClick = { controller.cancelTotpLogin() },
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(16.dp))
            Text(
                "无法验证？查看帮助",
                fontSize = 11.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primary,
                modifier = Modifier.clickable { controller.showNotice("请联系企业管理员重置动码令") },
            )
        }
    }
}

@Composable
fun BindTotpScreen(controller: AppController) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    var code by remember { mutableStateOf("") }
    LaunchedEffect(Unit) { controller.loadTotpSetup() }
    DisposableEffect(Unit) {
        val window = (context as? Activity)?.window
        window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        onDispose {
            window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
            controller.clearTotpSetup()
        }
    }

    ScreenShell(
        title = "绑定动码令",
        onBack = {
            controller.clearTotpSetup()
            controller.switchTab("chats")
        },
        actions = {
            Text(
                "暂不绑定",
                color = palette.sub,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
                modifier = Modifier
                    .clickable {
                        controller.clearTotpSetup()
                        controller.switchTab("chats")
                    }
                    .padding(horizontal = 10.dp, vertical = 8.dp),
            )
        },
    ) {
        Column(
            modifier = Modifier
                .padding(horizontal = 18.dp)
                .padding(bottom = 24.dp),
        ) {
            val setup = controller.totpSetup
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(18.dp))
                    .padding(14.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text("使用验证器应用扫描", fontSize = 14.sp, fontWeight = FontWeight.Bold, color = palette.text)
                Spacer(Modifier.height(4.dp))
                Text(
                    "推荐 Google Authenticator / Microsoft Authenticator",
                    fontSize = 10.5.sp,
                    color = palette.muted,
                    textAlign = TextAlign.Center,
                )
                Spacer(Modifier.height(16.dp))
                if (setup == null) {
                    Box(
                        modifier = Modifier
                            .size(164.dp)
                            .clip(RoundedCornerShape(18.dp))
                            .background(palette.cardAlt),
                        contentAlignment = Alignment.Center,
                    ) {
                        Column(horizontalAlignment = Alignment.CenterHorizontally) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(26.dp),
                                color = palette.primary,
                                strokeWidth = 2.dp,
                            )
                            Spacer(Modifier.height(10.dp))
                            Text("正在生成绑定信息…", fontSize = 11.sp, color = palette.muted)
                        }
                    }
                } else {
                    val bitmap = remember(setup.otpauthUri) {
                        if (setup.otpauthUri.isBlank()) null else makeAuthQrBitmap(setup.otpauthUri)
                    }
                    Box(
                        modifier = Modifier
                            .size(164.dp)
                            .shadow(12.dp, RoundedCornerShape(18.dp), spotColor = Color(0x552F6BFF))
                            .clip(RoundedCornerShape(18.dp))
                            .background(Color.White)
                            .padding(10.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (bitmap != null) {
                            Image(
                                bitmap = bitmap.asImageBitmap(),
                                contentDescription = "动码令绑定二维码",
                                modifier = Modifier.fillMaxSize(),
                            )
                        } else {
                            Text("二维码生成失败", fontSize = 10.5.sp, color = Color(0xFF64748B))
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("手动密钥", fontSize = 11.sp, color = palette.muted)
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = setup.secret.chunked(4).joinToString(" "),
                            fontSize = 11.sp,
                            fontWeight = FontWeight.SemiBold,
                            fontFamily = FontFamily.Monospace,
                            color = palette.text,
                            modifier = Modifier
                                .weight(1f, fill = false)
                                .clip(RoundedCornerShape(6.dp))
                                .background(palette.cardAlt)
                                .padding(horizontal = 7.dp, vertical = 3.dp),
                        )
                        Spacer(Modifier.width(4.dp))
                        Box(
                            modifier = Modifier
                                .size(28.dp)
                                .clip(RoundedCornerShape(8.dp))
                                .clickable {
                                    copySensitiveText(context, "动码令手动密钥", setup.secret)
                                    controller.showNotice("已复制手动密钥")
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                Icons.Rounded.ContentCopy,
                                contentDescription = "复制手动密钥",
                                tint = palette.sub,
                                modifier = Modifier.size(16.dp),
                            )
                        }
                    }
                }
            }

            Spacer(Modifier.height(16.dp))
            Text(
                "输入验证器中的 6 位验证码",
                fontSize = 11.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.sub,
                modifier = Modifier.padding(start = 2.dp, bottom = 6.dp),
            )
            OtpBoxes(
                code = code,
                onCodeChange = { code = it },
                onDone = {
                    if (code.length == 6 && setup != null) controller.confirmTotpBind(code) { }
                },
            )
            Spacer(Modifier.height(16.dp))
            PrimaryButton(
                text = "完成绑定并登录",
                onClick = { controller.confirmTotpBind(code) { } },
                enabled = code.length == 6 && setup != null,
            )
            Spacer(Modifier.height(12.dp))
            SecondaryButton(
                text = "稍后绑定",
                onClick = {
                    controller.clearTotpSetup()
                    controller.switchTab("chats")
                },
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(16.dp))
            Text(
                buildAnnotatedString {
                    withStyle(SpanStyle(fontWeight = FontWeight.Bold, color = palette.text)) {
                        append(tr("为什么要绑定？"))
                    }
                    append(tr("\n动码令用于保护企业账号安全，登录、修改密码、审批等敏感操作均需二次验证。"))
                },
                fontSize = 10.5.sp,
                color = palette.sub,
                lineHeight = 16.sp,
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.greenSoft)
                    .padding(14.dp),
            )
        }
    }
}

private fun copySensitiveText(context: Context, label: String, text: String) {
    val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
    val clip = ClipData.newPlainText(label, text)
    val key = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        ClipDescription.EXTRA_IS_SENSITIVE
    } else {
        "android.content.extra.IS_SENSITIVE"
    }
    clip.description.extras = PersistableBundle().apply { putBoolean(key, true) }
    manager.setPrimaryClip(clip)
}

private fun makeAuthQrBitmap(content: String, size: Int = 720): Bitmap? {
    return try {
        val matrix = QRCodeWriter().encode(content, BarcodeFormat.QR_CODE, size, size)
        val pixels = IntArray(size * size)
        for (y in 0 until size) {
            for (x in 0 until size) {
                pixels[y * size + x] = if (matrix[x, y]) AndroidColor.BLACK else AndroidColor.WHITE
            }
        }
        Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888).apply {
            setPixels(pixels, 0, size, 0, 0, size, size)
        }
    } catch (_: Exception) {
        null
    }
}
