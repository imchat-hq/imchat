package com.imchat.android.ui.screens

import android.Manifest
import android.annotation.SuppressLint
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color as AndroidColor
import android.graphics.drawable.ColorDrawable
import android.location.Geocoder
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.media.MediaMetadataRetriever
import android.media.MediaRecorder
import android.net.Uri
import android.widget.MediaController
import android.widget.VideoView
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.view.ViewGroup
import android.view.Window
import android.view.WindowManager
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import java.io.ByteArrayInputStream
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ExperimentalGetImage
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items as gridItems
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowBackIosNew
import androidx.compose.material.icons.rounded.AutoAwesome
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.Checklist
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.Notifications
import androidx.compose.material.icons.rounded.PushPin
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material.icons.rounded.Undo
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Description
import androidx.compose.material.icons.rounded.EmojiEmotions
import androidx.compose.material.icons.rounded.FormatQuote
import androidx.compose.material.icons.rounded.Forward
import androidx.compose.material.icons.rounded.Keyboard
import androidx.compose.material.icons.rounded.LocationOn
import androidx.compose.material.icons.rounded.Mic
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.PersonAdd
import androidx.compose.material.icons.rounded.Photo
import androidx.compose.material.icons.rounded.PhotoCamera
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Reply
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Send
import androidx.compose.material.icons.rounded.Videocam
import androidx.compose.material.icons.outlined.Info
import androidx.compose.material.icons.outlined.Videocam
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import com.imchat.android.ui.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.google.mlkit.vision.barcode.BarcodeScannerOptions
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.common.InputImage
import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import com.imchat.android.data.AppController
import com.imchat.android.data.ChatMessage
import com.imchat.android.data.Conversation
import com.imchat.android.data.FileRef
import com.imchat.android.data.LocationPayload
import com.imchat.android.data.MsgPayload
import com.imchat.android.data.QrLoginPrompt
import com.imchat.android.data.UserSummary
import com.imchat.android.R
import com.imchat.android.ui.AddAction
import com.imchat.android.ui.AppTextField
import com.imchat.android.ui.Avatar
import com.imchat.android.ui.GroupAvatar
import com.imchat.android.ui.BottomNav
import com.imchat.android.ui.EmptyState
import com.imchat.android.ui.LoadingView
import com.imchat.android.ui.LocalPalette
import com.imchat.android.ui.Pill
import com.imchat.android.ui.PrimaryButton
import com.imchat.android.ui.ScreenShell
import com.imchat.android.ui.SectionCard
import com.imchat.android.ui.SecondaryButton
import com.imchat.android.ui.TopActionButton
import org.json.JSONObject
import com.imchat.android.ui.formatDateTime
import com.imchat.android.ui.formatSize
import com.imchat.android.ui.formatTime
import com.imchat.android.ui.presenceLabel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import java.io.File
import java.net.URL
import java.util.Locale
import kotlin.coroutines.resume
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.sin
import kotlin.math.sqrt

@Composable
fun ChatsScreen(controller: AppController) {
    val palette = LocalPalette.current
    var showPlus by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        if (controller.conversations.isEmpty()) controller.loadConversations()
    }
    val unreadTotal = controller.conversations.sumOf { it.unread }

    Box(modifier = Modifier.fillMaxSize()) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .then(if (showPlus) Modifier.blur(1.dp) else Modifier),
        ) {
            ScreenShell(
                title = "消息",
                subtitle = "IM-Chat",
                actions = {
                    TopActionButton(Icons.Rounded.Search, "搜索") { controller.navigate("search") }
                    AddAction { showPlus = !showPlus }
                },
                bottom = {
                    BottomNav(
                        current = "chats",
                        unreadChats = unreadTotal,
                        unreadNotifications = controller.unreadNotifications,
                        onSelect = { controller.switchTab(it) },
                    )
                },
                scrollable = false,
            ) {
                if (controller.conversationsLoading && controller.conversations.isEmpty()) {
                    LoadingView()
                } else if (controller.conversations.isEmpty()) {
                    EmptyState("暂无会话，点击右上角 + 发起聊天")
                } else {
                    LazyColumn(modifier = Modifier.fillMaxSize()) {
                        items(controller.conversations, key = { it.id }) { conv ->
                            ConversationRow(controller, conv)
                        }
                    }
                }
            }
        }

        if (showPlus) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color(0xFF0F172A).copy(alpha = 0.42f))
                    .clickable { showPlus = false },
            )
            Column(
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp))
                    .background(palette.card)
                    .navigationBarsPadding()
                    .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 4.dp),
            ) {
                Box(
                    modifier = Modifier
                        .align(Alignment.CenterHorizontally)
                        .size(width = 38.dp, height = 4.dp)
                        .clip(CircleShape)
                        .background(palette.line),
                )
                Spacer(Modifier.height(12.dp))
                Text("快捷操作", fontSize = 15.sp, fontWeight = FontWeight.Bold, color = palette.text)
                Spacer(Modifier.height(4.dp))
                Text("选择要执行的操作", fontSize = 11.sp, color = palette.muted)
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    PlusAction("发起群聊", Icons.Rounded.Group, palette.primary, Modifier.weight(1f)) {
                        showPlus = false
                        controller.navigate("add-contact", "group")
                    }
                    PlusAction("添加同事", Icons.Rounded.Person, palette.green, Modifier.weight(1f)) {
                        showPlus = false
                        controller.switchTab("contacts")
                    }
                    PlusAction("扫一扫", Icons.Rounded.QrCodeScanner, palette.purple, Modifier.weight(1f)) {
                        showPlus = false
                        controller.navigate("scan")
                    }
                    PlusAction("发起会议", Icons.Outlined.Videocam, palette.amber, Modifier.weight(1f)) {
                        showPlus = false
                        controller.navigate("meeting-schedule")
                    }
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
                    Icon(
                        Icons.Outlined.Info,
                        contentDescription = null,
                        tint = palette.primary,
                        modifier = Modifier
                            .padding(top = 1.dp)
                            .size(16.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        "扫一扫支持识别群聊二维码、同事名片二维码与登录确认二维码。",
                        fontSize = 10.5.sp,
                        lineHeight = 16.sp,
                        color = palette.sub,
                    )
                }
                Spacer(Modifier.height(12.dp))
                SecondaryButton(text = "取消", onClick = { showPlus = false }, modifier = Modifier.fillMaxWidth())
            }
            IconButton(
                onClick = { showPlus = false },
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(top = 1.dp, end = 7.dp),
            ) {
                Icon(Icons.Rounded.Add, contentDescription = "关闭快捷菜单", tint = palette.sub, modifier = Modifier.size(24.dp))
            }
        }
    }
}

@Composable
private fun PlusAction(
    title: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    color: Color,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    Column(
        modifier = modifier.clickable { onClick() },
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(RoundedCornerShape(15.dp))
                .background(color.copy(alpha = 0.08f)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = color, modifier = Modifier.size(24.dp))
        }
        Spacer(Modifier.height(5.dp))
        Text(title, fontSize = 10.5.sp, color = palette.sub, maxLines = 1)
    }
}

@Composable
private fun ConversationRow(controller: AppController, conv: Conversation) {
    val palette = LocalPalette.current
    val meId = controller.me?.id
    val peer = if (conv.isGroup) null else controller.userById(conv.members.firstOrNull { it != meId })
    val title = if (conv.isGroup) conv.name else (peer?.name ?: conv.name)
    val presence = if (conv.isGroup) null else (controller.presence[peer?.id] ?: "offline")
    val last = controller.messages[conv.id]?.lastOrNull()
    val preview = when {
        last == null -> if (conv.isGroup) "群聊 · ${conv.members.size} 人" else "点击开始聊天"
        last.payload.recallMsgId.isNotBlank() -> "消息已撤回"
        last.payload.location != null -> "[位置] ${last.payload.location?.name?.ifBlank { last.payload.location?.address }.orEmpty()}"
        last.payload.voice != null -> "[语音] ${maxOf(1, last.payload.voice?.duration ?: 0)}\""
        last.payload.file != null -> when {
            last.payload.file?.mime?.startsWith("image/") == true -> "[图片]"
            last.payload.file?.mime?.startsWith("video/") == true -> "[视频]"
            else -> "[文件] ${last.payload.file?.name}"
        }
        last.payload.text.isNotBlank() -> last.payload.text
        last.payload.meetingInvite != null -> "[会议邀请] ${last.payload.meetingInvite?.title}"
        else -> "[消息]"
    }
    val time = formatTime(last?.ts?.takeIf { it > 0 } ?: conv.lastMsgTs)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { controller.openConversation(conv) }
            .padding(horizontal = 16.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (conv.isGroup) {
            GroupAvatar(controller.groupMembers(conv), 48.dp)
        } else {
            Avatar(title, peer?.avatarColor ?: "", 48.dp, presence = presence, avatar = peer?.avatar ?: "")
        }
        Spacer(Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(title, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f, fill = false))
                if (conv.isGroup) {
                    Spacer(Modifier.width(6.dp))
                    Pill("群", palette.primarySoft, palette.primary)
                }
            }
            Spacer(Modifier.height(4.dp))
            Text(preview, fontSize = 12.sp, color = palette.sub, maxLines = 1, overflow = TextOverflow.Ellipsis, translate = last?.payload?.text.isNullOrBlank())
        }
        Column(horizontalAlignment = Alignment.End) {
            Text(time, fontSize = 10.sp, color = palette.muted)
            Spacer(Modifier.height(6.dp))
            if (conv.unread > 0) {
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.red)
                        .padding(horizontal = 6.dp, vertical = 2.dp),
                ) {
                    Text(if (conv.unread > 99) "99+" else conv.unread.toString(), color = Color.White, fontSize = 10.sp)
                }
            } else {
                Spacer(Modifier.height(16.dp))
            }
        }
    }
    Box(modifier = Modifier.fillMaxWidth().padding(start = 76.dp).height(1.dp).background(palette.line))
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ChatScreen(controller: AppController, convId: String, isGroup: Boolean) {
    val palette = LocalPalette.current
    val conv = controller.conversationById(convId)
    val meId = controller.me?.id
    val peer = if (isGroup) null else controller.userById(conv?.members?.firstOrNull { it != meId })
    val title = if (isGroup) (conv?.name ?: "群聊") else (peer?.name ?: conv?.name ?: "聊天")
    val subtitle = if (isGroup) "${conv?.members?.size ?: 0} 人" else presenceLabel(controller.presence[peer?.id])
    val list = controller.messages[convId].orEmpty()
    val listState = rememberLazyListState()
    var emojiBurst by remember { mutableStateOf<AnimatedEmojiSpec?>(null) }
    var actionMessage by remember { mutableStateOf<ChatMessage?>(null) }
    var actionAnchor by remember { mutableStateOf(Rect.Zero) }
    var multiSelect by remember { mutableStateOf(false) }
    var selectedIds by remember { mutableStateOf<Set<String>>(emptySet()) }
    fun exitMultiSelect() {
        multiSelect = false
        selectedIds = emptySet()
    }
    var burstInitialized by remember { mutableStateOf(false) }
    var lastBurstMsgId by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(convId) {
        controller.syncUserData(force = true)
        while (true) {
            delay(20_000)
            controller.syncUserData(force = true)
        }
    }
    LaunchedEffect(list.lastOrNull()?.msgId) {
        val last = list.lastOrNull() ?: return@LaunchedEffect
        if (!burstInitialized) {
            burstInitialized = true
            lastBurstMsgId = last.msgId
            return@LaunchedEffect
        }
        if (last.msgId == lastBurstMsgId) return@LaunchedEffect
        lastBurstMsgId = last.msgId
        val spec = findAnimatedEmoji(last.payload.text)
        if (spec != null && controller.emojiEffectEnabled) {
            emojiBurst = spec
            delay(1300)
            if (emojiBurst === spec) emojiBurst = null
        }
    }
    LaunchedEffect(controller.emojiEffectEnabled) {
        if (!controller.emojiEffectEnabled) emojiBurst = null
    }
    val imeVisible = WindowInsets.isImeVisible
    val context = LocalContext.current
    val clipboard = LocalClipboardManager.current
    var input by remember { mutableStateOf("") }
    var recording by remember { mutableStateOf(false) }
    var recordSeconds by remember { mutableStateOf(0) }
    var recordStartAt by remember { mutableStateOf(0L) }
    var recordFile by remember { mutableStateOf<File?>(null) }
    var recorder by remember { mutableStateOf<MediaRecorder?>(null) }
    val filePicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) controller.sendPickedFile(uri, convId)
    }
    val imagePicker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) controller.sendPickedFile(uri, convId)
    }
    var pendingCameraFile by remember { mutableStateOf<File?>(null) }
    val cameraLauncher = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { success ->
        val file = pendingCameraFile
        pendingCameraFile = null
        if (success && file != null && file.exists() && file.length() > 0) {
            controller.sendLocalFile(convId, file, "image/jpeg")
        } else {
            runCatching { file?.delete() }
        }
    }
    fun launchCamera() {
        val file = controller.prepareSharedFile("camera", "photo_${System.currentTimeMillis()}.jpg")
        try {
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
            pendingCameraFile = file
            cameraLauncher.launch(uri)
        } catch (e: Exception) {
            runCatching { file.delete() }
            pendingCameraFile = null
            controller.showNotice("无法打开相机：${e.message ?: "未知错误"}")
        }
    }
    val cameraPermissionLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) launchCamera() else controller.showNotice("需要相机权限才能拍照")
    }
    var pendingVideoFile by remember { mutableStateOf<File?>(null) }
    val videoLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CaptureVideo()) { success ->
        val file = pendingVideoFile
        pendingVideoFile = null
        if (success && file != null && file.exists() && file.length() > 0) {
            controller.sendLocalFile(convId, file, "video/mp4")
        } else {
            runCatching { file?.delete() }
        }
    }
    fun launchVideoCapture() {
        val file = controller.prepareSharedFile("camera", "video_${System.currentTimeMillis()}.mp4")
        try {
            val uri = FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
            pendingVideoFile = file
            videoLauncher.launch(uri)
        } catch (e: Exception) {
            runCatching { file.delete() }
            pendingVideoFile = null
            controller.showNotice("无法打开相机：${e.message ?: "未知错误"}")
        }
    }
    val videoPermissionLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) launchVideoCapture() else controller.showNotice("需要相机权限才能拍摄视频")
    }
    var locationRequest by remember { mutableStateOf(0) }
    var locationLoading by remember { mutableStateOf(false) }
    var locationInitial by remember { mutableStateOf<LocationOption?>(null) }
    var showLocationPicker by remember { mutableStateOf(false) }
    val locationPermissionLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
        val granted = result[Manifest.permission.ACCESS_FINE_LOCATION] == true ||
            result[Manifest.permission.ACCESS_COARSE_LOCATION] == true
        if (granted) locationRequest += 1 else controller.showNotice("需要定位权限才能发送位置")
    }
    LaunchedEffect(locationRequest) {
        if (locationRequest == 0) return@LaunchedEffect
        locationLoading = true
        val loc = getCurrentLocation(context)
        if (loc == null) {
            locationLoading = false
            controller.showNotice("无法获取当前位置，请开启定位服务后重试")
            return@LaunchedEffect
        }
        val options = withContext(Dispatchers.IO) { reverseGeocodeLocation(context, loc.latitude, loc.longitude) }
        locationLoading = false
        val base = options.firstOrNull()
            ?: LocationOption("当前位置", String.format(Locale.CHINA, "%.6f, %.6f", loc.latitude, loc.longitude), loc.latitude, loc.longitude)
        // GPS 坐标为 WGS-84，高德瓦片为 GCJ-02，地图选点统一使用 GCJ-02 显示
        val gcj = wgs84ToGcj02(base.lat, base.lng)
        locationInitial = base.copy(lat = gcj.first, lng = gcj.second)
        showLocationPicker = true
    }

    fun finishRecording(send: Boolean) {
        val r = recorder
        val file = recordFile
        if (r == null && file == null) {
            recording = false
            return
        }
        recorder = null
        recordFile = null
        recording = false
        val elapsedMs = if (recordStartAt > 0L) System.currentTimeMillis() - recordStartAt else 0L
        recordStartAt = 0L
        var stopped = true
        if (r != null) {
            try {
                r.stop()
            } catch (e: Exception) {
                stopped = false
            }
            runCatching { r.release() }
        }
        val duration = maxOf(1, ((elapsedMs + 500) / 1000).toInt())
        val tooShort = elapsedMs < MIN_VOICE_RECORD_MS
        if (send && stopped && !tooShort && file != null && file.exists() && file.length() > 0) {
            controller.sendVoiceFile(convId, file, duration)
        } else {
            runCatching { file?.delete() }
            if (send) {
                when {
                    tooShort -> controller.showNotice("说话时间太短")
                    !stopped || file == null || !file.exists() || file.length() == 0L -> controller.showNotice("录音失败，请重试")
                }
            }
        }
    }

    fun startRecording() {
        if (recording) return
        val file = File(context.cacheDir, "voice_${System.currentTimeMillis()}.m4a")
        try {
            val r = MediaRecorder()
            r.setAudioSource(MediaRecorder.AudioSource.MIC)
            r.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
            r.setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
            r.setAudioEncodingBitRate(64000)
            r.setAudioSamplingRate(44100)
            r.setOutputFile(file.absolutePath)
            r.prepare()
            r.start()
            recorder = r
            recordFile = file
            recordStartAt = System.currentTimeMillis()
            recordSeconds = 0
            recording = true
        } catch (e: Exception) {
            runCatching { file.delete() }
            controller.showNotice("无法开始录音：${e.message ?: "未知错误"}")
        }
    }

    val permissionLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) {
            controller.showNotice("已获得麦克风权限，请长按说话")
        } else {
            controller.showNotice("需要麦克风权限才能发送语音")
        }
    }

    LaunchedEffect(recording) {
        if (recording) {
            while (recording) {
                delay(200)
                val sec = ((System.currentTimeMillis() - recordStartAt) / 1000).toInt()
                recordSeconds = sec
                if (sec >= 60) finishRecording(true)
            }
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            controller.stopVoicePlayback()
            recorder?.let { r ->
                runCatching { r.stop() }
                runCatching { r.release() }
            }
            runCatching { recordFile?.delete() }
        }
    }

    LaunchedEffect(Unit) {
        if (controller.conversations.isEmpty()) controller.loadConversations()
        controller.loadMessages(convId)
    }
    LaunchedEffect(list.size, imeVisible) {
        // reverseLayout 下列表索引 0 即最新消息，首次进入直接定位底部，避免先显示顶部再滚动
        if (list.isNotEmpty()) listState.scrollToItem(0)
    }

    ScreenShell(
        title = if (multiSelect) "已选择 ${selectedIds.size} 条" else title,
        subtitle = if (multiSelect) "点击消息可勾选，支持多条转发" else subtitle,
        onBack = { if (multiSelect) exitMultiSelect() else controller.back() },
        actions = {
            if (multiSelect) {
                Text(
                    "取消",
                    modifier = Modifier
                        .clip(RoundedCornerShape(8.dp))
                        .clickable { exitMultiSelect() }
                        .padding(horizontal = 8.dp, vertical = 6.dp),
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.primary,
                )
            } else {
                TopActionButton(Icons.Rounded.MoreVert, "更多") { controller.navigate("chat-settings", convId) }
            }
        },
        bottom = {
            if (multiSelect) {
                MultiSelectBar(
                    count = selectedIds.size,
                    onCopy = {
                        val texts = list
                            .filter { selectedIds.contains(it.msgId) }
                            .map { it.payload.text.ifBlank { summarizeMessage(it) } }
                        if (texts.isNotEmpty()) {
                            clipboard.setText(AnnotatedString(texts.joinToString("\n")))
                            exitMultiSelect()
                            controller.showNotice("已复制")
                        }
                    },
                    onForward = {
                        val ids = list.filter { selectedIds.contains(it.msgId) }.map { it.msgId }
                        if (ids.isNotEmpty()) {
                            exitMultiSelect()
                            controller.navigate("forward-sheet", "$convId|${ids.joinToString(",")}")
                        }
                    },
                    onDelete = {
                        val ids = selectedIds
                        if (ids.isNotEmpty()) {
                            controller.deleteMessagesLocally(convId, ids)
                            exitMultiSelect()
                        }
                    },
                )
            } else {
                ChatInputBar(
                value = input,
                onValueChange = { input = it },
                sending = controller.chatSending,
                quoted = controller.quotedMessage,
                onCancelQuote = { controller.quoteMessage(null) },
                onPhoto = { imagePicker.launch("image/*") },
                onCamera = {
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                        launchCamera()
                    } else {
                        cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
                    }
                },
                onVideo = {
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
                        launchVideoCapture()
                    } else {
                        videoPermissionLauncher.launch(Manifest.permission.CAMERA)
                    }
                },
                onLocation = {
                    val fine = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED
                    val coarse = ContextCompat.checkSelfPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED
                    if (fine || coarse) {
                        locationRequest += 1
                    } else {
                        locationPermissionLauncher.launch(
                            arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION),
                        )
                    }
                },
                onFile = { filePicker.launch("*/*") },
                onSend = {
                    val text = input
                    input = ""
                    controller.sendText(convId, text)
                },
                recording = recording,
                recordSeconds = recordSeconds,
                onStartVoice = {
                    if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
                        startRecording()
                    } else {
                        permissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                    }
                },
                onCancelVoice = { finishRecording(false) },
                onSendVoice = { finishRecording(true) },
                emojiEffectEnabled = controller.emojiEffectEnabled,
                )
            }
        },
        scrollable = false,
    ) {
        if (!controller.isHistoryLoaded(convId) && controller.isHistoryLoading(convId)) {
            LoadingView()
        } else if (list.isEmpty()) {
            EmptyState("暂无消息，发送第一条消息开始对话")
        } else {
            LazyColumn(
                state = listState,
                reverseLayout = true,
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                item { Spacer(Modifier.height(6.dp)) }
                items(list.asReversed(), key = { it.msgId }) { msg ->
                    MessageBubble(
                        controller = controller,
                        msg = msg,
                        mine = msg.senderId == meId,
                        isGroup = isGroup,
                        selectionMode = multiSelect,
                        selected = selectedIds.contains(msg.msgId),
                        onToggleSelect = {
                            selectedIds = if (selectedIds.contains(msg.msgId)) {
                                selectedIds - msg.msgId
                            } else {
                                selectedIds + msg.msgId
                            }
                        },
                        onLongClick = { rect ->
                            if (multiSelect) {
                                selectedIds = if (selectedIds.contains(msg.msgId)) {
                                    selectedIds - msg.msgId
                                } else {
                                    selectedIds + msg.msgId
                                }
                            } else {
                                actionMessage = msg
                                actionAnchor = rect
                            }
                        },
                    )
                }
                item { Spacer(Modifier.height(6.dp)) }
            }
        }
    }
    if (locationLoading) {
        val palette = LocalPalette.current
        AlertDialog(
            onDismissRequest = {},
            containerColor = palette.card,
            confirmButton = {},
            text = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    CircularProgressIndicator(modifier = Modifier.size(18.dp), strokeWidth = 2.dp, color = palette.primary)
                    Spacer(Modifier.width(10.dp))
                    Text("正在获取当前位置…", fontSize = 14.sp, color = palette.text)
                }
            },
        )
    }
    if (showLocationPicker) {
        locationInitial?.let { initial ->
            LocationPickerDialog(
                initial = initial,
                onDismiss = { showLocationPicker = false },
                onSend = { option ->
                    showLocationPicker = false
                    controller.sendLocation(convId, option.lat, option.lng, option.name, option.address)
                },
            )
        }
    }
    if (controller.emojiEffectEnabled) {
        emojiBurst?.let { spec ->
            Popup(
                alignment = Alignment.Center,
                properties = PopupProperties(focusable = false, dismissOnBackPress = false, dismissOnClickOutside = false),
            ) {
                EmojiBurstOverlay(spec)
            }
        }
    }
    actionMessage?.let { msg ->
        MessageActionPopup(
            controller = controller,
            convId = convId,
            msg = msg,
            anchor = actionAnchor,
            onDismiss = { actionMessage = null },
            onEnterMultiSelect = {
                actionMessage = null
                multiSelect = true
                selectedIds = setOf(msg.msgId)
            },
        )
    }
}

private data class MessageActionItemSpec(
    val label: String,
    val icon: ImageVector,
    val mirror: Boolean = false,
    val onClick: () -> Unit,
)

@Composable
private fun MessageActionPopup(
    controller: AppController,
    convId: String,
    msg: ChatMessage,
    anchor: Rect,
    onDismiss: () -> Unit,
    onEnterMultiSelect: () -> Unit,
) {
    val clipboard = LocalClipboardManager.current
    val text = msg.payload.text.ifBlank { summarizeMessage(msg) }
    val actions = buildList {
        add(
            MessageActionItemSpec("复制", Icons.Rounded.ContentCopy) {
                clipboard.setText(AnnotatedString(text))
                onDismiss()
                controller.showNotice("已复制")
            },
        )
        add(
            MessageActionItemSpec("引用", Icons.Rounded.FormatQuote) {
                onDismiss()
                controller.quoteMessage(msg)
            },
        )
        add(
            MessageActionItemSpec("转发", Icons.Rounded.Reply, mirror = true) {
                onDismiss()
                controller.navigate("forward-sheet", "$convId|${msg.msgId}")
            },
        )
        add(
            MessageActionItemSpec("多选", Icons.Rounded.Checklist) {
                onDismiss()
                onEnterMultiSelect()
            },
        )
        add(
            MessageActionItemSpec("删除", Icons.Rounded.Delete) {
                onDismiss()
                controller.deleteMessageLocally(convId, msg.msgId)
            },
        )
        if (isRecallable(msg, controller.me?.id)) {
            add(
                MessageActionItemSpec("撤回", Icons.Rounded.Undo) {
                    onDismiss()
                    controller.recallMessage(convId, msg.msgId)
                },
            )
        }
    }

    val density = LocalDensity.current
    val configuration = LocalConfiguration.current
    val panelColor = Color.White
    val panelBorder = Color(0xFFE6EAF2)
    val iconTint = Color(0xFF1F2937)
    val labelColor = Color(0xFF4B5563)
    val itemWidth = 48.dp
    val panelWidth = itemWidth * actions.size + 8.dp
    val panelHeight = 66.dp
    val arrowHeight = 7.dp
    val arrowWidth = 16.dp
    val gap = 4.dp
    val margin = 8.dp
    val screenWidthPx = with(density) { configuration.screenWidthDp.dp.toPx() }
    val panelWidthPx = with(density) { panelWidth.toPx() }
    val totalHeightPx = with(density) { (panelHeight + arrowHeight).toPx() }
    val gapPx = with(density) { gap.toPx() }
    val marginPx = with(density) { margin.toPx() }
    val topInsetPx = WindowInsets.statusBars.getTop(density).toFloat()
    val anchorTop = anchor.top - topInsetPx
    val anchorBottom = anchor.bottom - topInsetPx
    val above = anchorTop - totalHeightPx - gapPx >= marginPx
    val x = ((anchor.left + anchor.width / 2f) - panelWidthPx / 2f)
        .coerceIn(marginPx, (screenWidthPx - panelWidthPx - marginPx).coerceAtLeast(marginPx))
        .toInt()
    val y = (if (above) anchorTop - totalHeightPx - gapPx else anchorBottom + gapPx).toInt()
    val arrowHalfPx = with(density) { arrowWidth.toPx() / 2f }
    val arrowPaddingPx = with(density) { 4.dp.toPx() }
    val arrowCenterPx = ((anchor.left + anchor.width / 2f) - x)
        .coerceIn(arrowHalfPx + arrowPaddingPx, panelWidthPx - arrowHalfPx - arrowPaddingPx)
    val arrowStart = with(density) { (arrowCenterPx - arrowHalfPx).toDp() }

    Popup(
        onDismissRequest = onDismiss,
        properties = PopupProperties(focusable = true, dismissOnBackPress = true, dismissOnClickOutside = true),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                ) { onDismiss() },
        ) {
            Column(
                modifier = Modifier
                    .offset { IntOffset(x, y) }
                    .width(panelWidth),
                horizontalAlignment = Alignment.Start,
            ) {
                if (!above) {
                    ArrowPointer(
                        up = true,
                        color = panelColor,
                        borderColor = panelBorder,
                        modifier = Modifier.offset(x = arrowStart).size(arrowWidth, arrowHeight),
                    )
                }
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .shadow(10.dp, RoundedCornerShape(14.dp))
                        .clip(RoundedCornerShape(14.dp))
                        .background(panelColor)
                        .border(1.dp, panelBorder, RoundedCornerShape(14.dp))
                        .padding(horizontal = 4.dp, vertical = 6.dp),
                ) {
                    actions.forEach { action ->
                        MessageActionItem(
                            action = action,
                            tint = iconTint,
                            labelColor = labelColor,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
                if (above) {
                    ArrowPointer(
                        up = false,
                        color = panelColor,
                        borderColor = panelBorder,
                        modifier = Modifier.offset(x = arrowStart).size(arrowWidth, arrowHeight),
                    )
                }
            }
        }
    }
}

@Composable
private fun ArrowPointer(
    up: Boolean,
    color: Color,
    borderColor: Color,
    modifier: Modifier = Modifier,
) {
    Canvas(modifier = modifier) {
        val path = Path().apply {
            if (up) {
                moveTo(size.width / 2f, 0f)
                lineTo(size.width, size.height)
                lineTo(0f, size.height)
            } else {
                moveTo(0f, 0f)
                lineTo(size.width, 0f)
                lineTo(size.width / 2f, size.height)
            }
            close()
        }
        drawPath(path, color)
        drawPath(path, borderColor, style = Stroke(width = 1.dp.toPx()))
    }
}

@Composable
private fun MessageActionItem(
    action: MessageActionItemSpec,
    tint: Color,
    labelColor: Color,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .height(54.dp)
            .clip(RoundedCornerShape(9.dp))
            .clickable { action.onClick() },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Icon(
            action.icon,
            contentDescription = null,
            tint = tint,
            modifier = Modifier
                .size(20.dp)
                .then(if (action.mirror) Modifier.graphicsLayer(scaleX = -1f) else Modifier),
        )
        Spacer(Modifier.height(4.dp))
        Text(action.label, fontSize = 10.sp, color = labelColor, maxLines = 1)
    }
}

@Composable
private fun MultiSelectBar(
    count: Int,
    onCopy: () -> Unit,
    onForward: () -> Unit,
    onDelete: () -> Unit,
) {
    val palette = LocalPalette.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.card)
            .navigationBarsPadding(),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(palette.line),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                "已选择 $count 条",
                fontSize = 12.sp,
                color = palette.muted,
                fontWeight = FontWeight.Medium,
            )
            Row(
                modifier = Modifier.weight(1f).padding(start = 12.dp),
                horizontalArrangement = Arrangement.SpaceEvenly,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .clickable(enabled = count > 0) { onCopy() },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.ContentCopy, contentDescription = "复制", tint = palette.text, modifier = Modifier.size(20.dp))
                }
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .clickable(enabled = count > 0) { onForward() },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Icons.Rounded.Reply,
                        contentDescription = "转发",
                        tint = palette.text,
                        modifier = Modifier.size(20.dp).graphicsLayer(scaleX = -1f),
                    )
                }
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .clickable(enabled = count > 0) { onDelete() },
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Rounded.Delete, contentDescription = "删除", tint = palette.text, modifier = Modifier.size(20.dp))
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChatInputBar(
    value: String,
    onValueChange: (String) -> Unit,
    sending: Boolean,
    quoted: ChatMessage?,
    onCancelQuote: () -> Unit,
    onPhoto: () -> Unit,
    onCamera: () -> Unit,
    onVideo: () -> Unit,
    onLocation: () -> Unit,
    onFile: () -> Unit,
    onSend: () -> Unit,
    recording: Boolean,
    recordSeconds: Int,
    onStartVoice: () -> Unit,
    onCancelVoice: () -> Unit,
    onSendVoice: () -> Unit,
    emojiEffectEnabled: Boolean,
) {
    val palette = LocalPalette.current
    val keyboardController = LocalSoftwareKeyboardController.current
    val imeVisible = WindowInsets.isImeVisible
    var emojiOpen by remember { mutableStateOf(false) }
    var plusOpen by remember { mutableStateOf(false) }
    var voiceMode by remember { mutableStateOf(false) }
    var voicePressed by remember { mutableStateOf(false) }
    val currentStartVoice by rememberUpdatedState(onStartVoice)
    val currentSendVoice by rememberUpdatedState(onSendVoice)
    val currentCancelVoice by rememberUpdatedState(onCancelVoice)
    LaunchedEffect(imeVisible) {
        if (imeVisible) {
            emojiOpen = false
            plusOpen = false
        }
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(palette.card),
    ) {
        if (quoted != null) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 14.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("引用消息", fontSize = 10.sp, color = palette.primary)
                    Text(
                        when {
                            quoted.payload.location != null -> "[位置] ${quoted.payload.location?.name?.ifBlank { quoted.payload.location?.address }.orEmpty()}"
                            quoted.payload.voice != null -> "[语音]"
                            quoted.payload.file != null -> quoted.payload.file?.name ?: "消息"
                            else -> quoted.payload.text.ifBlank { "消息" }
                        },
                        fontSize = 11.sp,
                        color = palette.sub,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                IconButton(onClick = onCancelQuote, modifier = Modifier.size(28.dp)) {
                    Icon(Icons.Rounded.Close, contentDescription = "取消引用", tint = palette.muted, modifier = Modifier.size(16.dp))
                }
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 6.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(
                onClick = {
                    val next = !voiceMode
                    voiceMode = next
                    emojiOpen = false
                    plusOpen = false
                    if (next) keyboardController?.hide() else keyboardController?.show()
                },
                enabled = !recording,
                modifier = Modifier.size(42.dp),
            ) {
                if (voiceMode) {
                    Icon(Icons.Rounded.Keyboard, contentDescription = "键盘", tint = palette.sub)
                } else {
                    Icon(Icons.Rounded.Mic, contentDescription = "语音", tint = palette.sub)
                }
            }
            if (voiceMode) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(40.dp)
                        .clip(RoundedCornerShape(10.dp))
                        .background(if (recording || voicePressed) palette.primarySoft else palette.cardAlt)
                        .pointerInput(sending) {
                            if (sending) return@pointerInput
                            detectTapGestures(
                                onPress = {
                                    plusOpen = false
                                    voicePressed = true
                                    currentStartVoice()
                                    val released = tryAwaitRelease()
                                    voicePressed = false
                                    if (released) currentSendVoice() else currentCancelVoice()
                                },
                            )
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        if (recording) {
                            Box(
                                modifier = Modifier
                                    .size(7.dp)
                                    .clip(CircleShape)
                                    .background(Color(0xFFE53935)),
                            )
                            Spacer(Modifier.width(6.dp))
                        }
                        Text(
                            if (recording) "松开 发送" else "按住 说话",
                            fontSize = 14.sp,
                            fontWeight = FontWeight.Medium,
                            color = if (recording || voicePressed) palette.primary else palette.text,
                        )
                        if (recording) {
                            Spacer(Modifier.width(8.dp))
                            Text(
                                formatVoiceDuration(recordSeconds),
                                fontSize = 13.sp,
                                color = palette.primary,
                                fontWeight = FontWeight.SemiBold,
                            )
                        }
                    }
                }
            } else {
                ChatTextField(
                    value = value,
                    onValueChange = onValueChange,
                    placeholder = "输入消息",
                    modifier = Modifier.weight(1f),
                )
            }
            IconButton(
                onClick = {
                    val next = !emojiOpen
                    emojiOpen = next
                    plusOpen = false
                    if (next) {
                        voiceMode = false
                        keyboardController?.hide()
                    }
                },
                enabled = !recording,
                modifier = Modifier.size(42.dp),
            ) {
                Icon(
                    Icons.Rounded.EmojiEmotions,
                    contentDescription = "表情",
                    tint = if (emojiOpen) palette.primary else palette.muted,
                )
            }
            if (!voiceMode && value.isNotBlank()) {
                IconButton(onClick = onSend, enabled = !sending, modifier = Modifier.size(42.dp)) {
                    Icon(Icons.Rounded.Send, contentDescription = "发送", tint = if (!sending) palette.primary else palette.muted)
                }
            } else {
                IconButton(
                    onClick = {
                        val next = !plusOpen
                        plusOpen = next
                        emojiOpen = false
                        if (next) keyboardController?.hide()
                    },
                    enabled = !sending,
                    modifier = Modifier.size(42.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(30.dp)
                            .clip(CircleShape)
                            .background(if (plusOpen) palette.primarySoft else palette.cardAlt)
                            .border(1.dp, if (plusOpen) palette.primary else palette.line, CircleShape),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            Icons.Rounded.Add,
                            contentDescription = "更多",
                            tint = if (plusOpen) palette.primary else palette.sub,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            }
        }
        if (!recording && emojiOpen) {
            EmojiPanel(
                onPick = { onValueChange(value + it) },
                onClose = { emojiOpen = false },
                emojiEffectEnabled = emojiEffectEnabled,
            )
        }
        if (!recording && plusOpen) {
            AttachMenu(
                onPhoto = { plusOpen = false; onPhoto() },
                onCamera = { plusOpen = false; onCamera() },
                onVideo = { plusOpen = false; onVideo() },
                onLocation = { plusOpen = false; onLocation() },
                onFile = { plusOpen = false; onFile() },
                onClose = { plusOpen = false },
            )
        }
    }
}

@Composable
private fun ChatTextField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
) {
    val palette = LocalPalette.current
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier
            .height(40.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(palette.card)
            .border(1.dp, if (focused) palette.primary else palette.line, RoundedCornerShape(10.dp)),
        textStyle = TextStyle(fontSize = 14.sp, color = palette.text),
        singleLine = true,
        cursorBrush = SolidColor(palette.primary),
        interactionSource = interactionSource,
        decorationBox = { innerTextField ->
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 12.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) {
                    Text(placeholder, color = palette.muted, fontSize = 14.sp)
                }
                innerTextField()
            }
        },
    )
}

@Composable
private fun EmojiPanel(
    onPick: (String) -> Unit,
    onClose: () -> Unit,
    emojiEffectEnabled: Boolean,
) {
    val palette = LocalPalette.current
    var animatedTab by remember { mutableStateOf(false) }
    val emojis = remember {
        listOf(
            "😀", "😁", "😂", "🤣", "😊", "😍", "😘", "😎",
            "🤔", "😅", "😭", "😡", "👍", "👏", "🙏", "💪",
            "🎉", "❤️", "🔥", "✅", "❌", "👌", "🤝", "😄",
            "😉", "😋", "😜", "🤗", "😳", "😱", "😴", "🤤",
            "🥳", "😇", "🙂", "😐", "😕", "😢", "😤", "🤯",
            "👀", "💯", "✨", "🌹", "☕", "🍺", "🎁", "🚀",
        )
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(232.dp)
            .background(palette.cardAlt),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                EmojiTabLabel("静态表情", selected = !animatedTab) { animatedTab = false }
                EmojiTabLabel("动画表情", selected = animatedTab) { animatedTab = true }
            }
            Text(
                "收起",
                fontSize = 11.sp,
                color = palette.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .clickable { onClose() }
                    .padding(horizontal = 6.dp, vertical = 4.dp),
            )
        }
        if (animatedTab) {
            LazyVerticalGrid(
                columns = GridCells.Fixed(6),
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .padding(horizontal = 8.dp),
            ) {
                gridItems(ANIMATED_EMOJIS, key = { it.char }) { item ->
                    Box(
                        modifier = Modifier
                            .aspectRatio(1f)
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { onPick(item.char) },
                        contentAlignment = Alignment.Center,
                    ) {
                        AnimatedEmojiView(spec = item, fontSize = 24f, animated = emojiEffectEnabled)
                    }
                }
            }
        } else {
            LazyVerticalGrid(
                columns = GridCells.Fixed(8),
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .padding(horizontal = 8.dp),
            ) {
                gridItems(emojis) { emoji ->
                    Box(
                        modifier = Modifier
                            .aspectRatio(1f)
                            .clip(RoundedCornerShape(8.dp))
                            .clickable { onPick(emoji) },
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(emoji, fontSize = 24.sp)
                    }
                }
            }
        }
    }
}

@Composable
private fun EmojiTabLabel(text: String, selected: Boolean, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Text(
        text,
        fontSize = 11.sp,
        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
        color = if (selected) palette.primary else palette.sub,
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(if (selected) palette.primarySoft else Color.Transparent)
            .clickable { onClick() }
            .padding(horizontal = 9.dp, vertical = 4.dp),
    )
}

private data class AnimatedEmojiSpec(val char: String, val anim: String)

private data class EmojiTransform(
    val scaleX: Float = 1f,
    val scaleY: Float = 1f,
    val rotation: Float = 0f,
    val dx: Float = 0f,
    val dy: Float = 0f,
    val alpha: Float = 1f,
)

private val ANIMATED_EMOJIS = listOf(
    AnimatedEmojiSpec("🎉", "party"),
    AnimatedEmojiSpec("🎊", "confetti"),
    AnimatedEmojiSpec("🎈", "float"),
    AnimatedEmojiSpec("🎁", "bounce"),
    AnimatedEmojiSpec("🎂", "party"),
    AnimatedEmojiSpec("🔥", "fire"),
    AnimatedEmojiSpec("💥", "boom"),
    AnimatedEmojiSpec("⚡️", "flash"),
    AnimatedEmojiSpec("🌈", "rainbow"),
    AnimatedEmojiSpec("⭐️", "twinkle"),
    AnimatedEmojiSpec("🚀", "rocket"),
    AnimatedEmojiSpec("🏆", "shine"),
    AnimatedEmojiSpec("😂", "laugh"),
    AnimatedEmojiSpec("😆", "laugh"),
    AnimatedEmojiSpec("🤣", "shake"),
    AnimatedEmojiSpec("😍", "heart-eyes"),
    AnimatedEmojiSpec("🥰", "pulse"),
    AnimatedEmojiSpec("🤩", "twinkle"),
    AnimatedEmojiSpec("😘", "beat"),
    AnimatedEmojiSpec("😎", "glow"),
    AnimatedEmojiSpec("😭", "jello"),
    AnimatedEmojiSpec("😡", "wobble"),
    AnimatedEmojiSpec("😱", "shake"),
    AnimatedEmojiSpec("🤯", "boom"),
    AnimatedEmojiSpec("🥳", "bounce"),
    AnimatedEmojiSpec("👏", "clap"),
    AnimatedEmojiSpec("👋", "swing"),
    AnimatedEmojiSpec("👍", "bounce"),
    AnimatedEmojiSpec("👎", "flip"),
    AnimatedEmojiSpec("💪", "pulse"),
    AnimatedEmojiSpec("🙏", "pulse"),
    AnimatedEmojiSpec("🤝", "wobble"),
    AnimatedEmojiSpec("🫶", "beat"),
    AnimatedEmojiSpec("💃", "dance"),
    AnimatedEmojiSpec("❤️", "beat"),
    AnimatedEmojiSpec("💖", "beat"),
    AnimatedEmojiSpec("🌹", "glow"),
    AnimatedEmojiSpec("🌸", "float"),
    AnimatedEmojiSpec("🐶", "wobble"),
    AnimatedEmojiSpec("🐱", "pulse"),
    AnimatedEmojiSpec("🐰", "bounce"),
    AnimatedEmojiSpec("🐼", "drift"),
    AnimatedEmojiSpec("🦄", "float"),
    AnimatedEmojiSpec("🐝", "drift"),
    AnimatedEmojiSpec("🦋", "float"),
    AnimatedEmojiSpec("🌞", "spin"),
    AnimatedEmojiSpec("🌙", "drift"),
    AnimatedEmojiSpec("🍀", "drift"),
    AnimatedEmojiSpec("💰", "glow"),
    AnimatedEmojiSpec("🍺", "clap"),
    AnimatedEmojiSpec("☕️", "pulse"),
    AnimatedEmojiSpec("🍕", "wobble"),
    AnimatedEmojiSpec("⚽️", "spin"),
    AnimatedEmojiSpec("🏀", "bounce"),
    AnimatedEmojiSpec("🎯", "pulse"),
    AnimatedEmojiSpec("🎮", "shake"),
    AnimatedEmojiSpec("🎸", "swing"),
    AnimatedEmojiSpec("🎧", "pulse"),
    AnimatedEmojiSpec("💡", "glow"),
    AnimatedEmojiSpec("✅", "bounce"),
    AnimatedEmojiSpec("❌", "flip"),
    AnimatedEmojiSpec("❓", "wobble"),
)

private fun findAnimatedEmoji(text: String): AnimatedEmojiSpec? =
    ANIMATED_EMOJIS.firstOrNull { text.contains(it.char) }

private val PURE_EMOJI_REGEX = Regex("^[\\p{So}\\p{Sk}\\p{Me}\\p{Cf}\\p{Mn}\\s]+$")

private fun isPureEmojiText(text: String): Boolean =
    text.isNotBlank() && PURE_EMOJI_REGEX.matches(text.trim())

private fun parseAnimatedEmojiTokens(text: String): List<AnimatedEmojiSpec> {
    val trimmed = text.trim()
    if (trimmed.isEmpty()) return emptyList()
    val tokens = mutableListOf<AnimatedEmojiSpec>()
    var i = 0
    while (i < trimmed.length) {
        if (trimmed[i].isWhitespace()) {
            i++
            continue
        }
        val match = ANIMATED_EMOJIS.firstOrNull { trimmed.startsWith(it.char, i) } ?: return emptyList()
        tokens.add(match)
        i += match.char.length
    }
    return tokens
}

private fun emojiTransform(anim: String, phase: Float): EmojiTransform {
    val wave = sin(phase * 2f * PI).toFloat()
    val wave2 = sin(phase * 4f * PI).toFloat()
    val half = abs(sin(phase * PI).toFloat())
    return when (anim) {
        "spin" -> EmojiTransform(rotation = phase * 360f)
        "bounce" -> EmojiTransform(scaleX = 1f + 0.1f * half, scaleY = 1f + 0.1f * half, dy = -12f * half)
        "float" -> EmojiTransform(rotation = wave * 6f, dy = wave * 6f)
        "rocket" -> EmojiTransform(rotation = -6f + wave * 10f, dy = -6f + wave * 8f)
        "drift" -> EmojiTransform(rotation = wave * 5f, dx = wave * 6f)
        "party", "confetti" -> EmojiTransform(scaleX = 1f + 0.14f * half, scaleY = 1f + 0.14f * half, rotation = wave * 14f)
        "laugh", "clap", "swing", "wobble", "shake", "dance" -> EmojiTransform(
            rotation = wave * 13f,
            scaleX = 1.04f,
            scaleY = 1.04f,
            dy = if (anim == "dance") -5f * half else 0f,
        )
        "beat" -> EmojiTransform(scaleX = 1f + 0.24f * abs(wave2), scaleY = 1f + 0.24f * abs(wave2))
        "pulse", "heart-eyes", "glow", "shine" -> EmojiTransform(scaleX = 1f + 0.14f * wave, scaleY = 1f + 0.14f * wave)
        "fire" -> EmojiTransform(
            scaleX = 1f + 0.1f * wave,
            scaleY = 1f + 0.1f * wave,
            dy = -3f * wave,
            alpha = 0.85f + 0.15f * (0.5f + 0.5f * wave),
        )
        "boom", "twinkle", "flash" -> EmojiTransform(
            scaleX = 1f + 0.2f * wave,
            scaleY = 1f + 0.2f * wave,
            alpha = 0.7f + 0.3f * (0.5f + 0.5f * wave),
        )
        "jello" -> EmojiTransform(scaleX = 1f + 0.1f * wave2, scaleY = 1f - 0.08f * wave2)
        "flip" -> EmojiTransform(scaleX = max(0.18f, abs(cos(phase * 2f * PI).toFloat())))
        "rainbow" -> EmojiTransform(rotation = wave * 8f, scaleX = 1.06f, scaleY = 1.06f)
        else -> EmojiTransform(scaleX = 1f + 0.08f * wave, scaleY = 1f + 0.08f * wave)
    }
}

@Composable
private fun AnimatedEmojiView(
    spec: AnimatedEmojiSpec,
    fontSize: Float,
    modifier: Modifier = Modifier,
    animated: Boolean = true,
) {
    if (!animated) {
        Text(text = spec.char, fontSize = fontSize.sp, modifier = modifier)
        return
    }
    val density = LocalDensity.current.density
    val duration = if (spec.anim == "spin") 2200 else 1000
    val transition = rememberInfiniteTransition(label = "emoji-${spec.anim}")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(duration, easing = LinearEasing)),
        label = "phase",
    )
    val transform = emojiTransform(spec.anim, phase)
    Text(
        text = spec.char,
        fontSize = fontSize.sp,
        modifier = modifier.graphicsLayer {
            scaleX = transform.scaleX
            scaleY = transform.scaleY
            rotationZ = transform.rotation
            translationX = transform.dx * density
            translationY = transform.dy * density
            alpha = transform.alpha
        },
    )
}

@Composable
private fun AnimatedEmojiMessage(tokens: List<AnimatedEmojiSpec>, animated: Boolean) {
    Row(
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        tokens.forEach { spec ->
            AnimatedEmojiView(spec = spec, fontSize = 28f, animated = animated)
        }
    }
}

@Composable
private fun EmojiBurstOverlay(spec: AnimatedEmojiSpec) {
    val scale = remember { Animatable(0.35f) }
    val alpha = remember { Animatable(1f) }
    LaunchedEffect(Unit) {
        scale.animateTo(1.25f, tween(360, easing = FastOutSlowInEasing))
        scale.animateTo(1f, tween(220))
        delay(600)
        alpha.animateTo(0f, tween(280))
    }
    Box(
        modifier = Modifier
            .size(220.dp)
            .graphicsLayer { this.alpha = alpha.value },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val base = size.minDimension * 0.3f
            val inner = base * (0.85f + 0.15f * scale.value)
            val outer = base * (1.1f + 0.3f * (scale.value - 0.35f))
            for (i in 0 until 12) {
                val angle = (i * 30f) * (PI.toFloat() / 180f)
                val cosA = cos(angle)
                val sinA = sin(angle)
                drawLine(
                    color = if (i % 2 == 0) Color(0xE6FFC94D) else Color(0x992F6BFF),
                    start = Offset(center.x + cosA * inner, center.y + sinA * inner),
                    end = Offset(center.x + cosA * outer, center.y + sinA * outer),
                    strokeWidth = if (i % 2 == 0) 6f else 4f,
                    cap = StrokeCap.Round,
                )
            }
        }
        AnimatedEmojiView(
            spec = spec,
            fontSize = 88f,
            modifier = Modifier.graphicsLayer {
                scaleX = scale.value
                scaleY = scale.value
            },
        )
    }
}

private data class AttachOption(
    val label: String,
    val icon: ImageVector,
    val tint: Color,
    val bg: Color,
    val onClick: () -> Unit,
)

@Composable
private fun AttachMenu(
    onPhoto: () -> Unit,
    onCamera: () -> Unit,
    onVideo: () -> Unit,
    onLocation: () -> Unit,
    onFile: () -> Unit,
    onClose: () -> Unit,
) {
    val palette = LocalPalette.current
    val options = listOf(
        AttachOption("照片", Icons.Rounded.Photo, palette.primary, palette.primarySoft, onPhoto),
        AttachOption("拍照", Icons.Rounded.PhotoCamera, palette.green, palette.greenSoft, onCamera),
        AttachOption("视频", Icons.Rounded.Videocam, palette.purple, palette.purpleSoft, onVideo),
        AttachOption("定位", Icons.Rounded.LocationOn, palette.amber, palette.amberSoft, onLocation),
        AttachOption("文件", Icons.Rounded.Description, palette.primary, palette.primarySoft, onFile),
    )
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(224.dp)
            .background(palette.cardAlt),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("更多功能", fontSize = 11.sp, color = palette.sub, modifier = Modifier.weight(1f))
            Text(
                "收起",
                fontSize = 11.sp,
                color = palette.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .clickable { onClose() }
                    .padding(horizontal = 6.dp, vertical = 4.dp),
            )
        }
        LazyVerticalGrid(
            columns = GridCells.Fixed(4),
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .padding(horizontal = 8.dp),
        ) {
            gridItems(options) { option ->
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(12.dp))
                        .clickable { option.onClick() }
                        .padding(vertical = 10.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(
                        modifier = Modifier
                            .size(54.dp)
                            .clip(RoundedCornerShape(16.dp))
                            .background(option.bg),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(
                            option.icon,
                            contentDescription = option.label,
                            tint = option.tint,
                            modifier = Modifier.size(26.dp),
                        )
                    }
                    Spacer(Modifier.height(6.dp))
                    Text(option.label, fontSize = 11.sp, color = palette.sub)
                }
            }
        }
    }
}

@SuppressLint("MissingPermission")
@Suppress("DEPRECATION")
private suspend fun getCurrentLocation(context: Context): Location? {
    val lm = context.getSystemService(Context.LOCATION_SERVICE) as? LocationManager ?: return null
    val providers = listOf(LocationManager.GPS_PROVIDER, LocationManager.NETWORK_PROVIDER)
    var best: Location? = null
    for (provider in providers) {
        if (runCatching { lm.isProviderEnabled(provider) }.getOrDefault(false)) {
            val loc = runCatching { lm.getLastKnownLocation(provider) }.getOrNull()
            val prev = best
            if (loc != null && (prev == null || loc.time > prev.time)) best = loc
        }
    }
    if (best != null) return best
    val provider = providers.firstOrNull { runCatching { lm.isProviderEnabled(it) }.getOrDefault(false) } ?: return null
    return withTimeoutOrNull(6000L) {
        suspendCancellableCoroutine { cont ->
            val listener = object : LocationListener {
                override fun onLocationChanged(location: Location) {
                    if (cont.isActive) cont.resume(location)
                }

                override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) {}

                override fun onProviderEnabled(provider: String) {}

                override fun onProviderDisabled(provider: String) {}
            }
            lm.requestSingleUpdate(provider, listener, Looper.getMainLooper())
            cont.invokeOnCancellation { runCatching { lm.removeUpdates(listener) } }
        }
    }
}

private const val MIN_VOICE_RECORD_MS = 1000L

private fun formatVoiceDuration(seconds: Int): String {
    val safe = maxOf(0, seconds)
    return "%02d:%02d".format(safe / 60, safe % 60)
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun MessageBubble(
    controller: AppController,
    msg: ChatMessage,
    mine: Boolean,
    isGroup: Boolean,
    onLongClick: (Rect) -> Unit,
    selectionMode: Boolean = false,
    selected: Boolean = false,
    onToggleSelect: () -> Unit = {},
) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    var bubbleBounds by remember { mutableStateOf(Rect.Zero) }
    if (msg.payload.recallMsgId.isNotBlank()) {
        Box(modifier = Modifier.fillMaxWidth().padding(vertical = 6.dp), contentAlignment = Alignment.Center) {
            Text("消息已撤回", fontSize = 11.sp, color = palette.muted)
        }
        return
    }
    val sender = controller.userById(msg.senderId)
    val senderName = if (mine) (controller.me?.name ?: "我") else (sender?.name ?: "成员")
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.Top,
    ) {
        if (selectionMode) {
            Box(
                modifier = Modifier
                    .width(30.dp)
                    .padding(top = 6.dp),
                contentAlignment = Alignment.TopStart,
            ) {
                SelectionCircle(selected, onToggleSelect)
            }
        }
        Row(
            modifier = Modifier.weight(1f),
            horizontalArrangement = if (mine) Arrangement.End else Arrangement.Start,
            verticalAlignment = Alignment.Top,
        ) {
        if (!mine) {
            Avatar(
                name = senderName,
                color = sender?.avatarColor ?: "",
                size = 34.dp,
                avatar = sender?.avatar ?: "",
                modifier = Modifier
                    .clip(RoundedCornerShape(11.dp))
                    .clickable {
                        if (selectionMode) {
                            onToggleSelect()
                        } else if (msg.senderId.isNotBlank()) {
                            controller.loadUserCard(msg.senderId)
                            controller.navigate("contact-profile", msg.senderId)
                        }
                    },
            )
            Spacer(Modifier.width(8.dp))
        }
        Column(
            horizontalAlignment = if (mine) Alignment.End else Alignment.Start,
            modifier = Modifier.fillMaxWidth(if (selectionMode) 0.68f else 0.76f),
        ) {
            if (isGroup && !mine) {
                Text(senderName, fontSize = 10.sp, color = palette.sub, modifier = Modifier.padding(bottom = 3.dp, start = 2.dp))
            }
            val voice = msg.payload.voice
            val location = msg.payload.location
            val voiceFile = msg.payload.file?.takeIf { voice != null }
            val isVoice = voiceFile != null
            val animatedEmojiTokens = remember(msg.payload.text) { parseAnimatedEmojiTokens(msg.payload.text) }
            val isImage = msg.payload.file?.mime?.startsWith("image/") == true && voice == null
            val plainImage = isImage &&
                msg.payload.text.isBlank() &&
                location == null &&
                msg.payload.meetingInvite == null
            val isVideo = msg.payload.file?.mime?.startsWith("video/") == true && voice == null
            val plainVideo = isVideo &&
                msg.payload.text.isBlank() &&
                location == null &&
                msg.payload.meetingInvite == null
            val plainMedia = plainImage || plainVideo
            val bubbleBg = when {
                plainMedia -> Color.Transparent
                else -> if (mine) palette.bubbleMeSoft else palette.bubbleOther
            }
            val showTail = (isVoice || location != null) && !plainMedia
            val voicePlaying = isVoice && controller.playingVoiceId == msg.msgId
            val voiceLoading = isVoice && controller.loadingVoiceId == msg.msgId
            Row(verticalAlignment = Alignment.Top) {
                if (showTail && !mine) VoiceBubbleTail(bubbleBg, mine = false)
                Column(
                    modifier = Modifier
                        .weight(1f, fill = false)
                        .onGloballyPositioned { bubbleBounds = it.boundsInRoot() }
                        .clip(RoundedCornerShape(14.dp))
                        .background(bubbleBg)
                        .combinedClickable(
                            onClick = {
                                if (selectionMode) {
                                    onToggleSelect()
                                } else {
                                    when {
                                        voiceFile != null -> controller.toggleVoiceMessage(msg.msgId, voiceFile.fileId)
                                        location != null -> openLocation(context, location, controller)
                                    }
                                }
                            },
                            onLongClick = { onLongClick(bubbleBounds) },
                        )
                        .semantics {
                            when {
                                isVoice -> contentDescription = if (voicePlaying) "停止播放" else "播放语音"
                                isImage -> contentDescription = "图片：${msg.payload.file?.name.orEmpty()}"
                                location != null -> contentDescription = "位置：${location.name.ifBlank { location.address.ifBlank { "查看位置" } }}"
                            }
                        }
                        .padding(horizontal = if (plainMedia) 0.dp else 12.dp, vertical = if (plainMedia) 0.dp else 9.dp),
                ) {
                    if (location != null) {
                        LocationMessageCard(location, mine)
                    } else if (msg.payload.text.isNotBlank()) {
                        if (animatedEmojiTokens.isNotEmpty()) {
                            AnimatedEmojiMessage(animatedEmojiTokens, animated = controller.emojiEffectEnabled)
                        } else if (isPureEmojiText(msg.payload.text)) {
                            Text(
                                msg.payload.text.trim(),
                                fontSize = 28.sp,
                                color = palette.text,
                            )
                        } else {
                            Text(
                                msg.payload.text,
                                fontSize = 14.sp,
                                color = palette.text,
                                translate = false,
                            )
                        }
                    }
                    msg.payload.file?.let { file ->
                        when {
                            voice != null -> VoiceMessageBubble(
                                playing = voicePlaying,
                                loading = voiceLoading,
                                durationSec = voice.duration,
                                mine = mine,
                            )
                            file.mime.startsWith("image/") -> ImageMessageContent(controller, file)
                            file.mime.startsWith("video/") -> VideoMessageContent(controller, file)
                            else -> FileMessageCard(file, mine) { controller.openFileRef(file) }
                        }
                    }
                    msg.payload.meetingInvite?.let { invite ->
                        Column(
                            modifier = Modifier
                                .clip(RoundedCornerShape(10.dp))
                                .background(if (mine) Color.White.copy(alpha = 0.65f) else palette.cardAlt)
                                .clickable { controller.navigate("meeting-list") }
                                .padding(10.dp),
                        ) {
                            Text("会议邀请", fontSize = 10.sp, color = palette.primary)
                            Spacer(Modifier.height(3.dp))
                            Text(invite.title, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = palette.text, translate = false)
                            Spacer(Modifier.height(2.dp))
                            Text(formatDateTime(invite.startAt), fontSize = 10.sp, color = palette.sub)
                        }
                    }
                    if (msg.payload.forwardName.isNotBlank()) {
                        Spacer(Modifier.height(4.dp))
                        Text("转发", fontSize = 9.sp, color = palette.muted)
                    }
                }
                if (showTail && mine) VoiceBubbleTail(bubbleBg, mine = true)
            }
            msg.payload.quote?.let { quote ->
                Spacer(Modifier.height(4.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = if (mine) Arrangement.End else Arrangement.Start,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(
                        modifier = Modifier
                            .width(2.dp)
                            .height(16.dp)
                            .clip(RoundedCornerShape(1.dp))
                            .background(palette.muted.copy(alpha = 0.55f)),
                    )
                    Spacer(Modifier.width(6.dp))
                    Text(
                        "${quote.senderName.ifBlank { "成员" }}：${quote.text.replace("\n", " ")}",
                        modifier = Modifier.weight(1f, fill = false),
                        fontSize = 11.5.sp,
                        color = palette.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        translate = false,
                    )
                }
            }
            Spacer(Modifier.height(3.dp))
            Text(formatTime(msg.ts), fontSize = 9.sp, color = palette.muted)
        }
        if (mine) {
            Spacer(Modifier.width(8.dp))
            val myId = controller.me?.id.orEmpty()
            Avatar(
                name = controller.me?.name ?: "我",
                color = controller.me?.avatarColor ?: "",
                size = 34.dp,
                avatar = controller.me?.avatar ?: "",
                modifier = Modifier
                    .clip(RoundedCornerShape(11.dp))
                    .clickable {
                        if (selectionMode) {
                            onToggleSelect()
                        } else if (myId.isNotBlank()) {
                            controller.navigate("contact-profile", myId)
                        }
                    },
            )
        }
        }
    }
}

@Composable
private fun SelectionCircle(selected: Boolean, onToggle: () -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .size(22.dp)
            .clip(CircleShape)
            .background(if (selected) palette.primary else Color.Transparent)
            .border(1.5.dp, if (selected) palette.primary else palette.line, CircleShape)
            .clickable { onToggle() },
        contentAlignment = Alignment.Center,
    ) {
        if (selected) {
            Icon(Icons.Rounded.Check, contentDescription = "已选择", tint = Color.White, modifier = Modifier.size(14.dp))
        }
    }
}

@Composable
private fun VoiceMessageBubble(
    playing: Boolean,
    loading: Boolean,
    durationSec: Int,
    mine: Boolean,
) {
    val palette = LocalPalette.current
    val contentColor = if (mine) palette.primary else palette.text
    Row(
        modifier = Modifier.padding(vertical = 1.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AnimatedVoiceIcon(
            active = playing || loading,
            tint = contentColor,
            modifier = Modifier.size(22.dp),
        )
        Spacer(Modifier.width(8.dp))
        Text(
            "${maxOf(1, durationSec)}\"",
            fontSize = 15.sp,
            fontWeight = FontWeight.Medium,
            color = contentColor,
        )
    }
}

@Composable
private fun AnimatedVoiceIcon(
    active: Boolean,
    tint: Color,
    modifier: Modifier = Modifier,
) {
    val transition = rememberInfiniteTransition(label = "voice-wave")
    val phase by transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 900, easing = LinearEasing),
        ),
        label = "voice-phase",
    )
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        val stroke = Stroke(width = w * 0.07f, cap = StrokeCap.Round)
        drawCircle(
            color = tint,
            radius = w * 0.11f,
            center = Offset(w * 0.15f, h * 0.50f),
        )
        val center = Offset(w * 0.24f, h * 0.50f)
        for (i in 0..2) {
            val alpha = if (active) {
                val wavePhase = (phase + i * 0.22f) % 1f
                0.25f + 0.75f * ((sin(wavePhase * 2f * PI).toFloat() + 1f) / 2f)
            } else {
                0.95f - i * 0.2f
            }
            val radius = w * (0.20f + i * 0.16f)
            drawArc(
                color = tint.copy(alpha = alpha),
                startAngle = -48f,
                sweepAngle = 96f,
                useCenter = false,
                topLeft = Offset(center.x - radius, center.y - radius),
                size = Size(radius * 2f, radius * 2f),
                style = stroke,
            )
        }
    }
}

@Composable
private fun VoiceBubbleTail(color: Color, mine: Boolean) {
    Canvas(
        modifier = Modifier
            .padding(top = 12.dp)
            .size(width = 5.dp, height = 12.dp),
    ) {
        val path = Path().apply {
            if (mine) {
                moveTo(0f, 0f)
                lineTo(size.width, size.height / 2f)
                lineTo(0f, size.height)
            } else {
                moveTo(size.width, 0f)
                lineTo(0f, size.height / 2f)
                lineTo(size.width, size.height)
            }
            close()
        }
        drawPath(path, color)
    }
}

private data class VideoThumb(val bitmap: Bitmap, val durationMs: Long)

private val videoThumbCache = object : android.util.LruCache<String, VideoThumb>(16) {}

private fun loadVideoThumb(controller: AppController, fileId: String): VideoThumb? {
    val url = kotlinx.coroutines.runBlocking { controller.resolveDownloadUrl(fileId) } ?: return null
    val retriever = MediaMetadataRetriever()
    return try {
        retriever.setDataSource(url)
        val duration = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)
            ?.toLongOrNull() ?: 0L
        val frame = retriever.getFrameAtTime(100_000, MediaMetadataRetriever.OPTION_CLOSEST_SYNC)
            ?: retriever.frameAtTime
        if (frame == null) return null
        val scale = minOf(360f / frame.width, 480f / frame.height, 1f)
        val bmp = if (scale < 1f) {
            Bitmap.createScaledBitmap(frame, (frame.width * scale).toInt(), (frame.height * scale).toInt(), true)
                .also { if (it !== frame) frame.recycle() }
        } else frame
        VideoThumb(bmp, duration)
    } catch (_: Exception) {
        null
    } finally {
        runCatching { retriever.release() }
    }
}

private fun formatVideoDuration(ms: Long): String {
    if (ms <= 0) return ""
    val total = (ms / 1000).coerceAtLeast(1)
    val h = total / 3600
    val m = (total % 3600) / 60
    val s = total % 60
    return if (h > 0) String.format(Locale.US, "%d:%02d:%02d", h, m, s)
    else String.format(Locale.US, "%02d:%02d", m, s)
}

@Composable
private fun VideoMessageContent(controller: AppController, file: FileRef) {
    var showPlayer by remember(file.fileId) { mutableStateOf(false) }
    var thumb by remember(file.fileId) { mutableStateOf(videoThumbCache.get(file.fileId)) }
    LaunchedEffect(file.fileId) {
        if (thumb != null) return@LaunchedEffect
        val loaded = withContext(Dispatchers.IO) { loadVideoThumb(controller, file.fileId) }
        if (loaded != null) {
            videoThumbCache.put(file.fileId, loaded)
            thumb = loaded
        }
    }
    Box(
        modifier = Modifier
            .width(180.dp)
            .height(112.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(Color(0xFF1C1D22))
            .clickable { showPlayer = true },
        contentAlignment = Alignment.Center,
    ) {
        thumb?.let { t ->
            Image(
                bitmap = t.bitmap.asImageBitmap(),
                contentDescription = null,
                contentScale = ContentScale.Crop,
                modifier = Modifier.fillMaxSize(),
            )
        }
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(CircleShape)
                .background(Color.Black.copy(alpha = 0.45f)),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                Icons.Rounded.PlayArrow,
                contentDescription = "播放视频",
                tint = Color.White,
                modifier = Modifier.size(28.dp),
            )
        }
        val duration = formatVideoDuration(thumb?.durationMs ?: 0L)
        if (duration.isNotBlank()) {
            Text(
                duration,
                fontSize = 10.sp,
                color = Color.White,
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .padding(6.dp)
                    .clip(RoundedCornerShape(4.dp))
                    .background(Color.Black.copy(alpha = 0.55f))
                    .padding(horizontal = 6.dp, vertical = 2.dp),
            )
        }
    }
    if (showPlayer) {
        VideoPlayerDialog(controller, file) { showPlayer = false }
    }
}

@Composable
private fun VideoPlayerDialog(controller: AppController, file: FileRef, onDismiss: () -> Unit) {
    var url by remember(file.fileId) { mutableStateOf<String?>(null) }
    var loading by remember(file.fileId) { mutableStateOf(true) }
    var error by remember(file.fileId) { mutableStateOf<String?>(null) }
    LaunchedEffect(file.fileId) {
        val resolved = controller.resolveDownloadUrl(file.fileId)
        if (resolved == null) {
            error = "视频加载失败"
        } else {
            url = resolved
        }
        loading = false
    }
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(Color.Black),
            contentAlignment = Alignment.Center,
        ) {
            val videoUrl = url
            when {
                loading -> CircularProgressIndicator(color = Color.White, strokeWidth = 2.dp)
                error != null -> Text(error ?: "视频加载失败", fontSize = 13.sp, color = Color.White)
                videoUrl != null -> AndroidView(
                    factory = { ctx ->
                        VideoView(ctx).apply {
                            val mc = MediaController(ctx)
                            mc.setAnchorView(this)
                            setMediaController(mc)
                            setVideoPath(videoUrl)
                            setOnPreparedListener { mp ->
                                mp.isLooping = false
                                start()
                            }
                            setOnErrorListener { _, _, _ ->
                                error = "视频播放失败"
                                true
                            }
                        }
                    },
                    modifier = Modifier.fillMaxSize(),
                )
            }
            IconButton(
                onClick = onDismiss,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(10.dp),
            ) {
                Icon(Icons.Rounded.Close, contentDescription = "关闭", tint = Color.White)
            }
        }
    }
}

@Composable
private fun FileMessageCard(file: FileRef, mine: Boolean, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(if (mine) Color.White.copy(alpha = 0.65f) else palette.cardAlt)
            .clickable { onClick() }
            .padding(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(34.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(palette.primarySoft),
            contentAlignment = Alignment.Center,
        ) {
            Text("文件", fontSize = 10.sp, color = palette.primary)
        }
        Spacer(Modifier.width(8.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(file.name, fontSize = 12.sp, color = palette.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(formatSize(file.size), fontSize = 10.sp, color = palette.sub)
        }
    }
}

private data class LocationOption(
    val name: String,
    val address: String,
    val lat: Double,
    val lng: Double,
)

private const val GCJ_A = 6378245.0
private const val GCJ_EE = 0.00669342162296594323

private fun outOfChina(lat: Double, lng: Double): Boolean =
    lng < 72.004 || lng > 137.8347 || lat < 0.8293 || lat > 55.8271

private fun transformLat(x: Double, y: Double): Double {
    var ret = -100.0 + 2.0 * x + 3.0 * y + 0.2 * y * y + 0.1 * x * y + 0.2 * sqrt(abs(x))
    ret += (20.0 * sin(6.0 * x * PI) + 20.0 * sin(2.0 * x * PI)) * 2.0 / 3.0
    ret += (20.0 * sin(y * PI) + 40.0 * sin(y / 3.0 * PI)) * 2.0 / 3.0
    ret += (160.0 * sin(y / 12.0 * PI) + 320.0 * sin(y * PI / 30.0)) * 2.0 / 3.0
    return ret
}

private fun transformLng(x: Double, y: Double): Double {
    var ret = 300.0 + x + 2.0 * y + 0.1 * x * x + 0.1 * x * y + 0.1 * sqrt(abs(x))
    ret += (20.0 * sin(6.0 * x * PI) + 20.0 * sin(2.0 * x * PI)) * 2.0 / 3.0
    ret += (20.0 * sin(x * PI) + 40.0 * sin(x / 3.0 * PI)) * 2.0 / 3.0
    ret += (150.0 * sin(x / 12.0 * PI) + 300.0 * sin(x / 30.0 * PI)) * 2.0 / 3.0
    return ret
}

private fun wgs84ToGcj02(lat: Double, lng: Double): Pair<Double, Double> {
    if (outOfChina(lat, lng)) return lat to lng
    var dLat = transformLat(lng - 105.0, lat - 35.0)
    var dLng = transformLng(lng - 105.0, lat - 35.0)
    val radLat = lat / 180.0 * PI
    var magic = sin(radLat)
    magic = 1 - GCJ_EE * magic * magic
    val sqrtMagic = sqrt(magic)
    dLat = (dLat * 180.0) / ((GCJ_A * (1 - GCJ_EE)) / (magic * sqrtMagic) * PI)
    dLng = (dLng * 180.0) / (GCJ_A / sqrtMagic * cos(radLat) * PI)
    return (lat + dLat) to (lng + dLng)
}

private fun gcj02ToWgs84(lat: Double, lng: Double): Pair<Double, Double> {
    if (outOfChina(lat, lng)) return lat to lng
    var wLat = lat
    var wLng = lng
    repeat(4) {
        val gcj = wgs84ToGcj02(wLat, wLng)
        wLat += lat - gcj.first
        wLng += lng - gcj.second
    }
    return wLat to wLng
}

private const val RECALL_WINDOW_MS = 2 * 60 * 1000L

/** 与服务端一致：仅本人发送、未撤回且 2 分钟内的消息可撤回 */
private fun isRecallable(msg: ChatMessage, meId: String?): Boolean {
    if (meId == null || msg.senderId != meId) return false
    if (msg.pending || msg.failed || msg.ts <= 0L) return false
    if (msg.payload.recallMsgId.isNotBlank()) return false
    return System.currentTimeMillis() - msg.ts <= RECALL_WINDOW_MS
}

@Suppress("DEPRECATION")
private fun reverseGeocodeLocation(
    context: Context,
    lat: Double,
    lng: Double,
    fallbackName: String = "当前位置",
): List<LocationOption> {
    val coord = String.format(Locale.CHINA, "%.6f, %.6f", lat, lng)
    val fallback = LocationOption(fallbackName, coord, lat, lng)
    return runCatching {
        if (!Geocoder.isPresent()) return@runCatching listOf(fallback)
        val geocoder = Geocoder(context, Locale.getDefault())
        val results = geocoder.getFromLocation(lat, lng, 5).orEmpty()
        val options = results.mapNotNull { addr ->
            val name = addr.featureName?.takeIf { it.isNotBlank() }
                ?: addr.thoroughfare?.takeIf { it.isNotBlank() }
                ?: ""
            val address = addr.getAddressLine(0)?.takeIf { it.isNotBlank() }
                ?: listOfNotNull(
                    addr.adminArea,
                    addr.locality,
                    addr.subLocality,
                    addr.thoroughfare,
                    addr.subThoroughfare,
                ).joinToString("")
            if (name.isBlank() && address.isBlank()) {
                null
            } else {
                LocationOption(name.ifBlank { address }, address, lat, lng)
            }
        }.distinctBy { it.name to it.address }
        options.ifEmpty { listOf(fallback) }
    }.getOrElse { listOf(fallback) }
}

private fun openLocation(context: Context, location: LocationPayload, controller: AppController) {
    val label = location.name.ifBlank { location.address.ifBlank { "位置" } }
    val geo = Uri.parse("geo:${location.lat},${location.lng}?q=${location.lat},${location.lng}(${Uri.encode(label)})")
    val geoIntent = Intent(Intent.ACTION_VIEW, geo)
    val started = runCatching { context.startActivity(geoIntent) }.isSuccess
    if (!started) {
        val gcj = wgs84ToGcj02(location.lat, location.lng)
        val web = Intent(
            Intent.ACTION_VIEW,
            Uri.parse("https://uri.amap.com/marker?position=${gcj.second},${gcj.first}&name=${Uri.encode(label)}"),
        )
        val webStarted = runCatching { context.startActivity(Intent.createChooser(web, "选择打开方式")) }.isSuccess
        if (!webStarted) controller.showNotice("未找到可打开地图的应用")
    }
}

@Composable
private fun LocationPickerDialog(
    initial: LocationOption,
    onDismiss: () -> Unit,
    onSend: (LocationOption) -> Unit,
) {
    val context = LocalContext.current
    val palette = LocalPalette.current
    val scope = rememberCoroutineScope()

    DisposableEffect(initial) {
        val initWgs = gcj02ToWgs84(initial.lat, initial.lng)
        var currentName = initial.name
        var currentAddress = initial.address
        var currentLat = initWgs.first
        var currentLng = initWgs.second
        var geocodeJob: Job? = null

        val dialog = android.app.Dialog(context, android.R.style.Theme_Translucent_NoTitleBar)
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE)
        val webView = WebView(context)
        fun confirmSend(option: LocationOption) {
            Handler(Looper.getMainLooper()).post {
                android.app.AlertDialog.Builder(context)
                    .setTitle("发送位置")
                    .setMessage("确认发送“${option.name}”？\n${option.address}")
                    .setPositiveButton("发送") { _, _ -> onSend(option) }
                    .setNegativeButton("取消", null)
                    .show()
            }
        }

        val bridge = object {
            @JavascriptInterface
            fun onCenterChanged(lat: String, lng: String) {
                val la = lat.toDoubleOrNull() ?: return
                val ln = lng.toDoubleOrNull() ?: return
                if (!isValidCoordinate(la, ln)) return
                Handler(Looper.getMainLooper()).post {
                    // 地图回调为 GCJ-02，反向解析与消息载荷统一使用 WGS-84
                    val wgs = gcj02ToWgs84(la, ln)
                    val wLat = wgs.first
                    val wLng = wgs.second
                    currentLat = wLat
                    currentLng = wLng
                    val coord = String.format(Locale.CHINA, "%.6f, %.6f", wLat, wLng)
                    currentName = "选定位置"
                    currentAddress = coord
                    webView.evaluateJavascript("window.setGeocoding && window.setGeocoding(true)", null)
                    geocodeJob?.cancel()
                    geocodeJob = scope.launch {
                        delay(350)
                        val option = withContext(Dispatchers.IO) {
                            reverseGeocodeLocation(context, wLat, wLng, "选定位置").firstOrNull()
                        }
                        val name = option?.name ?: "选定位置"
                        val address = option?.address ?: coord
                        currentName = name
                        currentAddress = address
                        webView.evaluateJavascript(
                            "window.setAddress && window.setAddress(${JSONObject.quote(name)}, ${JSONObject.quote(address)})",
                            null,
                        )
                    }
                }
            }

            @JavascriptInterface
            fun onSend(lat: String, lng: String) {
                val la = lat.toDoubleOrNull() ?: return
                val ln = lng.toDoubleOrNull() ?: return
                if (!isValidCoordinate(la, ln)) return
                Handler(Looper.getMainLooper()).post {
                    val wgs = gcj02ToWgs84(la, ln)
                    val wLat = wgs.first
                    val wLng = wgs.second
                    if (!isValidCoordinate(wLat, wLng)) return@post
                    val coord = String.format(Locale.CHINA, "%.6f, %.6f", wLat, wLng)
                    if (currentName != "选定位置" && currentName.isNotBlank()) {
                        confirmSend(LocationOption(currentName, currentAddress, wLat, wLng))
                        return@post
                    }
                    // 发送前确保按最终坐标完成一次反向解析，避免使用占位名称
                    geocodeJob?.cancel()
                    geocodeJob = scope.launch {
                        val option = withContext(Dispatchers.IO) {
                            reverseGeocodeLocation(context, wLat, wLng, "选定位置").firstOrNull()
                        }
                        val name = option?.name ?: "选定位置"
                        val address = option?.address ?: coord
                        confirmSend(LocationOption(name, address, wLat, wLng))
                    }
                }
            }

            @JavascriptInterface
            fun onCancel() {
                Handler(Looper.getMainLooper()).post { dialog.dismiss() }
            }
        }

        webView.apply {
            settings.javaScriptEnabled = true
            settings.domStorageEnabled = false
            settings.setSupportZoom(false)
            settings.builtInZoomControls = false
            settings.displayZoomControls = false
            settings.javaScriptCanOpenWindowsAutomatically = false
            settings.setSupportMultipleWindows(false)
            settings.mixedContentMode = android.webkit.WebSettings.MIXED_CONTENT_NEVER_ALLOW
            settings.allowFileAccess = false
            settings.allowContentAccess = false
            @Suppress("DEPRECATION")
            settings.allowFileAccessFromFileURLs = false
            @Suppress("DEPRECATION")
            settings.allowUniversalAccessFromFileURLs = false
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView?, request: WebResourceRequest?): Boolean = true
                @Suppress("DEPRECATION")
                override fun shouldOverrideUrlLoading(view: WebView?, url: String?): Boolean = true
                override fun shouldInterceptRequest(view: WebView?, request: WebResourceRequest?): WebResourceResponse? {
                    val uri = request?.url ?: return blockedResponse()
                    if (request.isForMainFrame && uri.scheme == "data" && uri.schemeSpecificPart.startsWith("text/html")) {
                        return null
                    }
                    val host = uri.host.orEmpty()
                    val allowed = uri.scheme == "https" && (
                        host == "www.amap.com" ||
                            host.matches(Regex("webrd0[1-4]\\.is\\.autonavi\\.com"))
                        )
                    return if (allowed) null else blockedResponse()
                }
                override fun onPageFinished(view: WebView?, url: String?) {
                    if (url?.startsWith("https://www.amap.com/") != true) return
                    view?.evaluateJavascript(
                        "window.setAddress && window.setAddress(${JSONObject.quote(initial.name)}, ${JSONObject.quote(initial.address)})",
                        null,
                    )
                }
            }
            setBackgroundColor(AndroidColor.TRANSPARENT)
            addJavascriptInterface(bridge, "AndroidBridge")
            val html = context.resources.openRawResource(R.raw.location_picker)
                .bufferedReader()
                .use { it.readText() }
                .replace("__LAT__", initial.lat.toString())
                .replace("__LNG__", initial.lng.toString())
                .replace("__CARD__", colorHex(palette.card))
                .replace("__TEXT__", colorHex(palette.text))
                .replace("__SUB__", colorHex(palette.sub))
                .replace("__PRIMARY__", colorHex(palette.primary))
            loadDataWithBaseURL("https://www.amap.com/", html, "text/html", "utf-8", null)
        }
        dialog.setContentView(
            webView,
            ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT),
        )
        dialog.setOnDismissListener { onDismiss() }
        dialog.window?.apply {
            setBackgroundDrawable(ColorDrawable(AndroidColor.TRANSPARENT))
            setDimAmount(0.35f)
            addFlags(WindowManager.LayoutParams.FLAG_DIM_BEHIND)
        }
        dialog.show()
        dialog.window?.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)

        onDispose {
            geocodeJob?.cancel()
            dialog.setOnDismissListener(null)
            dialog.dismiss()
            webView.destroy()
        }
    }
}

private fun colorHex(color: Color): String = String.format("#%06X", 0xFFFFFF and color.toArgb())

private fun isValidCoordinate(lat: Double, lng: Double): Boolean =
    lat.isFinite() && lng.isFinite() && lat in -90.0..90.0 && lng in -180.0..180.0

private fun blockedResponse(): WebResourceResponse =
    WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

@Composable
private fun LocationMessageCard(location: LocationPayload, mine: Boolean) {
    val palette = LocalPalette.current
    val contentColor = palette.text
    val subColor = palette.sub
    Column(modifier = Modifier.width(210.dp)) {
        Text("位置", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = contentColor)
        if (location.name.isNotBlank() || location.address.isNotBlank()) {
            Spacer(Modifier.height(2.dp))
            Text(
                location.name.ifBlank { location.address },
                fontSize = 12.sp,
                color = subColor,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (location.name.isNotBlank() && location.address.isNotBlank() && location.address != location.name) {
                Text(
                    location.address,
                    fontSize = 10.sp,
                    color = subColor,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        Spacer(Modifier.height(8.dp))
        LocationMapPreview(modifier = Modifier.fillMaxWidth().height(110.dp))
    }
}

@Composable
private fun LocationMapPreview(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier.clip(RoundedCornerShape(8.dp)).background(Color(0xFFEDF3F8))) {
        val w = size.width
        val h = size.height
        drawRoundRect(
            color = Color(0xFFCDEBCB),
            topLeft = Offset(w * 0.66f, h * 0.08f),
            size = Size(w * 0.27f, h * 0.28f),
            cornerRadius = CornerRadius(w * 0.03f, w * 0.03f),
        )
        val river = Path().apply {
            moveTo(w * 0.08f, 0f)
            cubicTo(w * 0.16f, h * 0.35f, w * 0.05f, h * 0.6f, w * 0.18f, h)
            lineTo(w * 0.30f, h)
            cubicTo(w * 0.16f, h * 0.62f, w * 0.26f, h * 0.35f, w * 0.18f, 0f)
            close()
        }
        drawPath(river, Color(0xFFA9D6F5))
        val road = Color.White
        drawLine(road, Offset(0f, h * 0.42f), Offset(w, h * 0.36f), strokeWidth = w * 0.028f)
        drawLine(road, Offset(0f, h * 0.72f), Offset(w, h * 0.68f), strokeWidth = w * 0.02f)
        drawLine(road, Offset(w * 0.52f, 0f), Offset(w * 0.48f, h), strokeWidth = w * 0.024f)
        drawLine(road, Offset(w * 0.80f, 0f), Offset(w * 0.84f, h), strokeWidth = w * 0.016f)
        val cx = w * 0.5f
        val cy = h * 0.42f
        drawCircle(Color(0x22000000), radius = w * 0.04f, center = Offset(cx, cy + h * 0.14f))
        drawLine(Color(0xFF18A96B), Offset(cx, cy), Offset(cx, cy + h * 0.2f), strokeWidth = w * 0.016f, cap = StrokeCap.Round)
        drawCircle(Color(0xFF18A96B), radius = w * 0.052f, center = Offset(cx, cy))
        drawCircle(Color.White, radius = w * 0.02f, center = Offset(cx, cy))
    }
}

@Composable
private fun ImageMessageContent(controller: AppController, file: FileRef) {
    val palette = LocalPalette.current
    var bitmap by remember(file.fileId) { mutableStateOf<Bitmap?>(null) }
    var failed by remember(file.fileId) { mutableStateOf(false) }
    var showFull by remember { mutableStateOf(false) }
    LaunchedEffect(file.fileId) {
        failed = false
        val url = controller.resolveDownloadUrl(file.fileId)
        if (url == null) {
            failed = true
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
        if (loaded != null) bitmap = loaded else failed = true
    }
    val ratio = bitmap?.let {
        (it.width.toFloat() / it.height.coerceAtLeast(1).toFloat()).coerceIn(0.72f, 1.6f)
    } ?: 1.25f
    Box(
        modifier = Modifier
            .width(180.dp)
            .aspectRatio(ratio)
            .clip(RoundedCornerShape(10.dp))
            .background(if (bitmap != null) Color.Transparent else palette.cardAlt)
            .clickable(enabled = bitmap != null) { showFull = true },
        contentAlignment = Alignment.Center,
    ) {
        val bmp = bitmap
        when {
            bmp != null -> Image(
                bitmap = bmp.asImageBitmap(),
                contentDescription = file.name,
                modifier = Modifier.fillMaxSize(),
                contentScale = ContentScale.Crop,
            )
            failed -> Text("图片加载失败", fontSize = 11.sp, color = palette.sub)
            else -> Row(verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(modifier = Modifier.size(14.dp), strokeWidth = 2.dp, color = palette.sub)
                Spacer(Modifier.width(6.dp))
                Text("图片加载中…", fontSize = 11.sp, color = palette.sub)
            }
        }
    }
    if (showFull) {
        val bmp = bitmap
        if (bmp != null) {
            Dialog(
                onDismissRequest = { showFull = false },
                properties = DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color.Black)
                        .clickable { showFull = false },
                    contentAlignment = Alignment.Center,
                ) {
                    Image(
                        bitmap = bmp.asImageBitmap(),
                        contentDescription = file.name,
                        modifier = Modifier.fillMaxSize(),
                        contentScale = ContentScale.Fit,
                    )
                }
            }
        }
    }
}

@Composable
fun ChatSettingsScreen(controller: AppController, convId: String) {
    val palette = LocalPalette.current
    val conv = controller.conversationById(convId)
    val meId = controller.me?.id
    var showRename by remember { mutableStateOf(false) }
    var showAnnouncement by remember { mutableStateOf(false) }
    var renameText by remember { mutableStateOf("") }
    var announcementText by remember { mutableStateOf("") }
    var selectedMember by remember { mutableStateOf<UserSummary?>(null) }
    var muted by remember { mutableStateOf(false) }
    var pinned by remember { mutableStateOf(true) }

    LaunchedEffect(Unit) {
        if (controller.conversations.isEmpty()) controller.loadConversations()
        if (controller.users.isEmpty()) controller.loadContacts()
    }

    ScreenShell(
        title = if (conv?.isGroup == true) "群聊设置" else "聊天信息",
        onBack = { controller.back() },
    ) {
        if (conv == null) {
            EmptyState("会话不存在或已退出")
            return@ScreenShell
        }
        Column(modifier = Modifier.padding(start = 14.dp, end = 14.dp, top = 4.dp, bottom = 18.dp)) {
            if (conv.isGroup) {
                SectionCard {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                renameText = conv.name
                                showRename = true
                            },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("群名称", fontSize = 11.sp, color = palette.muted)
                            Spacer(Modifier.height(2.dp))
                            Text(
                                conv.name,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.Bold,
                                color = palette.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Icon(Icons.Rounded.Edit, contentDescription = "修改群名称", tint = palette.muted, modifier = Modifier.size(16.dp))
                    }
                    Box(modifier = Modifier.fillMaxWidth().padding(vertical = 12.dp).height(1.dp).background(palette.line))
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clickable {
                                announcementText = conv.announcement
                                showAnnouncement = true
                            },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("群公告", fontSize = 11.sp, color = palette.muted)
                            Spacer(Modifier.height(3.dp))
                            Text(
                                conv.announcement.ifBlank { "未设置" },
                                fontSize = 11.5.sp,
                                color = if (conv.announcement.isBlank()) palette.muted else palette.sub,
                                lineHeight = 17.sp,
                                maxLines = 4,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Spacer(Modifier.width(8.dp))
                        Icon(Icons.Rounded.ChevronRight, contentDescription = "编辑群公告", tint = palette.muted, modifier = Modifier.size(16.dp))
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth().padding(start = 2.dp, end = 2.dp, top = 16.dp, bottom = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("群成员", fontSize = 12.5.sp, fontWeight = FontWeight.Bold, color = palette.text, modifier = Modifier.weight(1f))
                    Text("${conv.members.size} 人", fontSize = 11.sp, color = palette.muted)
                    Spacer(Modifier.width(2.dp))
                    Icon(Icons.Rounded.ChevronRight, contentDescription = "邀请成员", tint = palette.muted, modifier = Modifier.size(14.dp))
                }
                SectionCard {
                    val members = conv.members.map { uid ->
                        controller.userById(uid) ?: UserSummary(uid, uid, if (uid == meId) "我" else uid, "")
                    }
                    val cells: List<UserSummary?> = members + listOf(null)
                    Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                        cells.chunked(4).forEach { rowCells ->
                            Row(modifier = Modifier.fillMaxWidth()) {
                                rowCells.forEach { member ->
                                    if (member == null) {
                                        Column(
                                            modifier = Modifier
                                                .weight(1f)
                                                .clickable { controller.navigate("add-contact", "invite:${conv.id}") },
                                            horizontalAlignment = Alignment.CenterHorizontally,
                                        ) {
                                            Box(
                                                modifier = Modifier
                                                    .size(34.dp)
                                                    .drawBehind {
                                                        drawRoundRect(
                                                            color = palette.muted.copy(alpha = 0.6f),
                                                            cornerRadius = CornerRadius(11.dp.toPx()),
                                                            style = Stroke(
                                                                width = 1.dp.toPx(),
                                                                pathEffect = PathEffect.dashPathEffect(floatArrayOf(4.dp.toPx(), 4.dp.toPx())),
                                                            ),
                                                        )
                                                    },
                                                contentAlignment = Alignment.Center,
                                            ) {
                                                Icon(Icons.Rounded.Add, contentDescription = "添加成员", tint = palette.muted, modifier = Modifier.size(16.dp))
                                            }
                                            Spacer(Modifier.height(4.dp))
                                            Text("添加", fontSize = 11.sp, color = palette.muted)
                                        }
                                    } else {
                                        Column(
                                            modifier = Modifier
                                                .weight(1f)
                                                .clickable { selectedMember = member },
                                            horizontalAlignment = Alignment.CenterHorizontally,
                                        ) {
                                            Avatar(member.name, member.avatarColor, 34.dp, presence = controller.presence[member.id], avatar = member.avatar)
                                            Spacer(Modifier.height(4.dp))
                                            Text(
                                                member.name,
                                                fontSize = 11.sp,
                                                color = palette.muted,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                }
                                repeat(4 - rowCells.size) { Spacer(Modifier.weight(1f)) }
                            }
                        }
                    }
                }
                Text(
                    "消息设置",
                    fontSize = 11.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.sub,
                    modifier = Modifier.padding(start = 2.dp, top = 16.dp, bottom = 6.dp),
                )
                SectionCard(padding = 0.dp) {
                    PrototypeSettingRow(
                        icon = Icons.Rounded.Notifications,
                        title = "消息免打扰",
                        subtitle = "关闭本群消息提醒",
                        trailing = { PrototypeSwitch(muted) { muted = it } },
                    )
                    PrototypeSettingRow(
                        icon = Icons.Rounded.PushPin,
                        title = "置顶聊天",
                        subtitle = "在消息列表顶部显示",
                        trailing = { PrototypeSwitch(pinned) { pinned = it } },
                    )
                    PrototypeSettingRow(
                        icon = Icons.Rounded.Search,
                        title = "查找聊天记录",
                        subtitle = "搜索群内消息与文件",
                        onClick = { controller.navigate("search") },
                        trailing = { Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp)) },
                        showDivider = false,
                    )
                }
                Spacer(Modifier.height(16.dp))
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(44.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(palette.redSoft)
                        .clickable { controller.leaveGroup(conv.id) },
                    contentAlignment = Alignment.Center,
                ) {
                    Text("退出群聊", color = palette.red, fontSize = 13.5.sp, fontWeight = FontWeight.Bold)
                }
            } else {
                val peer = controller.userById(conv.members.firstOrNull { it != meId })
                val peerDesc = listOf(peer?.department.orEmpty(), peer?.title.orEmpty()).filter { it.isNotBlank() }.joinToString(" · ")
                SectionCard(onClick = { peer?.let { controller.navigate("contact-profile", it.id) } }) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Avatar(peer?.name ?: "聊天", peer?.avatarColor ?: "", 52.dp, presence = controller.presence[peer?.id], avatar = peer?.avatar ?: "")
                        Spacer(Modifier.width(12.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(peer?.name ?: "联系人", fontSize = 17.sp, fontWeight = FontWeight.Bold, color = palette.text)
                            if (peerDesc.isNotBlank()) {
                                Spacer(Modifier.height(3.dp))
                                Text(peerDesc, fontSize = 12.sp, color = palette.sub)
                            }
                        }
                        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                    }
                }
                Spacer(Modifier.height(12.dp))
                SectionCard(padding = 0.dp) {
                    PrototypeSettingRow(
                        icon = Icons.Rounded.PersonAdd,
                        title = "查看联系人资料",
                        subtitle = peerDesc.ifBlank { "查看个人资料" },
                        onClick = { peer?.let { controller.navigate("contact-profile", it.id) } },
                        trailing = { Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp)) },
                        showDivider = false,
                    )
                }
            }
        }
    }

    if (showRename) {
        AlertDialog(
            onDismissRequest = { showRename = false },
            title = { Text("修改群名称") },
            text = { AppTextField(value = renameText, onValueChange = { renameText = it }, placeholder = "群名称") },
            confirmButton = {
                TextButton(onClick = {
                    if (renameText.isNotBlank()) controller.renameGroup(convId, renameText.trim())
                    showRename = false
                }) { Text("保存") }
            },
            dismissButton = { TextButton(onClick = { showRename = false }) { Text("取消") } },
        )
    }
    if (showAnnouncement) {
        AlertDialog(
            onDismissRequest = { showAnnouncement = false },
            title = { Text("编辑群公告") },
            text = {
                AppTextField(
                    value = announcementText,
                    onValueChange = { announcementText = it },
                    placeholder = "输入群公告",
                    singleLine = false,
                    minLines = 4,
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    controller.setAnnouncement(convId, announcementText.trim().ifBlank { null })
                    showAnnouncement = false
                }) { Text("保存") }
            },
            dismissButton = { TextButton(onClick = { showAnnouncement = false }) { Text("取消") } },
        )
    }
    selectedMember?.let { member ->
        val isOwner = conv?.owner == meId
        val isAdmin = conv?.admins?.contains(member.id) == true
        val roleLabel = when {
            conv?.owner == member.id -> "群主"
            isAdmin -> "管理员"
            else -> "群成员"
        }
        AlertDialog(
            onDismissRequest = { selectedMember = null },
            title = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Avatar(member.name, member.avatarColor, 34.dp, presence = controller.presence[member.id], avatar = member.avatar)
                    Spacer(Modifier.width(10.dp))
                    Column {
                        Text(member.name, fontSize = 15.sp, fontWeight = FontWeight.Bold, color = palette.text)
                        Text(roleLabel, fontSize = 11.sp, color = palette.muted)
                    }
                }
            },
            text = {
                Column {
                    val canManage = (isOwner && member.id != meId) ||
                        (member.id != meId && (isOwner || conv?.admins?.contains(meId) == true))
                    PrototypeActionRow(Icons.Rounded.PersonAdd, "查看资料", showDivider = canManage) {
                        selectedMember = null
                        controller.navigate("contact-profile", member.id)
                    }
                    if (isOwner && member.id != meId) {
                        PrototypeActionRow(Icons.Rounded.Shield, if (isAdmin) "取消管理员" else "设为管理员") {
                            controller.setGroupAdmin(convId, member.id, !isAdmin)
                            selectedMember = null
                        }
                        PrototypeActionRow(Icons.Rounded.Star, "转让群主") {
                            controller.transferOwner(convId, member.id)
                            selectedMember = null
                        }
                    }
                    if (member.id != meId && (isOwner || conv?.admins?.contains(meId) == true)) {
                        PrototypeActionRow(Icons.Rounded.Delete, "移出群聊", danger = true, showDivider = false) {
                            controller.removeMember(convId, member.id)
                            selectedMember = null
                        }
                    }
                }
            },
            confirmButton = { TextButton(onClick = { selectedMember = null }) { Text("关闭") } },
        )
    }
}

@Composable
fun ForwardSheetScreen(controller: AppController, arg: String?) {
    val palette = LocalPalette.current
    val parts = arg?.split("|", limit = 2).orEmpty()
    val convId = parts.getOrNull(0) ?: ""
    val msgIds = (parts.getOrNull(1) ?: "").split(",").filter { it.isNotBlank() }
    val messages = msgIds.mapNotNull { id ->
        controller.messages[convId]?.firstOrNull { it.msgId == id }
    }
    var query by remember { mutableStateOf("") }
    var selected by remember { mutableStateOf(setOf<String>()) }
    LaunchedEffect(Unit) { if (controller.conversations.isEmpty()) controller.loadConversations() }

    val keyword = query.trim()
    val targets = controller.conversations.filter { conv ->
        if (keyword.isEmpty()) {
            true
        } else {
            val peer = if (conv.isGroup) null else controller.userById(conv.members.firstOrNull { it != controller.me?.id })
            val title = if (conv.isGroup) conv.name else (peer?.name ?: conv.name)
            title.contains(keyword, true) ||
                peer?.department?.contains(keyword, true) == true ||
                peer?.username?.contains(keyword, true) == true
        }
    }

    ScreenShell(title = "转发消息", onBack = { controller.back() }, scrollable = false) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .clip(RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp))
                .background(palette.card)
                .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 18.dp),
        ) {
            PrototypeSheetHandle()
            Text("转发到", fontSize = 15.sp, fontWeight = FontWeight.Bold, color = palette.text)
            Spacer(Modifier.height(4.dp))
            Text(
                if (messages.size > 1) {
                    "将转发 ${messages.size} 条消息 · 已选择 ${selected.size} 个会话"
                } else {
                    "已选择 ${selected.size} 个会话"
                },
                fontSize = 11.sp,
                color = palette.muted,
            )
            Spacer(Modifier.height(12.dp))
            PrototypeSearchField(
                value = query,
                onValueChange = { query = it },
                placeholder = "搜索联系人或群聊",
            )
            Spacer(Modifier.height(10.dp))
            Box(modifier = Modifier.fillMaxWidth().weight(1f)) {
                when {
                    messages.isEmpty() -> EmptyState("消息不存在或已撤回")
                    targets.isEmpty() -> EmptyState(if (keyword.isEmpty()) "暂无可转发的会话" else "未找到匹配的联系人或群聊")
                    else -> Column(modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
                        targets.forEachIndexed { index, conv ->
                            val peer = if (conv.isGroup) null else controller.userById(conv.members.firstOrNull { it != controller.me?.id })
                            val title = if (conv.isGroup) conv.name else (peer?.name ?: conv.name)
                            val checked = selected.contains(conv.id)
                            val desc = if (conv.isGroup) {
                                "群聊 · ${conv.members.size} 人"
                            } else {
                                val status = controller.presence[peer?.id] ?: "offline"
                                listOf(peer?.department.orEmpty(), presenceLabel(status)).filter { it.isNotBlank() }.joinToString(" · ")
                            }
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { selected = if (checked) selected - conv.id else selected + conv.id }
                                    .padding(horizontal = 2.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (conv.isGroup) {
                                    GroupAvatar(controller.groupMembers(conv), 34.dp)
                                } else {
                                    Avatar(title, peer?.avatarColor ?: "", 34.dp, avatar = peer?.avatar ?: "")
                                }
                                Spacer(Modifier.width(11.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        title,
                                        fontSize = 12.5.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        color = palette.text,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Spacer(Modifier.height(2.dp))
                                    Text(desc, fontSize = 11.5.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                                Spacer(Modifier.width(8.dp))
                                Box(
                                    modifier = Modifier
                                        .size(20.dp)
                                        .clip(CircleShape)
                                        .background(if (checked) palette.primary else Color.Transparent)
                                        .border(1.6.dp, if (checked) palette.primary else palette.line, CircleShape),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    if (checked) {
                                        Icon(Icons.Rounded.Check, contentDescription = "已选择", tint = Color.White, modifier = Modifier.size(14.dp))
                                    }
                                }
                            }
                            if (index < targets.lastIndex) {
                                Box(Modifier.fillMaxWidth().padding(horizontal = 2.dp).height(1.dp).background(palette.line))
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.height(12.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(palette.cardAlt)
                        .clickable { controller.back() },
                    contentAlignment = Alignment.Center,
                ) {
                    Text("取消", fontSize = 13.5.sp, fontWeight = FontWeight.Bold, color = palette.text)
                }
                val canSend = selected.isNotEmpty() && messages.isNotEmpty()
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .height(44.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(if (canSend) palette.primary else palette.muted)
                        .clickable(enabled = canSend) {
                            if (messages.isNotEmpty()) {
                                val payloads = messages.map { it.payload }
                                selected.forEach { targetId -> controller.forwardMessages(targetId, payloads) }
                                controller.back()
                            }
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(Icons.Rounded.Send, contentDescription = null, tint = Color.White, modifier = Modifier.size(14.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("转发（${selected.size}）", fontSize = 13.5.sp, fontWeight = FontWeight.Bold, color = Color.White)
                    }
                }
            }
        }
    }
}

@Composable
fun SearchScreen(controller: AppController) {
    val palette = LocalPalette.current
    val keyboard = LocalSoftwareKeyboardController.current
    val focusManager = LocalFocusManager.current
    var query by remember { mutableStateOf("") }
    var tab by remember { mutableStateOf("all") }
    var messageResults by remember { mutableStateOf<List<Triple<Conversation, ChatMessage, String>>>(emptyList()) }
    var searching by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) { if (controller.users.isEmpty()) controller.loadContacts() }
    LaunchedEffect(query) {
        val q = query.trim()
        if (q.isEmpty()) {
            messageResults = emptyList()
            searching = false
            return@LaunchedEffect
        }
        searching = true
        delay(300)
        controller.globalSearchMessages(q) { results ->
            messageResults = results
            searching = false
        }
    }
    val keyword = query.trim()
    val users = if (keyword.isEmpty()) emptyList() else controller.users.filter {
        it.name.contains(keyword, true) || it.username.contains(keyword, true) || it.department.contains(keyword, true)
    }
    val convs = if (keyword.isEmpty()) emptyList() else controller.conversations.filter {
        it.name.contains(keyword, true) || it.members.any { m -> controller.userById(m)?.name?.contains(keyword, true) == true }
    }
    val visibleMessages = if (keyword.isEmpty()) emptyList() else messageResults

    ScreenShell(
        title = "搜索",
        onBack = { controller.back() },
        actions = {
            Text(
                "搜索",
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primary,
                modifier = Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .clickable {
                        keyboard?.hide()
                        focusManager.clearFocus()
                        if (keyword.isNotEmpty()) {
                            searching = true
                            controller.globalSearchMessages(keyword) { results ->
                                messageResults = results
                                searching = false
                            }
                        }
                    }
                    .padding(horizontal = 10.dp, vertical = 6.dp),
            )
        },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp)) {
            PrototypeSearchField(
                value = query,
                onValueChange = { query = it },
                placeholder = "搜索联系人、会话、消息",
                autoFocus = true,
                onSearch = {
                    keyboard?.hide()
                    focusManager.clearFocus()
                },
            )
            Spacer(Modifier.height(8.dp))
            Row(
                modifier = Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                listOf("all" to "全部", "messages" to "消息", "contacts" to "联系人", "chats" to "会话").forEach { (id, label) ->
                    PrototypeChip(text = label, selected = tab == id, onClick = { tab = id })
                }
            }
            Spacer(Modifier.height(4.dp))
            if (keyword.isEmpty()) {
                EmptyState("输入关键字开始搜索")
            } else if (tab == "all" && users.isEmpty() && visibleMessages.isEmpty() && convs.isEmpty() && !searching) {
                EmptyState("未找到相关内容")
            } else {
                if (tab == "all" || tab == "contacts") {
                    if (tab == "contacts" || users.isNotEmpty()) {
                        SearchSectionHeader("联系人", "${users.size} 人")
                        if (users.isEmpty()) {
                            EmptyState("未找到联系人")
                        } else {
                            SectionCard(padding = 0.dp) {
                                users.forEachIndexed { index, user ->
                                    SearchContactRow(user, controller.presence[user.id], keyword) {
                                        controller.navigate("contact-profile", user.id)
                                    }
                                    if (index < users.lastIndex) PrototypeRowDivider()
                                }
                            }
                        }
                    }
                }
                if (tab == "all" || tab == "messages") {
                    if (tab == "messages" || searching || visibleMessages.isNotEmpty()) {
                        SearchSectionHeader("消息", "${visibleMessages.size} 条")
                        when {
                            searching && visibleMessages.isEmpty() -> LoadingView()
                            visibleMessages.isEmpty() -> EmptyState("未找到消息")
                            else -> SectionCard(padding = 0.dp) {
                                visibleMessages.forEachIndexed { index, item ->
                                    val (conv, msg, sender) = item
                                    SearchMessageRow(controller, conv, msg, sender, keyword) {
                                        controller.openConversation(conv)
                                    }
                                    if (index < visibleMessages.lastIndex) PrototypeRowDivider()
                                }
                            }
                        }
                    }
                }
                if (tab == "all" || tab == "chats") {
                    if (tab == "chats" || convs.isNotEmpty()) {
                        SearchSectionHeader("会话", "${convs.size} 个")
                        if (convs.isEmpty()) {
                            EmptyState("未找到会话")
                        } else {
                            SectionCard(padding = 0.dp) {
                                convs.forEachIndexed { index, conv ->
                                    SearchConversationRow(controller, conv, keyword) {
                                        controller.openConversation(conv)
                                    }
                                    if (index < convs.lastIndex) PrototypeRowDivider()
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
fun MessageActionsScreen(controller: AppController, arg: String?) {
    val palette = LocalPalette.current
    val clipboard = LocalClipboardManager.current
    val parts = arg?.split("|", limit = 2).orEmpty()
    val convId = parts.getOrNull(0) ?: ""
    val msgId = parts.getOrNull(1) ?: ""
    val message = controller.messages[convId]?.firstOrNull { it.msgId == msgId }

    ScreenShell(title = "消息操作", onBack = { controller.back() }, scrollable = false) {
        if (message == null) {
            EmptyState("消息不存在")
            return@ScreenShell
        }
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .clip(RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp))
                .background(palette.card)
                .verticalScroll(rememberScrollState())
                .padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 18.dp),
        ) {
            PrototypeSheetHandle()
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(18.dp))
                    .background(palette.cardAlt)
                    .border(1.dp, palette.line, RoundedCornerShape(18.dp))
                    .padding(14.dp),
            ) {
                Text("已选择消息", fontSize = 11.sp, color = palette.muted)
                Spacer(Modifier.height(4.dp))
                Text(
                    summarizeMessage(message),
                    fontSize = 11.5.sp,
                    color = palette.text,
                    lineHeight = 18.sp,
                    maxLines = 4,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Spacer(Modifier.height(10.dp))
            PrototypeActionRow(Icons.Rounded.ContentCopy, "复制文本") {
                clipboard.setText(AnnotatedString(message.payload.text.ifBlank { summarizeMessage(message) }))
                controller.showNotice("已复制")
                controller.back()
            }
            PrototypeActionRow(Icons.Rounded.Reply, "引用回复") {
                controller.quoteMessage(message)
                controller.back()
            }
            PrototypeActionRow(Icons.Rounded.Forward, "转发到…") {
                controller.navigate("forward-sheet", "$convId|$msgId")
            }
            PrototypeActionRow(Icons.Rounded.Checklist, "多选消息") {
                controller.showNotice("多选消息请在聊天页长按其他消息操作")
            }
            if (isRecallable(message, controller.me?.id)) {
                PrototypeActionRow(Icons.Rounded.Undo, "撤回消息") {
                    controller.recallMessage(convId, msgId)
                    controller.back()
                }
            }
            PrototypeActionRow(Icons.Rounded.Delete, "删除消息", danger = true, showDivider = false) {
                controller.showNotice("暂不支持删除消息")
            }
            Spacer(Modifier.height(12.dp))
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(44.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(palette.cardAlt)
                    .clickable { controller.back() },
                contentAlignment = Alignment.Center,
            ) {
                Text("取消", fontSize = 13.5.sp, fontWeight = FontWeight.Bold, color = palette.text)
            }
        }
    }
}

@Composable
fun ScanScreen(controller: AppController) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
        )
    }
    var result by remember { mutableStateOf<String?>(null) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        hasPermission = granted
    }
    var cameraProvider by remember { mutableStateOf<ProcessCameraProvider?>(null) }
    val previewView = remember { PreviewView(context) }

    LaunchedEffect(hasPermission) {
        if (!hasPermission) return@LaunchedEffect
        val future = ProcessCameraProvider.getInstance(context)
        future.addListener({
            try {
                val provider = future.get()
                cameraProvider = provider
                val preview = Preview.Builder().build().also { it.setSurfaceProvider(previewView.surfaceProvider) }
                val scanner = BarcodeScanning.getClient(
                    BarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
                )
                val analysis = ImageAnalysis.Builder().build().also { analysis ->
                    analysis.setAnalyzer(ContextCompat.getMainExecutor(context)) { imageProxy ->
                        analyzeBarcode(imageProxy, scanner) { raw ->
                            if (result == null && raw.isNotBlank()) {
                                result = raw
                                handleScanned(controller, raw)
                            }
                        }
                    }
                }
                provider.unbindAll()
                provider.bindToLifecycle(lifecycleOwner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
            } catch (_: Exception) {
                // 相机不可用时保留手动提示
            }
        }, ContextCompat.getMainExecutor(context))
    }
    DisposableEffect(Unit) {
        onDispose {
            cameraProvider?.unbindAll()
            controller.clearQrLoginPrompt()
        }
    }

    val transition = rememberInfiniteTransition(label = "scan-line")
    val scanProgress by transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 2200, easing = FastOutSlowInEasing),
            repeatMode = RepeatMode.Reverse,
        ),
        label = "scan-progress",
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF0B1220))
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        if (hasPermission) {
            AndroidView(factory = { previewView }, modifier = Modifier.fillMaxSize())
        }
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(
                    Brush.verticalGradient(
                        colors = if (hasPermission) {
                            listOf(Color(0xE60B1220), Color(0x66111C31), Color(0xF20B1220))
                        } else {
                            listOf(Color(0xFF0B1220), Color(0xFF111C31), Color(0xFF0B1220))
                        }
                    )
                )
        )
        Canvas(modifier = Modifier.fillMaxSize()) {
            val radius = 340.dp.toPx()
            val center = Offset(size.width / 2f, size.height * 0.38f)
            drawCircle(
                brush = Brush.radialGradient(
                    colors = listOf(Color(0x2234D399), Color.Transparent),
                    center = center,
                    radius = radius,
                ),
                radius = radius,
                center = center,
            )
        }
        Column(
            modifier = Modifier.fillMaxSize(),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                IconButton(onClick = { controller.back() }) {
                    Icon(Icons.Rounded.ArrowBackIosNew, contentDescription = "返回", tint = Color.White, modifier = Modifier.size(20.dp))
                }
                Text(
                    "扫一扫",
                    color = Color.White,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Bold,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = { controller.showNotice("从相册识别暂未支持，请使用相机扫描") }) {
                    Icon(Icons.Rounded.Photo, contentDescription = "从相册选择", tint = Color.White, modifier = Modifier.size(22.dp))
                }
                IconButton(onClick = { controller.showNotice("AI 识图暂未支持") }) {
                    Icon(Icons.Rounded.AutoAwesome, contentDescription = "AI 识别", tint = Color.White, modifier = Modifier.size(22.dp))
                }
            }
            Column(
                modifier = Modifier.weight(1f).fillMaxWidth().padding(horizontal = 24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(246.dp)
                        .clip(RoundedCornerShape(24.dp))
                        .background(Color.White.copy(alpha = 0.045f))
                        .border(1.dp, Color.White.copy(alpha = 0.10f), RoundedCornerShape(24.dp)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Icons.Rounded.QrCodeScanner,
                        contentDescription = null,
                        tint = Color.White,
                        modifier = Modifier.size(44.dp).alpha(0.28f),
                    )
                    Canvas(modifier = Modifier.fillMaxSize()) {
                        val inset = 12.dp.toPx()
                        val length = 28.dp.toPx()
                        val stroke = 3.dp.toPx()
                        val color = Color(0xFF34D399)
                        val w = size.width
                        val h = size.height
                        drawLine(color, Offset(inset, inset + length), Offset(inset, inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(inset, inset), Offset(inset + length, inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(w - inset, inset + length), Offset(w - inset, inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(w - inset, inset), Offset(w - inset - length, inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(inset, h - inset - length), Offset(inset, h - inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(inset, h - inset), Offset(inset + length, h - inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(w - inset, h - inset - length), Offset(w - inset, h - inset), strokeWidth = stroke, cap = StrokeCap.Round)
                        drawLine(color, Offset(w - inset, h - inset), Offset(w - inset - length, h - inset), strokeWidth = stroke, cap = StrokeCap.Round)
                    }
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopCenter)
                            .fillMaxWidth(0.84f)
                            .height(2.dp)
                            .offset(y = (22f + 190f * scanProgress).dp)
                            .clip(RoundedCornerShape(999.dp))
                            .background(
                                Brush.horizontalGradient(
                                    listOf(Color.Transparent, Color(0xFF34D399), Color.Transparent)
                                )
                            ),
                    )
                }
                Spacer(Modifier.height(18.dp))
                Text("将二维码放入框内，即可自动扫描", color = Color.White.copy(alpha = 0.82f), fontSize = 12.sp)
                Spacer(Modifier.height(8.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf("群聊二维码", "同事名片", "登录确认").forEach { label ->
                        Text(
                            label,
                            color = Color(0xFFCBD5E1),
                            fontSize = 10.sp,
                            fontWeight = FontWeight.SemiBold,
                            modifier = Modifier
                                .clip(RoundedCornerShape(6.dp))
                                .background(Color.White.copy(alpha = 0.10f))
                                .padding(horizontal = 7.dp, vertical = 3.dp),
                        )
                    }
                }
                if (!hasPermission) {
                    Spacer(Modifier.height(16.dp))
                    Text("需要相机权限才能扫码", color = Color.White.copy(alpha = 0.75f), fontSize = 12.sp)
                    Spacer(Modifier.height(8.dp))
                    PrimaryButton(
                        text = "授权相机",
                        onClick = { launcher.launch(Manifest.permission.CAMERA) },
                        modifier = Modifier.width(160.dp),
                    )
                }
            }
            Column(
                modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, bottom = 18.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                if (result != null) {
                    val raw = result.orEmpty()
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(18.dp))
                            .background(Color.White.copy(alpha = 0.09f))
                            .border(1.dp, Color.White.copy(alpha = 0.14f), RoundedCornerShape(18.dp))
                            .padding(14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        PrototypeIconTile(Icons.Rounded.QrCode2, Color.White, Color(0xFF7C5CFC), 34.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text("已识别二维码", fontSize = 10.5.sp, color = Color.White.copy(alpha = 0.65f))
                            Spacer(Modifier.height(2.dp))
                            Text(
                                raw,
                                fontSize = 13.sp,
                                fontWeight = FontWeight.Bold,
                                color = Color.White,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Spacer(Modifier.height(1.dp))
                            Text(scanResultTypeLabel(raw), fontSize = 10.sp, color = Color.White.copy(alpha = 0.65f))
                        }
                        Spacer(Modifier.width(8.dp))
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(11.dp))
                                .background(Color(0xFF34D399))
                                .clickable { result = null }
                                .padding(horizontal = 12.dp, vertical = 8.dp),
                        ) {
                            Text("重新扫描", color = Color(0xFF062E22), fontSize = 12.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                } else {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(18.dp))
                            .background(Color.White.copy(alpha = 0.06f))
                            .border(1.dp, Color.White.copy(alpha = 0.10f), RoundedCornerShape(18.dp))
                            .padding(14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        PrototypeIconTile(Icons.Rounded.QrCode2, Color.White, Color(0xFF7C5CFC), 34.dp)
                        Spacer(Modifier.width(10.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text("等待识别二维码", fontSize = 10.5.sp, color = Color.White.copy(alpha = 0.65f))
                            Spacer(Modifier.height(2.dp))
                            Text(
                                "支持群聊二维码、同事名片与登录确认",
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = Color.White.copy(alpha = 0.9f),
                            )
                        }
                    }
                }
                Spacer(Modifier.height(12.dp))
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    ScanBottomEntry(Icons.Rounded.QrCode2, "我的二维码") { controller.navigate("my-qr") }
                    ScanBottomEntry(Icons.Rounded.Photo, "从相册选择") { controller.showNotice("从相册识别暂未支持，请使用相机扫描") }
                    ScanBottomEntry(Icons.Rounded.Refresh, "重新扫描") { result = null }
                }
            }
        }
        controller.qrLoginPrompt?.let { prompt ->
            QrLoginConfirmOverlay(
                prompt = prompt,
                onConfirm = controller::confirmQrLogin,
                onCancel = { controller.cancelQrLogin() },
                onClose = {
                    controller.clearQrLoginPrompt()
                    result = null
                },
                onDone = {
                    controller.clearQrLoginPrompt()
                    controller.back()
                },
            )
        }
    }
}

@Composable
private fun QrLoginConfirmOverlay(
    prompt: QrLoginPrompt,
    onConfirm: () -> Unit,
    onCancel: () -> Unit,
    onClose: () -> Unit,
    onDone: () -> Unit,
) {
    val palette = LocalPalette.current
    val accent = when {
        prompt.confirmed -> palette.green
        prompt.cancelled || prompt.error != null -> palette.red
        else -> palette.primary
    }
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0x99000000))
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = {},
            ),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 28.dp)
                .clip(RoundedCornerShape(24.dp))
                .background(palette.card)
                .padding(horizontal = 22.dp, vertical = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Box(
                modifier = Modifier
                    .size(56.dp)
                    .clip(CircleShape)
                    .background(accent.copy(alpha = 0.14f)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = when {
                        prompt.confirmed -> Icons.Rounded.CheckCircle
                        prompt.cancelled || prompt.error != null -> Icons.Rounded.Close
                        else -> Icons.Rounded.QrCodeScanner
                    },
                    contentDescription = null,
                    tint = accent,
                    modifier = Modifier.size(28.dp),
                )
            }
            Spacer(Modifier.height(14.dp))
            Text(
                text = when {
                    prompt.confirmed -> "已确认登录"
                    prompt.cancelled -> "已取消登录"
                    else -> "登录确认"
                },
                fontSize = 18.sp,
                fontWeight = FontWeight.Bold,
                color = palette.text,
            )
            Spacer(Modifier.height(6.dp))
            Text(
                text = when {
                    prompt.confirmed -> "网页端将自动登录，请返回浏览器查看"
                    prompt.cancelled -> "已取消本次网页端登录"
                    prompt.error != null -> prompt.error.orEmpty()
                    prompt.loading -> "正在读取登录请求…"
                    else -> "电脑端请求登录您的 IM-Chat 账号，请确认是本人操作"
                },
                fontSize = 13.sp,
                color = if (prompt.error != null && !prompt.confirmed) palette.red else palette.sub,
                textAlign = TextAlign.Center,
                lineHeight = 20.sp,
            )
            if (!prompt.loading && prompt.info != null && !prompt.confirmed && !prompt.cancelled && prompt.error == null) {
                Spacer(Modifier.height(16.dp))
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(16.dp))
                        .background(palette.cardAlt)
                        .padding(horizontal = 14.dp, vertical = 12.dp),
                ) {
                    QrLoginInfoRow("登录设备", prompt.info.clientName)
                    QrLoginInfoRow("浏览器核对码", prompt.info.matchingCode)
                    Spacer(Modifier.height(10.dp))
                    Text(
                        "请核对浏览器上的核对码，仅批准本人发起的请求。",
                        fontSize = 11.5.sp,
                        color = palette.muted,
                        lineHeight = 17.sp,
                    )
                }
            }
            if (prompt.info?.totpRequired == true && !prompt.confirmed && !prompt.cancelled && prompt.error == null) {
                Spacer(Modifier.height(14.dp))
                Text(
                    "确认后请在电脑端输入动态口令完成登录",
                    fontSize = 12.sp,
                    color = palette.sub,
                    textAlign = TextAlign.Center,
                )
            }
            if (prompt.loading) {
                Spacer(Modifier.height(18.dp))
                CircularProgressIndicator(
                    modifier = Modifier.size(24.dp),
                    color = palette.primary,
                    strokeWidth = 2.5.dp,
                )
            }
            Spacer(Modifier.height(20.dp))
            when {
                prompt.confirmed -> {
                    PrimaryButton(
                        text = "完成",
                        onClick = onDone,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                prompt.cancelled || prompt.error != null -> {
                    SecondaryButton(
                        text = "重新扫描",
                        onClick = onClose,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                prompt.loading -> {
                    SecondaryButton(
                        text = "关闭",
                        onClick = onClose,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                else -> {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        SecondaryButton(
                            text = "取消",
                            onClick = onCancel,
                            modifier = Modifier.weight(1f),
                        )
                        PrimaryButton(
                            text = "确认登录",
                            onClick = onConfirm,
                            enabled = !prompt.confirming,
                            modifier = Modifier.weight(1f),
                            loading = prompt.confirming,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun QrLoginInfoRow(label: String, value: String) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            label,
            fontSize = 12.sp,
            color = palette.sub,
            maxLines = 1,
            modifier = Modifier.width(88.dp),
        )
        Text(
            value.ifBlank { "—" },
            fontSize = 12.5.sp,
            fontWeight = FontWeight.SemiBold,
            color = palette.text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
    }
}

@OptIn(ExperimentalGetImage::class)
private fun analyzeBarcode(
    imageProxy: ImageProxy,
    scanner: com.google.mlkit.vision.barcode.BarcodeScanner,
    onResult: (String) -> Unit,
) {
    val mediaImage = imageProxy.image
    if (mediaImage == null) {
        imageProxy.close()
        return
    }
    val image = InputImage.fromMediaImage(mediaImage, imageProxy.imageInfo.rotationDegrees)
    scanner.process(image)
        .addOnSuccessListener { barcodes ->
            barcodes.firstOrNull()?.rawValue?.let { onResult(it) }
        }
        .addOnCompleteListener { imageProxy.close() }
}

private fun handleScanned(controller: AppController, raw: String) {
    when {
        raw.startsWith("imchat://login-confirm?token=") -> {
            val token = raw.removePrefix("imchat://login-confirm?token=")
            if (token.matches(Regex("[A-Za-z0-9_-]{43}"))) controller.beginQrLogin(token)
            else controller.showNotice("登录二维码无效")
        }
        raw.startsWith("imchat://user/") -> {
            val uid = raw.removePrefix("imchat://user/")
            controller.navigate("contact-profile", uid)
        }
        raw.startsWith("imchat://group/") -> {
            val gid = raw.removePrefix("imchat://group/")
            val conv = controller.conversationById(gid)
            if (conv != null) {
                controller.openConversation(conv)
            } else {
                controller.showNotice("群二维码加入需管理员邀请，或后端开启扫码入群接口")
            }
        }
        raw.startsWith("imchat://meeting/") -> {
            controller.showNotice("会议二维码已识别，请前往会议列表入会")
            controller.navigate("meeting-list")
        }
        else -> controller.showNotice("未识别的二维码")
    }
}

private fun makeQrBitmap(content: String, size: Int = 720): Bitmap? {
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

@Composable
fun MyQrScreen(controller: AppController, targetUserId: String? = null) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    val isSelf = targetUserId.isNullOrBlank() || targetUserId == controller.me?.id
    val targetCard = if (isSelf) null else controller.currentCard?.takeIf { it.user.id == targetUserId }
    val user = if (isSelf) controller.me else targetCard?.user
    val content = "imchat://user/${user?.id.orEmpty()}"
    val bitmap = remember(content) { makeQrBitmap(content) }
    val title = if (isSelf) "我的二维码" else "联系人二维码"
    val shareCard: () -> Unit = {
        val current = user
        if (current != null) {
            val share = Intent(Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(Intent.EXTRA_TEXT, "${current.name} 的名片：$content")
            }
            context.startActivity(Intent.createChooser(share, "分享名片"))
        }
    }

    LaunchedEffect(targetUserId) {
        if (!isSelf && !targetUserId.isNullOrBlank() && targetCard == null) {
            controller.loadUserCard(targetUserId)
        }
    }

    ScreenShell(
        title = title,
        onBack = { controller.back() },
        actions = {
            IconButton(onClick = shareCard) {
                Icon(Icons.Rounded.Share, contentDescription = "分享名片", tint = palette.sub, modifier = Modifier.size(22.dp))
            }
        },
    ) {
        if (user == null) {
            LoadingView()
        } else {
            Column(
                modifier = Modifier.fillMaxWidth().padding(start = 14.dp, end = 14.dp, top = 4.dp, bottom = 20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(18.dp))
                        .background(
                            Brush.linearGradient(
                                listOf(
                                    palette.primary.copy(alpha = 0.10f),
                                    palette.purple.copy(alpha = 0.06f),
                                )
                            )
                        )
                        .padding(14.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Avatar(user.name, user.avatarColor, 62.dp, presence = controller.presence[user.id] ?: user.status, avatar = user.avatar)
                    Spacer(Modifier.height(8.dp))
                    Text(user.name, fontSize = 17.sp, fontWeight = FontWeight.Bold, color = palette.text)
                    val subtitle = listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ")
                    if (subtitle.isNotBlank()) {
                        Spacer(Modifier.height(2.dp))
                        Text(subtitle, fontSize = 11.5.sp, color = palette.muted)
                    }
                    Spacer(Modifier.height(16.dp))
                    Box(
                        modifier = Modifier
                            .size(196.dp)
                            .clip(RoundedCornerShape(20.dp))
                            .background(Color.White)
                            .padding(12.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        if (bitmap != null) {
                            Image(
                                bitmap = bitmap.asImageBitmap(),
                                contentDescription = title,
                                modifier = Modifier.fillMaxSize(),
                                contentScale = ContentScale.Fit,
                            )
                        } else {
                            Text("二维码生成失败", fontSize = 11.sp, color = Color(0xFF64748B))
                        }
                    }
                    Spacer(Modifier.height(10.dp))
                    Text(
                        if (isSelf) "扫一扫上面的二维码，加我为同事" else "扫一扫上面的二维码，添加${user.name}为同事",
                        fontSize = 11.5.sp,
                        color = palette.muted,
                    )
                }
                Spacer(Modifier.height(12.dp))
                SectionCard(padding = 0.dp) {
                    PrototypeInfoRow(Icons.Rounded.QrCode2, "二维码有效期", "长期有效 · 仅企业成员可识别")
                    PrototypeInfoRow(Icons.Rounded.Shield, "隐私保护", "扫码后仅展示姓名、部门与职位", showDivider = false)
                }
                Spacer(Modifier.height(16.dp))
                Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .height(44.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .background(palette.primary)
                            .clickable { shareCard() },
                        contentAlignment = Alignment.Center,
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Rounded.Share, contentDescription = null, tint = Color.White, modifier = Modifier.size(15.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("分享名片", color = Color.White, fontSize = 13.5.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .height(44.dp)
                            .clip(RoundedCornerShape(14.dp))
                            .background(palette.cardAlt)
                            .clickable {
                                if (bitmap != null && saveQrBitmapToGallery(context, bitmap, "imchat_qr_${user.id}")) {
                                    controller.showNotice("二维码已保存到相册")
                                } else {
                                    controller.showNotice("二维码内容已生成：$content")
                                }
                            },
                        contentAlignment = Alignment.Center,
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Rounded.Download, contentDescription = null, tint = palette.text, modifier = Modifier.size(15.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("保存到相册", color = palette.text, fontSize = 13.5.sp, fontWeight = FontWeight.Bold)
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PrototypeSheetHandle() {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier.fillMaxWidth().padding(bottom = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Box(
            modifier = Modifier
                .size(width = 38.dp, height = 4.dp)
                .clip(RoundedCornerShape(999.dp))
                .background(palette.muted.copy(alpha = 0.4f)),
        )
    }
}

@Composable
private fun PrototypeIconTile(icon: ImageVector, tint: Color, bg: Color, size: Dp = 34.dp) {
    Box(
        modifier = Modifier
            .size(size)
            .clip(RoundedCornerShape(size * 0.32f))
            .background(bg),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(size * 0.53f))
    }
}

@Composable
private fun PrototypeRowDivider() {
    val palette = LocalPalette.current
    Box(Modifier.fillMaxWidth().height(1.dp).background(palette.line))
}

@Composable
private fun PrototypeSwitch(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .size(width = 42.dp, height = 25.dp)
            .clip(RoundedCornerShape(999.dp))
            .background(if (checked) palette.primary else palette.muted.copy(alpha = 0.45f))
            .clickable { onCheckedChange(!checked) }
            .padding(2.5.dp),
        contentAlignment = if (checked) Alignment.CenterEnd else Alignment.CenterStart,
    ) {
        Box(modifier = Modifier.size(20.dp).clip(CircleShape).background(Color.White))
    }
}

@Composable
private fun PrototypeSettingRow(
    icon: ImageVector,
    title: String,
    subtitle: String = "",
    onClick: (() -> Unit)? = null,
    danger: Boolean = false,
    showDivider: Boolean = true,
    trailing: (@Composable () -> Unit)? = null,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .then(if (onClick != null) Modifier.clickable { onClick?.invoke() } else Modifier)
                .padding(horizontal = 12.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PrototypeIconTile(icon, if (danger) palette.red else palette.sub, palette.cardAlt, 34.dp)
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    title,
                    fontSize = 13.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = if (danger) palette.red else palette.text,
                )
                if (subtitle.isNotBlank()) {
                    Spacer(Modifier.height(2.dp))
                    Text(subtitle, fontSize = 11.5.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (trailing != null) {
                Spacer(Modifier.width(8.dp))
                trailing?.invoke()
            }
        }
        if (showDivider) PrototypeRowDivider()
    }
}

@Composable
private fun PrototypeInfoRow(
    icon: ImageVector,
    title: String,
    desc: String,
    showDivider: Boolean = true,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PrototypeIconTile(icon, palette.sub, palette.cardAlt, 34.dp)
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(title, fontSize = 13.5.sp, fontWeight = FontWeight.SemiBold, color = palette.text)
                Spacer(Modifier.height(2.dp))
                Text(desc, fontSize = 11.5.sp, color = palette.muted, maxLines = 2, overflow = TextOverflow.Ellipsis)
            }
            Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
        }
        if (showDivider) PrototypeRowDivider()
    }
}

@Composable
private fun PrototypeActionRow(
    icon: ImageVector,
    label: String,
    danger: Boolean = false,
    showDivider: Boolean = true,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onClick() }
                .padding(horizontal = 4.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(icon, contentDescription = null, tint = if (danger) palette.red else palette.muted, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(10.dp))
            Text(label, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = if (danger) palette.red else palette.text)
        }
        if (showDivider) PrototypeRowDivider()
    }
}

@Composable
private fun PrototypeChip(text: String, selected: Boolean, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Box(
        modifier = Modifier
            .height(30.dp)
            .clip(RoundedCornerShape(999.dp))
            .background(if (selected) palette.primary else palette.card)
            .border(1.dp, if (selected) palette.primary else palette.line, RoundedCornerShape(999.dp))
            .clickable { onClick() }
            .padding(horizontal = 12.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text,
            fontSize = 11.5.sp,
            color = if (selected) Color.White else palette.sub,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
        )
    }
}

@Composable
private fun PrototypeSearchField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    autoFocus: Boolean = false,
    onSearch: (() -> Unit)? = null,
) {
    val palette = LocalPalette.current
    val interactionSource = remember { MutableInteractionSource() }
    val focused by interactionSource.collectIsFocusedAsState()
    val focusRequester = remember { FocusRequester() }
    LaunchedEffect(autoFocus) {
        if (autoFocus) {
            delay(200)
            runCatching { focusRequester.requestFocus() }
        }
    }
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier
            .fillMaxWidth()
            .height(40.dp)
            .clip(RoundedCornerShape(13.dp))
            .background(palette.card)
            .border(1.dp, if (focused) palette.primary else palette.line, RoundedCornerShape(13.dp))
            .focusRequester(focusRequester),
        textStyle = TextStyle(fontSize = 12.5.sp, color = palette.text),
        singleLine = true,
        cursorBrush = SolidColor(palette.primary),
        interactionSource = interactionSource,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { onSearch?.invoke() }),
        decorationBox = { innerTextField ->
            Row(
                modifier = Modifier.fillMaxSize().padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Rounded.Search, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(8.dp))
                Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                    if (value.isEmpty()) {
                        Text(placeholder, color = palette.muted, fontSize = 12.5.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    innerTextField()
                }
                if (value.isNotEmpty()) {
                    Spacer(Modifier.width(8.dp))
                    Box(
                        modifier = Modifier.size(20.dp).clip(CircleShape).clickable { onValueChange("") },
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Rounded.Close, contentDescription = "清空", tint = palette.muted, modifier = Modifier.size(15.dp))
                    }
                }
            }
        },
    )
}

@Composable
private fun SearchSectionHeader(title: String, count: String) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 2.dp, end = 2.dp, top = 16.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, fontSize = 12.5.sp, fontWeight = FontWeight.Bold, color = palette.text, modifier = Modifier.weight(1f))
        Text(count, fontSize = 11.sp, color = palette.muted)
    }
}

@Composable
private fun SearchContactRow(user: UserSummary, status: String?, keyword: String, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onClick() }
            .padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Avatar(user.name, user.avatarColor, 34.dp, presence = status, avatar = user.avatar)
        Spacer(Modifier.width(11.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                highlightKeyword(user.name, keyword, palette.text, palette.primary),
                fontSize = 13.5.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(2.dp))
            Text(
                highlightKeyword(
                    listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "@${user.username}" },
                    keyword,
                    palette.muted,
                    palette.primary,
                ),
                fontSize = 11.5.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Spacer(Modifier.width(6.dp))
        Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
    }
}

@Composable
private fun SearchMessageRow(
    controller: AppController,
    conv: Conversation,
    message: ChatMessage,
    sender: String,
    keyword: String,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    val peer = if (conv.isGroup) null else controller.userById(conv.members.firstOrNull { it != controller.me?.id })
    val title = if (conv.isGroup) conv.name else (peer?.name ?: conv.name)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onClick() }
            .padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (conv.isGroup) {
            GroupAvatar(controller.groupMembers(conv), 34.dp)
        } else {
            Avatar(title, peer?.avatarColor ?: "", 34.dp, avatar = peer?.avatar ?: "")
        }
        Spacer(Modifier.width(11.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                highlightKeyword(title, keyword, palette.text, palette.primary),
                fontSize = 13.5.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(2.dp))
            Text(
                highlightKeyword("$sender：${summarizeMessage(message)}", keyword, palette.muted, palette.primary),
                fontSize = 11.5.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        val time = formatTime(message.ts)
        if (time.isNotBlank()) {
            Spacer(Modifier.width(8.dp))
            Text(time, fontSize = 10.5.sp, color = palette.muted)
        }
    }
}

@Composable
private fun SearchConversationRow(controller: AppController, conv: Conversation, keyword: String, onClick: () -> Unit) {
    val palette = LocalPalette.current
    val peer = if (conv.isGroup) null else controller.userById(conv.members.firstOrNull { it != controller.me?.id })
    val title = if (conv.isGroup) conv.name else (peer?.name ?: conv.name)
    val desc = if (conv.isGroup) {
        "群聊 · ${conv.members.size} 人"
    } else {
        val status = controller.presence[peer?.id] ?: "offline"
        listOf(peer?.department.orEmpty(), presenceLabel(status)).filter { it.isNotBlank() }.joinToString(" · ")
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onClick() }
            .padding(horizontal = 12.dp, vertical = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (conv.isGroup) {
            GroupAvatar(controller.groupMembers(conv), 34.dp)
        } else {
            Avatar(title, peer?.avatarColor ?: "", 34.dp, avatar = peer?.avatar ?: "")
        }
        Spacer(Modifier.width(11.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                highlightKeyword(title, keyword, palette.text, palette.primary),
                fontSize = 13.5.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(2.dp))
            Text(
                highlightKeyword(desc, keyword, palette.muted, palette.primary),
                fontSize = 11.5.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        val time = formatTime(conv.lastMsgTs)
        if (time.isNotBlank()) {
            Spacer(Modifier.width(8.dp))
            Text(time, fontSize = 10.5.sp, color = palette.muted)
        }
    }
}

@Composable
private fun ScanBottomEntry(icon: ImageVector, label: String, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .clip(RoundedCornerShape(8.dp))
            .clickable { onClick() }
            .padding(horizontal = 2.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = Color.White.copy(alpha = 0.78f), modifier = Modifier.size(15.dp))
        Spacer(Modifier.width(6.dp))
        Text(label, fontSize = 11.sp, color = Color.White.copy(alpha = 0.78f))
    }
}

private fun scanResultTypeLabel(raw: String): String = when {
    raw.startsWith("imchat://login-confirm") -> "登录确认二维码"
    raw.startsWith("imchat://user/") -> "同事名片"
    raw.startsWith("imchat://group/") -> "群聊二维码"
    raw.startsWith("imchat://meeting/") -> "会议邀请二维码"
    else -> "二维码内容"
}

private fun summarizeMessage(message: ChatMessage): String {
    val payload = message.payload
    return when {
        payload.recallMsgId.isNotBlank() -> "消息已撤回"
        payload.location != null -> "[位置] ${payload.location?.name?.ifBlank { payload.location?.address }.orEmpty()}"
        payload.voice != null -> "[语音] ${maxOf(1, payload.voice?.duration ?: 0)}\""
        payload.file != null -> when {
            payload.file?.mime?.startsWith("image/") == true -> "[图片]"
            payload.file?.mime?.startsWith("video/") == true -> "[视频]"
            else -> "[文件] ${payload.file?.name ?: "文件"}"
        }
        payload.meetingInvite != null -> "[会议邀请] ${payload.meetingInvite?.title ?: "会议"}"
        payload.text.isNotBlank() -> payload.text
        else -> "消息"
    }
}

private fun highlightKeyword(text: String, keyword: String, color: Color, highlight: Color): AnnotatedString {
    val builder = AnnotatedString.Builder()
    if (keyword.isBlank()) {
        builder.pushStyle(SpanStyle(color = color))
        builder.append(text)
        builder.pop()
        return builder.toAnnotatedString()
    }
    val lowerText = text.lowercase()
    val lowerKeyword = keyword.lowercase()
    var index = 0
    while (index < text.length) {
        val found = lowerText.indexOf(lowerKeyword, index)
        if (found < 0) {
            builder.pushStyle(SpanStyle(color = color))
            builder.append(text.substring(index))
            builder.pop()
            break
        }
        if (found > index) {
            builder.pushStyle(SpanStyle(color = color))
            builder.append(text.substring(index, found))
            builder.pop()
        }
        builder.pushStyle(SpanStyle(color = highlight, fontWeight = FontWeight.SemiBold))
        builder.append(text.substring(found, found + lowerKeyword.length))
        builder.pop()
        index = found + lowerKeyword.length
    }
    return builder.toAnnotatedString()
}

private fun saveQrBitmapToGallery(context: Context, bitmap: Bitmap, displayName: String): Boolean {
    return try {
        val resolver = context.contentResolver
        val values = ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME, "$displayName.png")
            put(MediaStore.Images.Media.MIME_TYPE, "image/png")
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                put(MediaStore.Images.Media.RELATIVE_PATH, "Pictures/IMChat")
                put(MediaStore.Images.Media.IS_PENDING, 1)
            }
        }
        val uri = resolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values) ?: return false
        val saved = resolver.openOutputStream(uri)?.use { out -> bitmap.compress(Bitmap.CompressFormat.PNG, 100, out) } ?: false
        if (!saved) {
            resolver.delete(uri, null, null)
            return false
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val done = ContentValues().apply { put(MediaStore.Images.Media.IS_PENDING, 0) }
            resolver.update(uri, done, null, null)
        }
        true
    } catch (_: Exception) {
        false
    }
}
