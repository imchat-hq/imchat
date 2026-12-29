package com.imchat.android.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Business
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ChevronRight
import androidx.compose.material.icons.rounded.Group
import androidx.compose.material.icons.rounded.GroupAdd
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Icon
import com.imchat.android.ui.Text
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
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.imchat.android.data.AppController
import com.imchat.android.data.Conversation
import com.imchat.android.data.DepartmentNode
import com.imchat.android.data.UserSummary
import com.imchat.android.ui.AddAction
import com.imchat.android.ui.AppTextField
import com.imchat.android.ui.Avatar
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
import com.imchat.android.ui.UserRow
import com.imchat.android.ui.formatTime
import com.imchat.android.ui.presenceColor
import com.imchat.android.ui.presenceLabel

private val BrandGradients = listOf(
    listOf(Color(0xFF4F8CFF), Color(0xFF2F6BFF)),
    listOf(Color(0xFFA78BFA), Color(0xFF6D28D9)),
    listOf(Color(0xFFFB7185), Color(0xFFE11D48)),
    listOf(Color(0xFFFBBF24), Color(0xFFEA580C)),
    listOf(Color(0xFF2DD4BF), Color(0xFF0F766E)),
    listOf(Color(0xFF34D399), Color(0xFF059669)),
    listOf(Color(0xFF38BDF8), Color(0xFF0369A1)),
    listOf(Color(0xFF94A3B8), Color(0xFF475569)),
)

@Composable
fun ContactsScreen(controller: AppController) {
    val palette = LocalPalette.current
    var query by remember { mutableStateOf("") }
    LaunchedEffect(Unit) {
        if (controller.users.isEmpty()) controller.loadContacts()
        if (controller.conversations.isEmpty()) controller.loadConversations()
    }
    val groups = controller.conversations.filter { it.isGroup }
    val groupUnread = groups.sumOf { it.unread }
    val deptCount = countDepartments(controller.departments)
    val dept = controller.me?.department.orEmpty()
    val subtitle = if (dept.isNotBlank()) {
        "$dept · ${controller.users.size} 位同事"
    } else {
        "企业通讯录 · ${controller.users.size} 位同事"
    }
    val filtered = controller.users.filter {
        query.isBlank() ||
            it.name.contains(query, true) ||
            it.username.contains(query, true) ||
            it.department.contains(query, true) ||
            it.title.contains(query, true)
    }

    ScreenShell(
        title = "通讯录",
        subtitle = subtitle,
        actions = {
            TopActionButton(Icons.Rounded.Search, "搜索") { controller.navigate("search") }
            AddAction { controller.navigate("add-contact") }
        },
        bottom = {
            BottomNav(
                current = "contacts",
                unreadChats = controller.conversations.sumOf { it.unread },
                unreadNotifications = controller.unreadNotifications,
                onSelect = { controller.switchTab(it) },
            )
        },
    ) {
        if (controller.contactsLoading && controller.users.isEmpty()) {
            LoadingView()
        } else {
            Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 16.dp)) {
                SearchBar(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = "搜索姓名、部门、手机号",
                    modifier = Modifier.padding(top = 4.dp, bottom = 10.dp),
                )
                SectionCard(padding = 0.dp) {
                    EntryRow(
                        icon = Icons.Rounded.Business,
                        title = "组织架构",
                        subtitle = "按部门查看同事 · $deptCount 个部门",
                        iconTint = palette.primary,
                        iconBg = palette.primarySoft,
                        onClick = { controller.navigate("org") },
                    )
                    EntryRow(
                        icon = Icons.Rounded.Group,
                        title = "我的群组",
                        subtitle = "${groups.size} 个群聊",
                        iconTint = palette.purple,
                        iconBg = palette.purpleSoft,
                        badge = groupUnread,
                        onClick = { controller.navigate("groups") },
                        showDivider = false,
                    )
                }
                if (filtered.isEmpty()) {
                    EmptyState(if (query.isBlank()) "暂无同事数据" else "未找到匹配的同事")
                } else {
                    val frequent = filtered.take(2)
                    val others = filtered.drop(2)
                    SectionTitle("常用联系人", "${frequent.size} 人")
                    SectionCard(padding = 0.dp) {
                        frequent.forEachIndexed { index, user ->
                            ContactUserRow(
                                user = user,
                                status = controller.presence[user.id],
                                showDivider = index < frequent.lastIndex,
                            ) {
                                controller.loadUserCard(user.id)
                                controller.navigate("contact-profile", user.id)
                            }
                        }
                    }
                    if (others.isNotEmpty()) {
                        SectionTitle("全部同事", "A - Z")
                        SectionCard(padding = 0.dp) {
                            others.forEachIndexed { index, user ->
                                ContactUserRow(
                                    user = user,
                                    status = controller.presence[user.id],
                                    showDivider = index < others.lastIndex,
                                ) {
                                    controller.loadUserCard(user.id)
                                    controller.navigate("contact-profile", user.id)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun AddContactScreen(controller: AppController, arg: String?) {
    val palette = LocalPalette.current
    val mode = when {
        arg == "group" -> "group"
        arg?.startsWith("invite:") == true -> "invite"
        else -> "normal"
    }
    val inviteConvId = if (mode == "invite") arg?.removePrefix("invite:") else null
    val keyboard = LocalSoftwareKeyboardController.current
    var query by remember { mutableStateOf("") }
    var selected by remember { mutableStateOf(setOf<String>()) }
    var groupTitle by remember { mutableStateOf("") }

    LaunchedEffect(Unit) { if (controller.users.isEmpty()) controller.loadContacts() }
    val filtered = controller.users.filter {
        query.isBlank() || it.name.contains(query, true) || it.username.contains(query, true) || it.department.contains(query, true)
    }

    ScreenShell(
        title = when (mode) {
            "group" -> "发起群聊"
            "invite" -> "邀请成员"
            else -> "添加同事"
        },
        onBack = { controller.back() },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 16.dp)) {
            if (mode == "normal") {
                if (controller.contactsLoading && controller.users.isEmpty()) {
                    LoadingView()
                } else {
                    SectionCard(modifier = Modifier.padding(top = 4.dp)) {
                        Text("搜索企业同事", fontSize = 11.sp, color = palette.muted)
                        Spacer(Modifier.height(8.dp))
                        SearchBar(
                            value = query,
                            onValueChange = { query = it },
                            placeholder = "输入手机号、邮箱或姓名",
                            highlighted = true,
                            trailing = {
                                Box(
                                    modifier = Modifier
                                        .clip(RoundedCornerShape(9.dp))
                                        .background(palette.primary)
                                        .clickable { keyboard?.hide() }
                                        .padding(horizontal = 12.dp, vertical = 5.dp),
                                ) {
                                    Text("搜索", color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                                }
                            },
                        )
                    }
                    SectionTitle("添加方式")
                    SectionCard(padding = 0.dp) {
                        EntryRow(
                            icon = Icons.Rounded.QrCodeScanner,
                            title = "扫一扫添加",
                            subtitle = "扫描同事名片二维码",
                            iconTint = palette.purple,
                            iconBg = palette.purpleSoft,
                            iconSize = 36.dp,
                            iconRadius = 12.dp,
                        ) { controller.navigate("scan") }
                        EntryRow(
                            icon = Icons.Rounded.Business,
                            title = "从组织架构选择",
                            subtitle = "按部门查找企业同事",
                            iconTint = palette.primary,
                            iconBg = palette.primarySoft,
                            iconSize = 36.dp,
                            iconRadius = 12.dp,
                        ) { controller.navigate("org") }
                        EntryRow(
                            icon = Icons.Rounded.GroupAdd,
                            title = "创建群聊",
                            subtitle = "邀请同事加入群聊",
                            iconTint = palette.green,
                            iconBg = palette.greenSoft,
                            iconSize = 36.dp,
                            iconRadius = 12.dp,
                        ) { controller.navigate("add-contact", "group") }
                        EntryRow(
                            icon = Icons.Rounded.QrCode2,
                            title = "我的二维码",
                            subtitle = "分享个人名片给同事扫码",
                            iconTint = palette.amber,
                            iconBg = palette.amberSoft,
                            iconSize = 36.dp,
                            iconRadius = 12.dp,
                            showDivider = false,
                        ) { controller.navigate("my-qr") }
                    }
                    SectionTitle("同事列表", "${filtered.size} 人")
                    if (filtered.isEmpty()) {
                        EmptyState("未找到匹配的同事")
                    } else {
                        SectionCard(padding = 0.dp) {
                            filtered.forEachIndexed { index, user ->
                                ContactUserRow(
                                    user = user,
                                    status = controller.presence[user.id],
                                    showDivider = index < filtered.lastIndex,
                                    showPresenceTag = false,
                                    trailingTag = "已添加",
                                ) {
                                    controller.loadUserCard(user.id)
                                    controller.navigate("contact-profile", user.id)
                                }
                            }
                        }
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(top = 12.dp)
                            .clip(RoundedCornerShape(18.dp))
                            .background(palette.primarySoft)
                            .padding(12.dp),
                    ) {
                        Icon(Icons.Rounded.Info, contentDescription = null, tint = palette.primary, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(8.dp))
                        Text(
                            "仅可添加企业通讯录内的同事；外部联系人添加需管理员开启外部协作能力。",
                            fontSize = 11.sp,
                            color = palette.sub,
                            lineHeight = 17.sp,
                        )
                    }
                }
            } else {
                if (mode == "group") {
                    AppTextField(value = groupTitle, onValueChange = { groupTitle = it }, placeholder = "群名称")
                    Spacer(Modifier.height(8.dp))
                }
                SearchBar(
                    value = query,
                    onValueChange = { query = it },
                    placeholder = "按姓名、账号或部门搜索",
                    modifier = Modifier.padding(top = 4.dp),
                )
                Spacer(Modifier.height(10.dp))
                if (controller.contactsLoading && controller.users.isEmpty()) {
                    LoadingView()
                } else if (filtered.isEmpty()) {
                    EmptyState("未找到匹配的同事")
                } else {
                    SectionCard(padding = 0.dp) {
                        filtered.forEachIndexed { index, user ->
                            val checked = selected.contains(user.id)
                            SelectableUserRow(
                                user = user,
                                status = controller.presence[user.id],
                                checked = checked,
                                showDivider = index < filtered.lastIndex,
                            ) {
                                selected = if (checked) selected - user.id else selected + user.id
                            }
                        }
                    }
                }
                Spacer(Modifier.height(16.dp))
                Text("已选择 ${selected.size} 人", fontSize = 12.sp, color = palette.sub)
                Spacer(Modifier.height(8.dp))
                PrimaryButton(
                    text = if (mode == "group") "创建群聊" else "邀请加入群聊",
                    enabled = selected.isNotEmpty() && (mode != "group" || groupTitle.isNotBlank()),
                    onClick = {
                        if (mode == "group") {
                            controller.createGroup(groupTitle.trim(), selected.toList()) { conv ->
                                controller.back()
                                controller.navigate("chat-group", conv.id)
                            }
                        } else if (inviteConvId != null) {
                            controller.inviteMembers(inviteConvId, selected.toList())
                            controller.back()
                        }
                    },
                )
            }
        }
    }
}

@Composable
fun ContactProfileScreen(controller: AppController, userId: String?) {
    val palette = LocalPalette.current
    val myId = controller.meInfo?.userId ?: controller.me?.id
    val isSelf = !userId.isNullOrBlank() && userId == myId
    LaunchedEffect(userId, isSelf) {
        if (!userId.isNullOrBlank()) {
            if (isSelf) {
                if (controller.profile?.user?.id != userId) controller.refreshProfile()
            } else {
                if (controller.users.isEmpty()) controller.loadContacts()
                if (controller.conversations.isEmpty()) controller.loadConversations()
                controller.loadUserCard(userId)
            }
        }
    }
    ScreenShell(title = "个人资料", onBack = { controller.back() }) {
        val selfProfile = controller.profile?.takeIf { isSelf && it.user.id == userId }
        val card = controller.currentCard?.takeIf { !isSelf && it.user.id == userId }
        if ((isSelf && selfProfile == null) || (!isSelf && card == null)) {
            LoadingView()
        } else {
            val user = if (isSelf) selfProfile!!.user else card!!.user
            val phone = if (isSelf) selfProfile!!.phone else card!!.phone
            val landline = if (isSelf) selfProfile!!.landline else card!!.landline
            val email = if (isSelf) selfProfile!!.email else card!!.email
            val birthday = if (isSelf) selfProfile!!.birthday else card!!.birthday
            val bio = if (isSelf) selfProfile!!.bio else card!!.bio
            val status = controller.presence[user.id] ?: user.status
            val commonGroups = if (isSelf) emptyList() else controller.conversations.filter { it.isGroup && it.members.contains(user.id) }
            Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 16.dp)) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 4.dp)
                        .clip(RoundedCornerShape(18.dp))
                        .background(
                            Brush.linearGradient(
                                listOf(palette.primary.copy(alpha = 0.10f), palette.purple.copy(alpha = 0.06f)),
                            ),
                        )
                        .padding(14.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Avatar(user.name, user.avatarColor, 78.dp, presence = status, avatar = user.avatar)
                    Spacer(Modifier.height(10.dp))
                    Text(user.name, fontSize = 19.sp, fontWeight = FontWeight.Bold, color = palette.text)
                    Spacer(Modifier.height(3.dp))
                    Text(
                        listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "未设置部门" },
                        fontSize = 11.5.sp,
                        color = palette.muted,
                    )
                    Spacer(Modifier.height(8.dp))
                    PresenceTag(status, withDot = true)
                }
                SectionCard(modifier = Modifier.padding(top = 12.dp)) {
                    KvRow("手机号", phone.ifBlank { "未设置" })
                    KvRow("办公座机", landline.ifBlank { "未设置" })
                    KvRow(
                        label = "企业邮箱",
                        value = email.ifBlank { "未设置" },
                        valueColor = if (email.isNotBlank()) palette.primary else palette.muted,
                    )
                    KvRow("所属部门", user.departmentPath.ifBlank { user.department }.ifBlank { "未设置" })
                    KvRow("职务", user.title.ifBlank { "未设置" })
                    KvRow("生日", birthday.ifBlank { "未设置" }, showDivider = false)
                }
                Row(
                    modifier = Modifier.fillMaxWidth().padding(top = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    PrimaryButton(
                        text = if (isSelf) "编辑资料" else "发消息",
                        onClick = {
                            if (isSelf) controller.navigate("profile-edit") else controller.createDm(user.id)
                        },
                        modifier = Modifier.weight(1f),
                    )
                    SecondaryButton(
                        text = "查看二维码",
                        onClick = { controller.navigate("my-qr", user.id) },
                        modifier = Modifier.weight(1f),
                    )
                }
                if (commonGroups.isNotEmpty()) {
                    SectionCard(
                        modifier = Modifier.padding(top = 12.dp),
                        onClick = { controller.navigate("groups") },
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(modifier = Modifier.weight(1f)) {
                                Text("最近共同群聊", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = palette.text)
                                Spacer(Modifier.height(4.dp))
                                Text(
                                    commonGroups.joinToString(" · ") { it.name },
                                    fontSize = 11.sp,
                                    color = palette.muted,
                                    lineHeight = 16.sp,
                                )
                            }
                            Spacer(Modifier.width(8.dp))
                            Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
                        }
                    }
                }
                if (bio.isNotBlank()) {
                    SectionCard(modifier = Modifier.padding(top = 12.dp)) {
                        Text("个人简介", fontSize = 12.sp, fontWeight = FontWeight.Bold, color = palette.text)
                        Spacer(Modifier.height(6.dp))
                        Text(bio, fontSize = 12.5.sp, color = palette.sub, lineHeight = 19.sp)
                    }
                }
                Spacer(Modifier.height(12.dp))
                Text(
                    if (isSelf) "可在“编辑资料”中修改个人信息" else "手机号与生日已由服务端掩码展示；座机、邮箱对同事可见",
                    fontSize = 10.5.sp,
                    color = palette.muted,
                    lineHeight = 16.sp,
                )
            }
        }
    }
}

@Composable
fun OrgScreen(controller: AppController) {
    val palette = LocalPalette.current
    var expanded by remember { mutableStateOf(setOf<String>()) }
    var selectedDept by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(Unit) { if (controller.departments.isEmpty()) controller.loadContacts() }
    val deptCount = countDepartments(controller.departments)

    ScreenShell(title = "组织架构", onBack = { controller.back() }) {
        when {
            controller.contactsLoading && controller.departments.isEmpty() -> LoadingView()
            controller.departments.isEmpty() -> EmptyState("暂无组织架构数据")
            else -> {
                Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 16.dp)) {
                    SectionCard(modifier = Modifier.padding(top = 4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                modifier = Modifier
                                    .size(44.dp)
                                    .clip(RoundedCornerShape(14.dp))
                                    .background(Brush.linearGradient(listOf(Color(0xFF6F8BFF), Color(0xFF2F6BFF)))),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(Icons.Rounded.Business, contentDescription = null, tint = Color.White, modifier = Modifier.size(22.dp))
                            }
                            Spacer(Modifier.width(11.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text("企业组织架构", fontSize = 14.sp, fontWeight = FontWeight.Bold, color = palette.text)
                                Spacer(Modifier.height(2.dp))
                                Text(
                                    "$deptCount 个部门 · ${controller.users.size} 位同事",
                                    fontSize = 11.sp,
                                    color = palette.muted,
                                )
                            }
                        }
                    }
                    SectionTitle("部门", "点击查看成员")
                    SectionCard(padding = 0.dp) {
                        controller.departments.forEachIndexed { index, node ->
                            DeptRow(
                                node = node,
                                depth = 0,
                                colorIndex = index,
                                expanded = expanded,
                                isLast = index == controller.departments.lastIndex,
                            ) { id ->
                                expanded = if (expanded.contains(id)) expanded - id else expanded + id
                                selectedDept = id
                                controller.loadDepartmentMembers(id)
                            }
                        }
                    }
                    if (selectedDept != null) {
                        val selectedName = findDepartmentName(controller.departments, selectedDept)
                        SectionTitle(
                            if (selectedName.isNotBlank()) "$selectedName · 成员" else "部门成员",
                            "${controller.departmentMembers.size} 人",
                        )
                        if (controller.departmentMembers.isEmpty()) {
                            EmptyState("该部门暂无成员")
                        } else {
                            SectionCard(padding = 0.dp) {
                                controller.departmentMembers.forEachIndexed { index, user ->
                                    UserRow(user, controller.presence[user.id] ?: "offline") {
                                        controller.loadUserCard(user.id)
                                        controller.navigate("contact-profile", user.id)
                                    }
                                    if (index < controller.departmentMembers.lastIndex) RowDivider()
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun DeptRow(
    node: DepartmentNode,
    depth: Int,
    colorIndex: Int,
    expanded: Set<String>,
    isLast: Boolean,
    onToggle: (String) -> Unit,
) {
    val palette = LocalPalette.current
    val isExpanded = expanded.contains(node.id)
    val hasChildren = node.children.isNotEmpty()
    val gradient = BrandGradients[colorIndex % BrandGradients.size]
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onToggle(node.id) }
                .padding(start = (14 + depth * 16).dp, end = 14.dp, top = 11.dp, bottom = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(36.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(Brush.linearGradient(gradient)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Business, contentDescription = null, tint = Color.White, modifier = Modifier.size(17.dp))
            }
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    node.name,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                val childDesc = node.children.joinToString(" / ") { it.name }
                if (childDesc.isNotBlank()) {
                    Spacer(Modifier.height(2.dp))
                    Text(childDesc, fontSize = 11.5.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            Spacer(Modifier.width(8.dp))
            Text("${node.totalMemberCount} 人", fontSize = 11.sp, color = palette.muted)
            Spacer(Modifier.width(4.dp))
            Icon(
                imageVector = if (isExpanded && hasChildren) Icons.Rounded.KeyboardArrowDown else Icons.Rounded.ChevronRight,
                contentDescription = null,
                tint = palette.muted,
                modifier = Modifier.size(16.dp),
            )
        }
        if ((isExpanded && hasChildren) || !isLast) RowDivider()
        if (isExpanded) {
            node.children.forEachIndexed { index, child ->
                DeptRow(
                    node = child,
                    depth = depth + 1,
                    colorIndex = colorIndex,
                    expanded = expanded,
                    isLast = isLast && index == node.children.lastIndex,
                    onToggle = onToggle,
                )
            }
        }
    }
}

@Composable
fun GroupsScreen(controller: AppController) {
    val palette = LocalPalette.current
    var query by remember { mutableStateOf("") }
    LaunchedEffect(Unit) {
        if (controller.conversations.isEmpty()) controller.loadConversations()
        if (controller.contactGroups.isEmpty()) controller.loadContacts()
    }
    val groups = controller.conversations.filter { it.isGroup }
    val filteredGroups = groups.filter { query.isBlank() || it.name.contains(query, true) }

    ScreenShell(
        title = "我的群组",
        onBack = { controller.back() },
        actions = { AddAction { controller.navigate("add-contact", "group") } },
    ) {
        Column(modifier = Modifier.padding(horizontal = 14.dp).padding(bottom = 16.dp)) {
            SearchBar(
                value = query,
                onValueChange = { query = it },
                placeholder = "搜索群聊",
                modifier = Modifier.padding(top = 4.dp, bottom = 10.dp),
            )
            when {
                controller.conversationsLoading && controller.conversations.isEmpty() -> LoadingView()
                groups.isEmpty() -> EmptyState("暂无群聊")
                filteredGroups.isEmpty() -> EmptyState("未找到匹配的群聊")
                else -> SectionCard(padding = 0.dp) {
                    filteredGroups.forEachIndexed { index, conv ->
                        GroupRow(
                            controller = controller,
                            conv = conv,
                            colorIndex = index,
                            showDivider = index < filteredGroups.lastIndex,
                        )
                    }
                }
            }
            if (controller.contactGroups.isNotEmpty()) {
                SectionTitle("个人分组", "${controller.contactGroups.size} 个")
                SectionCard(padding = 0.dp) {
                    controller.contactGroups.forEachIndexed { index, group ->
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 11.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(34.dp)
                                    .clip(RoundedCornerShape(11.dp))
                                    .background(palette.primarySoft),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(Icons.Rounded.Person, contentDescription = null, tint = palette.primary, modifier = Modifier.size(17.dp))
                            }
                            Spacer(Modifier.width(11.dp))
                            Text(
                                group.name,
                                fontSize = 13.5.sp,
                                fontWeight = FontWeight.SemiBold,
                                color = palette.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text("${group.memberCount} 人", fontSize = 11.sp, color = palette.muted)
                        }
                        if (index < controller.contactGroups.lastIndex) RowDivider()
                    }
                }
            }
        }
    }
}

@Composable
private fun GroupRow(
    controller: AppController,
    conv: Conversation,
    colorIndex: Int,
    showDivider: Boolean,
) {
    val palette = LocalPalette.current
    val gradient = BrandGradients[colorIndex % BrandGradients.size]
    val last = controller.messages[conv.id]?.lastOrNull()
    val preview = messagePreview(controller, conv)
    val desc = buildString {
        append("${conv.members.size} 人")
        if (preview.isNotBlank()) append(" · ").append(preview)
    }
    val time = formatTime(last?.ts?.takeIf { it > 0 } ?: conv.lastMsgTs)
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { controller.openConversation(conv) }
                .padding(horizontal = 14.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(34.dp)
                    .clip(RoundedCornerShape(11.dp))
                    .background(Brush.linearGradient(gradient)),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Rounded.Group, contentDescription = null, tint = Color.White, modifier = Modifier.size(17.dp))
            }
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    conv.name,
                    fontSize = 13.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                Text(desc, fontSize = 11.5.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (time.isNotBlank() || conv.unread > 0) {
                Spacer(Modifier.width(8.dp))
                Column(horizontalAlignment = Alignment.End) {
                    if (time.isNotBlank()) {
                        Text(time, fontSize = 10.5.sp, color = palette.muted)
                    }
                    if (conv.unread > 0) {
                        Spacer(Modifier.height(5.dp))
                        Box(
                            modifier = Modifier
                                .clip(RoundedCornerShape(999.dp))
                                .background(palette.red)
                                .padding(horizontal = 5.dp, vertical = 1.dp),
                        ) {
                            Text(
                                if (conv.unread > 99) "99+" else conv.unread.toString(),
                                color = Color.White,
                                fontSize = 10.sp,
                                fontWeight = FontWeight.Bold,
                            )
                        }
                    }
                }
            }
        }
        if (showDivider) RowDivider()
    }
}

private fun messagePreview(controller: AppController, conv: Conversation): String {
    val last = controller.messages[conv.id]?.lastOrNull() ?: return ""
    val sender = when {
        last.senderId == controller.me?.id -> "我"
        else -> controller.userById(last.senderId)?.name ?: ""
    }
    val content = when {
        last.payload.recallMsgId.isNotBlank() -> "消息已撤回"
        last.payload.location != null -> "[位置] ${last.payload.location?.name?.ifBlank { last.payload.location?.address }.orEmpty()}"
        last.payload.voice != null -> "[语音] ${maxOf(1, last.payload.voice?.duration ?: 0)}\""
        last.payload.file != null -> when {
            last.payload.file?.mime?.startsWith("image/") == true -> "[图片]"
            last.payload.file?.mime?.startsWith("video/") == true -> "[视频]"
            else -> "[文件] ${last.payload.file?.name.orEmpty()}"
        }
        last.payload.text.isNotBlank() -> last.payload.text
        last.payload.meetingInvite != null -> "[会议邀请] ${last.payload.meetingInvite?.title.orEmpty()}"
        else -> "[消息]"
    }
    return if (sender.isNotBlank()) "$sender：$content" else content
}

@Composable
private fun SearchBar(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    modifier: Modifier = Modifier,
    highlighted: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
) {
    val palette = LocalPalette.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(40.dp)
            .clip(RoundedCornerShape(13.dp))
            .background(palette.card)
            .border(1.dp, if (highlighted) palette.primary else palette.line, RoundedCornerShape(13.dp))
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Icons.Rounded.Search, contentDescription = null, tint = palette.muted, modifier = Modifier.size(15.dp))
        Spacer(Modifier.width(8.dp))
        BasicTextField(
            value = value,
            onValueChange = onValueChange,
            modifier = Modifier.weight(1f),
            singleLine = true,
            textStyle = TextStyle(fontSize = 12.5.sp, color = palette.text),
            cursorBrush = SolidColor(palette.primary),
            decorationBox = { innerTextField ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (value.isEmpty()) {
                        Text(
                            placeholder,
                            fontSize = 12.5.sp,
                            color = palette.muted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    innerTextField()
                }
            },
        )
        if (trailing != null) {
            Spacer(Modifier.width(8.dp))
            trailing()
        }
    }
}

@Composable
private fun SectionTitle(title: String, trailing: String = "") {
    val palette = LocalPalette.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 2.dp, end = 2.dp, top = 16.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, fontSize = 12.5.sp, fontWeight = FontWeight.Bold, color = palette.text, modifier = Modifier.weight(1f))
        if (trailing.isNotBlank()) {
            Text(trailing, fontSize = 11.sp, color = palette.muted)
        }
    }
}

@Composable
private fun RowDivider() {
    val palette = LocalPalette.current
    Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(palette.line))
}

@Composable
private fun PresenceTag(status: String?, withDot: Boolean = false) {
    val palette = LocalPalette.current
    val (bg, fg) = when (status) {
        "online" -> palette.greenSoft to palette.green
        "meeting" -> palette.amberSoft to palette.amber
        "busy" -> palette.redSoft to palette.red
        else -> palette.cardAlt to palette.sub
    }
    Row(
        modifier = Modifier
            .clip(RoundedCornerShape(6.dp))
            .background(bg)
            .padding(horizontal = 7.dp, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (withDot) {
            Box(Modifier.size(6.dp).clip(CircleShape).background(presenceColor(status)))
            Spacer(Modifier.width(4.dp))
        }
        Text(presenceLabel(status), fontSize = 10.sp, fontWeight = FontWeight.Medium, color = fg)
    }
}

@Composable
private fun EntryRow(
    icon: ImageVector,
    title: String,
    subtitle: String,
    iconTint: Color,
    iconBg: Color,
    showDivider: Boolean = true,
    badge: Int = 0,
    iconSize: Dp = 34.dp,
    iconRadius: Dp = 11.dp,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onClick() }
                .padding(horizontal = 14.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(iconSize)
                    .clip(RoundedCornerShape(iconRadius))
                    .background(iconBg),
                contentAlignment = Alignment.Center,
            ) {
                Icon(icon, contentDescription = null, tint = iconTint, modifier = Modifier.size(17.dp))
            }
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    title,
                    fontSize = 13.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle.isNotBlank()) {
                    Spacer(Modifier.height(2.dp))
                    Text(subtitle, fontSize = 11.5.sp, color = palette.muted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
            if (badge > 0) {
                Spacer(Modifier.width(6.dp))
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(999.dp))
                        .background(palette.red)
                        .padding(horizontal = 5.dp, vertical = 1.dp),
                ) {
                    Text(
                        if (badge > 99) "99+" else badge.toString(),
                        color = Color.White,
                        fontSize = 10.sp,
                        fontWeight = FontWeight.Bold,
                    )
                }
            }
            Spacer(Modifier.width(4.dp))
            Icon(Icons.Rounded.ChevronRight, contentDescription = null, tint = palette.muted, modifier = Modifier.size(16.dp))
        }
        if (showDivider) RowDivider()
    }
}

@Composable
private fun ContactUserRow(
    user: UserSummary,
    status: String?,
    showDivider: Boolean,
    showPresenceTag: Boolean = true,
    trailingTag: String? = null,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onClick() }
                .padding(horizontal = 14.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Avatar(user.name, user.avatarColor, 34.dp, presence = status ?: "offline", avatar = user.avatar)
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        user.name,
                        fontSize = 13.5.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = palette.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (showPresenceTag) {
                        Spacer(Modifier.width(6.dp))
                        PresenceTag(status)
                    }
                    if (!trailingTag.isNullOrBlank()) {
                        Spacer(Modifier.width(6.dp))
                        Pill(trailingTag, palette.cardAlt, palette.sub)
                    }
                }
                Spacer(Modifier.height(2.dp))
                Text(
                    listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "@${user.username}" },
                    fontSize = 11.5.sp,
                    color = palette.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (showDivider) RowDivider()
    }
}

@Composable
private fun SelectableUserRow(
    user: UserSummary,
    status: String?,
    checked: Boolean,
    showDivider: Boolean,
    onClick: () -> Unit,
) {
    val palette = LocalPalette.current
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onClick() }
                .padding(horizontal = 14.dp, vertical = 11.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(20.dp)
                    .clip(RoundedCornerShape(6.dp))
                    .background(if (checked) palette.primary else palette.cardAlt)
                    .border(1.dp, if (checked) palette.primary else palette.line, RoundedCornerShape(6.dp)),
                contentAlignment = Alignment.Center,
            ) {
                if (checked) {
                    Icon(Icons.Rounded.Check, contentDescription = null, tint = Color.White, modifier = Modifier.size(14.dp))
                }
            }
            Spacer(Modifier.width(10.dp))
            Avatar(user.name, user.avatarColor, 34.dp, presence = status ?: "offline", avatar = user.avatar)
            Spacer(Modifier.width(11.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    user.name,
                    fontSize = 13.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = palette.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    listOf(user.department, user.title).filter { it.isNotBlank() }.joinToString(" · ").ifBlank { "@${user.username}" },
                    fontSize = 11.5.sp,
                    color = palette.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (showDivider) RowDivider()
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
            Text(label, fontSize = 12.5.sp, color = palette.muted)
            Spacer(Modifier.width(16.dp))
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
        if (showDivider) RowDivider()
    }
}

private fun countDepartments(nodes: List<DepartmentNode>): Int =
    nodes.sumOf { 1 + countDepartments(it.children) }

private fun findDepartmentName(nodes: List<DepartmentNode>, id: String?): String {
    if (id == null) return ""
    nodes.forEach { node ->
        if (node.id == id) return node.name
        val found = findDepartmentName(node.children, id)
        if (found.isNotBlank()) return found
    }
    return ""
}
