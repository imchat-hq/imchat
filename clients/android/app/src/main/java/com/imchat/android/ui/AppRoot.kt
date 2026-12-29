package com.imchat.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.imchat.android.data.AppController
import com.imchat.android.ui.screens.AddContactScreen
import com.imchat.android.ui.screens.AiChatScreen
import com.imchat.android.ui.screens.AnnouncementDetailScreen
import com.imchat.android.ui.screens.AnnouncementsScreen
import com.imchat.android.ui.screens.BindTotpScreen
import com.imchat.android.ui.screens.ChatScreen
import com.imchat.android.ui.screens.ChatSettingsScreen
import com.imchat.android.ui.screens.ChatsScreen
import com.imchat.android.ui.screens.ContactProfileScreen
import com.imchat.android.ui.screens.ContactsScreen
import com.imchat.android.ui.screens.FilePreviewScreen
import com.imchat.android.ui.screens.FilesScreen
import com.imchat.android.ui.screens.ForwardSheetScreen
import com.imchat.android.ui.screens.GroupsScreen
import com.imchat.android.ui.screens.KbDetailScreen
import com.imchat.android.ui.screens.KbScreen
import com.imchat.android.ui.screens.LoginScreen
import com.imchat.android.ui.screens.MailAccountScreen
import com.imchat.android.ui.screens.MailComposeScreen
import com.imchat.android.ui.screens.MailListScreen
import com.imchat.android.ui.screens.MailLoginScreen
import com.imchat.android.ui.screens.MailReadScreen
import com.imchat.android.ui.screens.MeScreen
import com.imchat.android.ui.screens.MeetingListScreen
import com.imchat.android.ui.screens.MeetingRecordScreen
import com.imchat.android.ui.screens.MeetingRoomScreen
import com.imchat.android.ui.screens.MeetingScheduleScreen
import com.imchat.android.ui.screens.MessageActionsScreen
import com.imchat.android.ui.screens.MyQrScreen
import com.imchat.android.ui.screens.NotificationSettingsScreen
import com.imchat.android.ui.screens.NotificationsScreen
import com.imchat.android.ui.screens.OrgScreen
import com.imchat.android.ui.screens.ProfileEditScreen
import com.imchat.android.ui.screens.RegisterScreen
import com.imchat.android.ui.screens.ScanScreen
import com.imchat.android.ui.screens.SearchScreen
import com.imchat.android.ui.screens.SecurityScreen
import com.imchat.android.ui.screens.ServerScreen
import com.imchat.android.ui.screens.SettingsScreen
import com.imchat.android.ui.screens.SplashScreen
import com.imchat.android.ui.screens.TodoDetailScreen
import com.imchat.android.ui.screens.TodoEditScreen
import com.imchat.android.ui.screens.TodoListScreen
import com.imchat.android.ui.screens.TotpScreen
import com.imchat.android.ui.screens.WorkbenchScreen

@Composable
fun AppRoot(controller: AppController) {
    val palette = LocalPalette.current
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) controller.syncUserData()
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val snackbarHostState = remember { SnackbarHostState() }
    LaunchedEffect(controller.notice) {
        val text = controller.notice ?: return@LaunchedEffect
        snackbarHostState.showSnackbar(text)
        controller.clearNotice()
    }
    val route = controller.route
    val tabRoots = setOf("chats", "contacts", "workbench", "me")
    BackHandler(enabled = controller.canGoBack() && route.id !in tabRoots) {
        controller.back()
    }

    Box(modifier = Modifier.fillMaxSize()) {
        when (route.id) {
            "splash" -> SplashScreen(controller)
            "login" -> LoginScreen(controller)
            "register" -> RegisterScreen(controller)
            "server" -> ServerScreen(controller)
            "totp" -> TotpScreen(controller)
            "bind-totp" -> BindTotpScreen(controller)
            "chats", "plus-menu" -> ChatsScreen(controller)
            "scan" -> ScanScreen(controller)
            "my-qr" -> MyQrScreen(controller, route.arg)
            "chat-single" -> key(route.id, route.arg) { ChatScreen(controller, route.arg.orEmpty(), false) }
            "chat-group" -> key(route.id, route.arg) { ChatScreen(controller, route.arg.orEmpty(), true) }
            "chat-settings" -> ChatSettingsScreen(controller, route.arg.orEmpty())
            "forward-sheet" -> ForwardSheetScreen(controller, route.arg)
            "search" -> SearchScreen(controller)
            "message-actions" -> MessageActionsScreen(controller, route.arg)
            "contacts" -> ContactsScreen(controller)
            "add-contact" -> AddContactScreen(controller, route.arg)
            "contact-profile" -> ContactProfileScreen(controller, route.arg)
            "org" -> OrgScreen(controller)
            "groups" -> GroupsScreen(controller)
            "workbench" -> WorkbenchScreen(controller)
            "files" -> FilesScreen(controller)
            "file-preview" -> FilePreviewScreen(controller, route.arg)
            "mail-list" -> MailListScreen(controller)
            "mail-login" -> MailLoginScreen(controller)
            "mail-account" -> MailAccountScreen(controller)
            "mail-read" -> MailReadScreen(controller, route.arg)
            "mail-compose" -> MailComposeScreen(controller, route.arg)
            "todo-list" -> TodoListScreen(controller)
            "todo-detail" -> TodoDetailScreen(controller, route.arg)
            "todo-edit" -> TodoEditScreen(controller, route.arg)
            "meeting-list" -> MeetingListScreen(controller)
            "meeting-schedule" -> MeetingScheduleScreen(controller)
            "meeting-room" -> MeetingRoomScreen(controller, route.arg)
            "meeting-record" -> MeetingRecordScreen(controller)
            "ai-chat" -> AiChatScreen(controller)
            "kb" -> KbScreen(controller)
            "kb-detail" -> KbDetailScreen(controller, route.arg)
            "notifications" -> NotificationsScreen(controller)
            "announcements" -> AnnouncementsScreen(controller)
            "announcement-detail" -> AnnouncementDetailScreen(controller, route.arg.orEmpty())
            "me" -> MeScreen(controller)
            "profile-edit" -> ProfileEditScreen(controller)
            "security" -> SecurityScreen(controller)
            "notification-settings" -> NotificationSettingsScreen(controller)
            "settings" -> SettingsScreen(controller)
            else -> ChatsScreen(controller)
        }
        SnackbarHost(
            hostState = snackbarHostState,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
                .padding(bottom = 72.dp),
        ) { data ->
            Box(
                modifier = Modifier
                    .padding(horizontal = 24.dp)
                    .shadow(8.dp, RoundedCornerShape(12.dp))
                    .clip(RoundedCornerShape(12.dp))
                    .background(palette.card)
                    .border(1.dp, palette.line, RoundedCornerShape(12.dp))
                    .padding(horizontal = 16.dp, vertical = 11.dp),
            ) {
                Text(
                    text = data.visuals.message,
                    fontSize = 13.sp,
                    color = palette.text,
                )
            }
        }
    }
}
