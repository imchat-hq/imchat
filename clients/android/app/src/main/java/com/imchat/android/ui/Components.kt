package com.imchat.android.ui

import android.graphics.BitmapFactory
import android.util.Base64
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowBackIosNew
import androidx.compose.material.icons.rounded.Apps
import androidx.compose.material.icons.rounded.ChatBubbleOutline
import androidx.compose.material.icons.rounded.Contacts
import androidx.compose.material.icons.rounded.PersonOutline
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.imchat.android.data.AppLocale
import com.imchat.android.data.ServerEndpoint
import com.imchat.android.data.UserSummary
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.net.HttpURLConnection
import java.net.URL

fun colorForName(name: String): Color {
    val colors = listOf(
        Color(0xFF4F8CFF), Color(0xFF38B98F), Color(0xFFF5A623), Color(0xFF9B7BFF),
        Color(0xFFEC6A8A), Color(0xFF3CA9D8), Color(0xFFE5784E), Color(0xFF6E8BFF),
    )
    val idx = (name.hashCode().let { if (it < 0) -it else it }) % colors.size
    return colors[idx]
}

fun parseHexColor(raw: String): Color? {
    if (raw.isBlank()) return null
    return try {
        Color(android.graphics.Color.parseColor(raw))
    } catch (_: Exception) {
        null
    }
}

fun formatTime(ts: Long): String {
    if (ts <= 0) return ""
    val now = System.currentTimeMillis()
    val diff = now - ts
    val fmt = java.text.SimpleDateFormat("HH:mm", java.util.Locale.getDefault())
    return when {
        diff < 24 * 3600_000L -> fmt.format(java.util.Date(ts))
        diff < 48 * 3600_000L -> (if (AppLocale.isEnglish()) "Yesterday " else "昨天 ") + fmt.format(java.util.Date(ts))
        else -> java.text.SimpleDateFormat("MM-dd", java.util.Locale.getDefault()).format(java.util.Date(ts))
    }
}

fun formatDateTime(ts: Long): String {
    if (ts <= 0) return ""
    val pattern = if (AppLocale.isEnglish()) "MM-dd HH:mm" else "MM月dd日 HH:mm"
    return java.text.SimpleDateFormat(pattern, java.util.Locale.getDefault()).format(java.util.Date(ts))
}

fun formatSize(bytes: Long): String {
    return when {
        bytes >= 1024 * 1024 * 1024 -> String.format("%.2f GB", bytes / 1024.0 / 1024.0 / 1024.0)
        bytes >= 1024 * 1024 -> String.format("%.1f MB", bytes / 1024.0 / 1024.0)
        bytes >= 1024 -> String.format("%.1f KB", bytes / 1024.0)
        else -> "$bytes B"
    }
}

fun presenceLabel(status: String?): String = when (status) {
    "online" -> "在线"
    "busy" -> "忙碌"
    "away" -> "离开"
    "meeting" -> "会议中"
    else -> "离线"
}

fun presenceColor(status: String?): Color = when (status) {
    "online" -> Color(0xFF22C55E)
    "busy" -> Color(0xFFEF4444)
    "meeting" -> Color(0xFFF59E0B)
    "away" -> Color(0xFF94A3B8)
    else -> Color(0xFF94A3B8)
}

private val avatarBitmapCache = LruCache<String, ImageBitmap>(64)

private fun avatarCacheKey(avatar: String): String =
    if (avatar.startsWith("data:")) "${avatar.length}:${avatar.hashCode()}" else avatar

private fun decodeAvatarBitmap(avatar: String): ImageBitmap? {
    return try {
        if (avatar.startsWith("data:image/")) {
            val comma = avatar.indexOf(',')
            if (comma < 0) return null
            val bytes = Base64.decode(avatar.substring(comma + 1), Base64.DEFAULT)
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
        } else {
            val url = when {
                avatar.startsWith("http://") || avatar.startsWith("https://") -> avatar
                avatar.startsWith("/") && ServerEndpoint.baseUrl.isNotBlank() ->
                    ServerEndpoint.baseUrl.trimEnd('/') + avatar
                else -> return null
            }
            val conn = (URL(url).openConnection() as HttpURLConnection).apply {
                connectTimeout = 8000
                readTimeout = 8000
            }
            try {
                conn.inputStream.use { BitmapFactory.decodeStream(it)?.asImageBitmap() }
            } finally {
                conn.disconnect()
            }
        }
    } catch (_: Exception) {
        null
    }
}

@Composable
private fun rememberAvatarBitmap(avatar: String): ImageBitmap? {
    if (avatar.isBlank()) return null
    val key = avatarCacheKey(avatar)
    var bitmap by remember(avatar) { mutableStateOf(avatarBitmapCache.get(key)) }
    LaunchedEffect(avatar) {
        if (bitmap != null) return@LaunchedEffect
        val loaded = withContext(Dispatchers.IO) { decodeAvatarBitmap(avatar) }
        if (loaded != null) {
            avatarBitmapCache.put(key, loaded)
            bitmap = loaded
        }
    }
    return bitmap
}

@Composable
fun Avatar(
    name: String,
    color: String = "",
    size: Dp = 44.dp,
    presence: String? = null,
    modifier: Modifier = Modifier,
    avatar: String = "",
) {
    val palette = LocalPalette.current
    val bg = parseHexColor(color) ?: colorForName(name)
    val bitmap = rememberAvatarBitmap(avatar)
    Box(modifier = modifier.size(size)) {
        if (bitmap != null) {
            Image(
                bitmap = bitmap,
                contentDescription = name,
                contentScale = ContentScale.Crop,
                modifier = Modifier
                    .size(size)
                    .clip(RoundedCornerShape(size * 0.32f)),
            )
        } else {
            Box(
                modifier = Modifier
                    .size(size)
                    .clip(RoundedCornerShape(size * 0.32f))
                    .background(bg),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = name.trim().take(1).ifBlank { "?" },
                    color = Color.White,
                    fontSize = (size.value * 0.38f).sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
        if (presence != null) {
            Box(
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .size(size * 0.28f)
                    .clip(CircleShape)
                    .background(palette.card)
                    .padding(1.5.dp)
                    .clip(CircleShape)
                    .background(presenceColor(presence)),
            )
        }
    }
}

@Composable
fun GroupAvatar(
    members: List<UserSummary>,
    size: Dp = 44.dp,
    modifier: Modifier = Modifier,
) {
    val shown = members.take(4)
    if (shown.isEmpty()) {
        Avatar("群", "", size, modifier = modifier)
        return
    }
    val gap = 1.dp
    val cellSize = if (shown.size == 1) size else size / 2
    Box(
        modifier = modifier
            .size(size)
            .clip(RoundedCornerShape(size * 0.32f)),
    ) {
        when {
            shown.size == 1 -> GroupAvatarCell(shown[0], cellSize, Modifier.fillMaxSize())
            shown.size == 2 -> Row(
                modifier = Modifier.fillMaxSize(),
                horizontalArrangement = Arrangement.spacedBy(gap),
            ) {
                GroupAvatarCell(shown[0], cellSize, Modifier.weight(1f).fillMaxHeight())
                GroupAvatarCell(shown[1], cellSize, Modifier.weight(1f).fillMaxHeight())
            }
            else -> Column(
                modifier = Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(gap),
            ) {
                Row(
                    modifier = Modifier.weight(1f).fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(gap),
                ) {
                    GroupAvatarCell(shown[0], cellSize, Modifier.weight(1f).fillMaxHeight())
                    GroupAvatarCell(shown[1], cellSize, Modifier.weight(1f).fillMaxHeight())
                }
                Row(
                    modifier = Modifier.weight(1f).fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(gap),
                ) {
                    GroupAvatarCell(shown[2], cellSize, Modifier.weight(1f).fillMaxHeight())
                    if (shown.size >= 4) {
                        GroupAvatarCell(shown[3], cellSize, Modifier.weight(1f).fillMaxHeight())
                    } else {
                        Spacer(Modifier.weight(1f))
                    }
                }
            }
        }
    }
}

@Composable
private fun GroupAvatarCell(user: UserSummary, cellSize: Dp, modifier: Modifier = Modifier) {
    val bg = parseHexColor(user.avatarColor) ?: colorForName(user.name)
    val bitmap = rememberAvatarBitmap(user.avatar)
    Box(modifier = modifier, contentAlignment = Alignment.Center) {
        if (bitmap != null) {
            Image(
                bitmap = bitmap,
                contentDescription = user.name,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(bg),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = user.name.trim().take(1).ifBlank { "?" },
                    color = Color.White,
                    fontSize = (cellSize.value * 0.42f).sp,
                    fontWeight = FontWeight.SemiBold,
                )
            }
        }
    }
}

@Composable
fun PresenceDot(status: String?, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .size(9.dp)
            .clip(CircleShape)
            .background(presenceColor(status)),
    )
}

@Composable
fun Pill(
    text: String,
    bg: Color,
    fg: Color,
    modifier: Modifier = Modifier,
) {
    Text(
        text = text,
        color = fg,
        fontSize = 10.sp,
        fontWeight = FontWeight.Medium,
        modifier = modifier
            .clip(RoundedCornerShape(6.dp))
            .background(bg)
            .padding(horizontal = 7.dp, vertical = 2.dp),
    )
}

@Composable
fun SectionCard(
    modifier: Modifier = Modifier,
    onClick: (() -> Unit)? = null,
    padding: Dp = 14.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    val palette = LocalPalette.current
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(palette.card)
            .border(1.dp, palette.line, RoundedCornerShape(18.dp))
            .then(if (onClick != null) Modifier.clickable { onClick() } else Modifier)
            .padding(padding),
        content = content,
    )
}

@Composable
fun AppTextField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    leadingIcon: ImageVector? = null,
    trailing: (@Composable () -> Unit)? = null,
    singleLine: Boolean = true,
    minLines: Int = 1,
    password: Boolean = false,
    keyboardType: KeyboardType = KeyboardType.Text,
) {
    val palette = LocalPalette.current
    var visible by remember { mutableStateOf(false) }
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier.fillMaxWidth(),
        placeholder = { Text(placeholder, color = palette.muted, fontSize = 14.sp) },
        leadingIcon = leadingIcon?.let { { Icon(it, contentDescription = null, tint = palette.muted) } },
        trailingIcon = if (password) {
            {
                IconButton(onClick = { visible = !visible }) {
                    Icon(
                        imageVector = if (visible) Icons.Rounded.Visibility else Icons.Rounded.VisibilityOff,
                        contentDescription = if (visible) "隐藏" else "显示",
                        tint = palette.muted,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        } else trailing,
        singleLine = singleLine,
        minLines = minLines,
        shape = RoundedCornerShape(13.dp),
        textStyle = androidx.compose.ui.text.TextStyle(fontSize = 13.sp, color = palette.text),
        visualTransformation = if (password && !visible) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = KeyboardOptions(keyboardType = if (password) KeyboardType.Password else keyboardType),
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = palette.primary,
            unfocusedBorderColor = palette.line,
            focusedContainerColor = palette.card,
            unfocusedContainerColor = palette.card,
            cursorColor = palette.primary,
        ),
    )
}

@Composable
fun PrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    loading: Boolean = false,
) {
    val palette = LocalPalette.current
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(44.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(if (enabled && !loading) palette.primary else palette.muted)
            .clickable(enabled = enabled && !loading) { onClick() },
        contentAlignment = Alignment.Center,
    ) {
        if (loading) {
            CircularProgressIndicator(modifier = Modifier.size(20.dp), color = Color.White, strokeWidth = 2.dp)
        } else {
            Text(text, color = Color.White, fontSize = 14.sp, fontWeight = FontWeight.Bold)
        }
    }
}

@Composable
fun SecondaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalPalette.current
    Box(
        modifier = modifier
            .height(44.dp)
            .clip(RoundedCornerShape(14.dp))
            .background(palette.cardAlt)
            .clickable { onClick() }
            .padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, color = palette.text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
fun ScreenShell(
    title: String? = null,
    subtitle: String? = null,
    onBack: (() -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
    bottom: (@Composable () -> Unit)? = null,
    scrollable: Boolean = true,
    content: @Composable ColumnScope.() -> Unit,
) {
    val palette = LocalPalette.current
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(palette.bg)
            .statusBarsPadding()
            .navigationBarsPadding()
            .imePadding(),
    ) {
        if (title != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(52.dp)
                    .padding(horizontal = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (onBack != null) {
                    IconButton(onClick = onBack) {
                        Icon(Icons.Rounded.ArrowBackIosNew, contentDescription = "返回", tint = palette.sub, modifier = Modifier.size(20.dp))
                    }
                } else {
                    Spacer(Modifier.width(10.dp))
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = title,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.Bold,
                        color = palette.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (!subtitle.isNullOrBlank()) {
                        Text(subtitle, fontSize = 11.sp, color = palette.muted, maxLines = 1)
                    }
                }
                Row(verticalAlignment = Alignment.CenterVertically, content = actions)
            }
        }
        Column(
            modifier = Modifier
                .weight(1f)
                .then(if (scrollable) Modifier.verticalScroll(rememberScrollState()) else Modifier),
            content = content,
        )
        if (bottom != null) bottom()
    }
}

@Composable
fun ListRow(
    icon: ImageVector,
    title: String,
    subtitle: String = "",
    onClick: (() -> Unit)? = null,
    trailingText: String = "",
    badge: String = "",
    iconColor: Color? = null,
    iconBg: Color? = null,
    showDivider: Boolean = true,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .then(if (onClick != null) Modifier.clickable { onClick() } else Modifier)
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
                Text(title, fontSize = 13.5.sp, color = palette.text, fontWeight = FontWeight.SemiBold)
                if (subtitle.isNotBlank()) {
                    Spacer(Modifier.height(2.dp))
                    Text(subtitle, fontSize = 11.5.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (badge.isNotBlank()) {
                Pill(badge, palette.red, Color.White)
                Spacer(Modifier.width(6.dp))
            }
            if (trailingText.isNotBlank()) {
                Text(trailingText, fontSize = 12.sp, color = palette.sub)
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
fun EmptyState(text: String, modifier: Modifier = Modifier) {
    val palette = LocalPalette.current
    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 40.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, color = palette.muted, fontSize = 13.sp)
    }
}

@Composable
fun LoadingView(modifier: Modifier = Modifier) {
    val palette = LocalPalette.current
    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 40.dp),
        contentAlignment = Alignment.Center,
    ) {
        CircularProgressIndicator(modifier = Modifier.size(24.dp), color = palette.primary, strokeWidth = 2.dp)
    }
}

@Composable
fun ErrorRetry(text: String, onRetry: () -> Unit) {
    val palette = LocalPalette.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 36.dp, horizontal = 24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(text, color = palette.red, fontSize = 13.sp)
        Spacer(Modifier.height(12.dp))
        SecondaryButton(text = "重试", onClick = onRetry)
    }
}

@Composable
fun BottomNav(
    current: String,
    unreadChats: Int,
    unreadNotifications: Int,
    onSelect: (String) -> Unit,
) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.card)
            .border(width = 1.dp, color = palette.line, shape = RoundedCornerShape(topStart = 0.dp, topEnd = 0.dp))
            .padding(top = 4.dp, bottom = 10.dp),
        horizontalArrangement = Arrangement.SpaceEvenly,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        val items = listOf(
            Triple("chats", "消息", Icons.Rounded.ChatBubbleOutline),
            Triple("contacts", "通讯录", Icons.Rounded.Contacts),
            Triple("workbench", "工作台", Icons.Rounded.Apps),
            Triple("me", "我的", Icons.Rounded.PersonOutline),
        )
        items.forEach { (id, label, icon) ->
            val selected = current == id
            val color = if (selected) palette.primary else palette.muted
            Column(
                modifier = Modifier
                    .weight(1f)
                    .clickable { onSelect(id) }
                    .padding(vertical = 2.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Box {
                    Icon(icon, contentDescription = label, tint = color, modifier = Modifier.size(23.dp))
                    val badge = when (id) {
                        "chats" -> unreadChats
                        "workbench" -> unreadNotifications
                        else -> 0
                    }
                    if (badge > 0) {
                        Box(
                            modifier = Modifier
                                .align(Alignment.TopEnd)
                                .padding(start = 14.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .background(palette.red)
                                .padding(horizontal = 4.dp, vertical = 1.dp),
                        ) {
                            Text(if (badge > 99) "99+" else badge.toString(), color = Color.White, fontSize = 9.sp)
                        }
                    }
                }
                Spacer(Modifier.height(3.dp))
                Text(label, fontSize = 10.sp, color = color, fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal)
            }
        }
    }
}

@Composable
fun TopActionButton(icon: ImageVector, contentDescription: String, badge: Int = 0, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Box {
        IconButton(onClick = onClick) {
            Icon(icon, contentDescription = contentDescription, tint = palette.sub, modifier = Modifier.size(22.dp))
        }
        if (badge > 0) {
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(top = 4.dp, end = 4.dp)
                    .clip(RoundedCornerShape(999.dp))
                    .background(palette.red)
                    .padding(horizontal = 4.dp, vertical = 1.dp),
            ) {
                Text(if (badge > 99) "99+" else badge.toString(), color = Color.White, fontSize = 9.sp)
            }
        }
    }
}

@Composable
fun AddAction(onClick: () -> Unit) {
    TopActionButton(Icons.Rounded.Add, "更多操作", onClick = onClick)
}

@Composable
fun RefreshAction(onClick: () -> Unit) {
    TopActionButton(Icons.Rounded.Refresh, "刷新", onClick = onClick)
}

@Composable
fun UserRow(
    user: UserSummary,
    status: String? = null,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onClick() }
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Avatar(user.name, user.avatarColor, presence = status, avatar = user.avatar)
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(user.name, fontSize = 14.sp, fontWeight = FontWeight.Medium, color = palette.text)
                if (status == "meeting") {
                    Spacer(Modifier.width(6.dp))
                    Pill("会议中", palette.purpleSoft, palette.purple)
                }
            }
            Spacer(Modifier.height(2.dp))
            Text(
                listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "@${user.username}" },
                fontSize = 12.sp,
                color = palette.sub,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Text(presenceLabel(status), fontSize = 11.sp, color = palette.muted)
    }
}
