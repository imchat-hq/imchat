package com.imchat.android.ui.screens

import android.content.Intent
import android.net.Uri
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.NotificationsActive
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.imchat.android.data.AnnouncementItem
import com.imchat.android.data.AppController
import com.imchat.android.ui.EmptyState
import com.imchat.android.ui.ErrorRetry
import com.imchat.android.ui.LoadingView
import com.imchat.android.ui.LocalPalette
import com.imchat.android.ui.Pill
import com.imchat.android.ui.ScreenShell
import com.imchat.android.ui.SectionCard
import com.imchat.android.ui.Text
import com.imchat.android.ui.TopActionButton
import com.imchat.android.ui.formatDateTime

@Composable
fun AnnouncementsScreen(controller: AppController) {
    val palette = LocalPalette.current
    LaunchedEffect(Unit) { controller.loadAnnouncements() }
    ScreenShell(
        title = "公告",
        subtitle = "企业公告与制度通知",
        onBack = { controller.back() },
        actions = {
            TopActionButton(Icons.Rounded.Refresh, "刷新") { controller.loadAnnouncements() }
        },
    ) {
        when {
            controller.announcementsLoading && controller.announcements.isEmpty() -> LoadingView()
            controller.announcementsError != null && controller.announcements.isEmpty() ->
                ErrorRetry(controller.announcementsError ?: "公告加载失败") { controller.loadAnnouncements() }
            controller.announcements.isEmpty() -> EmptyState("暂无公告")
            else -> Column(
                modifier = Modifier.padding(horizontal = 14.dp).padding(top = 6.dp, bottom = 24.dp),
            ) {
                SectionCard(padding = 0.dp) {
                    controller.announcements.forEachIndexed { index, item ->
                        AnnouncementRow(item) {
                            controller.navigate("announcement-detail", item.announcementId)
                        }
                        if (index != controller.announcements.lastIndex) {
                            Box(
                                Modifier
                                    .fillMaxWidth()
                                    .padding(start = 58.dp, end = 12.dp)
                                    .height(1.dp)
                                    .background(palette.line),
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun AnnouncementRow(item: AnnouncementItem, onClick: () -> Unit) {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(if (item.read) palette.card else palette.primarySoft.copy(alpha = 0.38f))
            .clickable { onClick() }
            .padding(horizontal = 12.dp, vertical = 12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(if (item.urgent) palette.redSoft else palette.amberSoft),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                if (item.urgent) Icons.Rounded.NotificationsActive else Icons.Rounded.NotificationsNone,
                contentDescription = null,
                tint = if (item.urgent) palette.red else palette.amber,
                modifier = Modifier.size(19.dp),
            )
        }
        Spacer(Modifier.width(10.dp))
        Column(modifier = Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (!item.read) {
                    Box(
                        Modifier
                            .size(6.dp)
                            .clip(CircleShape)
                            .background(palette.primary),
                    )
                    Spacer(Modifier.width(5.dp))
                }
                Text(
                    item.title.ifBlank { "系统公告" },
                    fontSize = 13.sp,
                    fontWeight = if (item.read) FontWeight.Medium else FontWeight.Bold,
                    color = palette.text,
                    modifier = Modifier.weight(1f),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    lineHeight = 18.sp,
                )
                if (item.urgent) {
                    Spacer(Modifier.width(6.dp))
                    Pill("紧急", palette.redSoft, palette.red)
                }
            }
            if (item.body.isNotBlank()) {
                Spacer(Modifier.height(4.dp))
                Text(
                    item.body,
                    fontSize = 11.5.sp,
                    color = palette.sub,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    lineHeight = 16.sp,
                )
            }
            Spacer(Modifier.height(5.dp))
            Text(formatDateTime(item.createdAt), fontSize = 10.sp, color = palette.muted)
        }
        Spacer(Modifier.width(4.dp))
        Icon(
            Icons.Rounded.ChevronRight,
            contentDescription = null,
            tint = palette.muted,
            modifier = Modifier
                .padding(top = 8.dp)
                .size(16.dp),
        )
    }
}

@Composable
fun AnnouncementDetailScreen(controller: AppController, announcementId: String) {
    val palette = LocalPalette.current
    val context = LocalContext.current
    LaunchedEffect(announcementId) {
        if (announcementId.isNotBlank()) controller.openAnnouncement(announcementId)
    }
    val item = controller.announcements.firstOrNull { it.announcementId == announcementId }
    ScreenShell(
        title = "公告详情",
        subtitle = if (item?.urgent == true) "紧急公告" else "系统公告",
        onBack = { controller.back() },
    ) {
        when {
            item == null && controller.announcementsLoading -> LoadingView()
            item == null -> EmptyState("公告不存在或已过期")
            else -> Column(
                modifier = Modifier.padding(horizontal = 14.dp).padding(top = 6.dp, bottom = 24.dp),
            ) {
                SectionCard {
                    if (item.urgent) {
                        Pill("紧急公告", palette.redSoft, palette.red)
                        Spacer(Modifier.height(10.dp))
                    }
                    Text(
                        item.title.ifBlank { "系统公告" },
                        fontSize = 18.sp,
                        fontWeight = FontWeight.Bold,
                        color = palette.text,
                        lineHeight = 26.sp,
                    )
                    Spacer(Modifier.height(10.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Icon(
                            Icons.Rounded.NotificationsActive,
                            contentDescription = null,
                            tint = palette.muted,
                            modifier = Modifier.size(14.dp),
                        )
                        Spacer(Modifier.width(5.dp))
                        Text(
                            "系统公告 · ${formatDateTime(item.createdAt)}",
                            fontSize = 11.sp,
                            color = palette.muted,
                        )
                    }
                    Spacer(Modifier.height(14.dp))
                    Box(
                        Modifier
                            .fillMaxWidth()
                            .height(1.dp)
                            .background(palette.line),
                    )
                    Spacer(Modifier.height(14.dp))
                    Text(
                        item.body.ifBlank { "暂无正文" },
                        fontSize = 14.sp,
                        color = palette.text,
                        lineHeight = 23.sp,
                    )
                    val link = item.deepLink.takeUnless { raw ->
                        raw.any { it.isWhitespace() || it.isISOControl() || it == '\\' } ||
                            '@' in raw.substringAfter("://", "").substringBefore('/').substringBefore('?').substringBefore('#')
                    }?.toHttpUrlOrNull()?.takeIf { it.isHttps && it.username.isEmpty() && it.password.isEmpty() }
                    if (link != null) {
                        Spacer(Modifier.height(16.dp))
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(12.dp))
                                .background(palette.primarySoft)
                                .clickable {
                                    android.app.AlertDialog.Builder(context)
                                        .setTitle("打开外部链接")
                                        .setMessage(link.host)
                                        .setNegativeButton("取消", null)
                                        .setPositiveButton("打开") { _, _ ->
                                            runCatching {
                                                context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link.toString())))
                                            }.onFailure { controller.showNotice("无法打开链接") }
                                        }.show()
                                }
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                        ) {
                            Column {
                                Text("相关链接", fontSize = 10.5.sp, color = palette.muted)
                                Spacer(Modifier.height(3.dp))
                                Text(
                                    item.deepLink,
                                    fontSize = 12.5.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    color = palette.primary,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
