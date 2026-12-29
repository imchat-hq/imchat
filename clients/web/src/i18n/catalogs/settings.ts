/**
 * settings 领域文案
 */
export const settingsZh = {
  // 个人中心：聊天（表情特效与置顶管理）
  'settings.chat.emojiEffectTitle': '表情特效',
  'settings.chat.emojiEffectDesc':
    '发送或接收动态表情时，在聊天区中心播放放大、放射光线等全屏特效。关闭后仍可正常发送和显示动态表情。',
  'settings.chat.emojiEffectLabel': '显示表情特效',
  'settings.chat.pinTitle': '聊天置顶',
  'settings.chat.pinDesc':
    '在消息列表中将会话图钉置顶（悬停会话行显示图钉按钮），置顶会话恒排在列表最前。此处可一键取消置顶。',
  'settings.chat.emptyPinned': '暂无置顶会话',
  'settings.chat.memberCount': '{count} 名成员',
  'settings.chat.privateChat': '单聊',
  'settings.chat.unpin': '取消置顶',
  'settings.chat.group': '群聊',
  'settings.chat.direct': '私聊',

  // 个人中心：待办（提醒与便利贴偏好）
  'settings.todo.remindTitle': '提醒时间',
  'settings.todo.remindDesc':
    '新建待办时默认使用的「开始前提醒」分钟数；单个待办仍可在详情里单独调整。',
  'settings.todo.defaultRemind': '默认提前提醒',
  'settings.todo.noRemind': '不提醒',
  'settings.todo.beforeMinutes': '开始前 {minutes} 分钟',
  'settings.todo.stickyTitle': '便利贴',
  'settings.todo.stickyDesc':
    '桌面端为屏幕右侧置顶浮窗，浏览器端为页面内便利贴；到期自动关闭。',
  'settings.todo.startSticky': '开始提醒停留',
  'settings.todo.endSticky': '到期提醒停留',
  'settings.todo.seconds': '{seconds} 秒',
  'settings.todo.switchesTitle': '提醒开关',
  'settings.todo.endReminder': '到期提醒',
  'settings.todo.endReminderHint': '结束时间到点弹「待办已到期」便利贴',
  'settings.todo.systemNotify': '系统通知（浏览器）',
  'settings.todo.systemNotifyHint': '标签页在后台时推送系统通知，需浏览器通知授权',

  // 个人中心：个人信息
  'settings.profile.loadFailed': '资料加载失败，请刷新重试',
  'settings.profile.avatarSaved': '头像已保存',
  'settings.profile.avatarSaveFailed': '头像保存失败',
  'settings.profile.saved': '已保存，通讯录与聊天中的资料即时更新',
  'settings.profile.saveFailed': '保存失败',
  'settings.profile.noTitleDept': '未设置职务与部门',
  'settings.profile.avatarSaving': '头像保存中…',
  'settings.profile.changeAvatar': '更换头像',
  'settings.profile.basicInfo': '基本信息',
  'settings.profile.nickname': '昵称',
  'settings.profile.nicknamePlaceholder': '1~32 字符',
  'settings.profile.gender': '性别',
  'settings.profile.notSet': '未设置',
  'settings.profile.male': '男',
  'settings.profile.female': '女',
  'settings.profile.birthday': '生日',
  'settings.profile.department': '部门',
  'settings.profile.departmentPlaceholder': '由管理员维护',
  'settings.profile.departmentReadonly': '部门归属由管理员维护，如需调整请联系管理员',
  'settings.profile.jobTitle': '职务',
  'settings.profile.jobTitlePlaceholder': '如：产品经理（选填）',
  'settings.profile.account': '账号',
  'settings.profile.accountReadonly': '账号不可修改',
  'settings.profile.contactInfo': '联系方式',
  'settings.profile.phone': '手机号',
  'settings.profile.optional': '选填',
  'settings.profile.landline': '座机号',
  'settings.profile.landlinePlaceholder': '如：010-8888-6666（选填）',
  'settings.profile.email': '邮箱',
  'settings.profile.privacyHint': '手机号 / 座机 / 邮箱 / 生日 / 签名仅本人与管理员可见',
  'settings.profile.bioTitle': '个性签名',
  'settings.profile.bioLabel': '一句话介绍自己',
  'settings.profile.footHint': '保存后即时同步至通讯录、聊天与侧边栏',
  'settings.profile.saving': '保存中…',
  'settings.profile.save': '保存修改',

  // 个人中心：安全设置（动码令）
  'settings.security.title': '安全设置',
  'settings.security.subtitle': '账户安全与双因素认证（动码令）管理',
  'settings.security.copyFailed': '复制失败（浏览器权限限制），请手动选择复制',
  'settings.security.copy': '复制',
  'settings.security.copied': '已复制',
  'settings.security.totp.title': '动码令（TOTP 双因素认证）',
  'settings.security.totp.desc':
    '动码令由管理员统一启用。启用后，登录除账号密码外还需输入手机验证器生成的 6 位动态码（30 秒刷新）。绑定信息只展示一次，请立即用手机验证器扫码或手工录入。',
  'settings.security.totp.generateFailed': '生成绑定信息失败',
  'settings.security.totp.codeRequired': '请输入手机验证器上的 6 位数字',
  'settings.security.totp.verifyFailed': '验证码校验失败',
  'settings.security.totp.bindMethodAria': '绑定方式',
  'settings.security.totp.scanBind': '扫码绑定',
  'settings.security.totp.manualEntry': '手动录入',
  'settings.security.totp.manualHint': '在手机验证器中选择手动添加，准备输入密钥。',
  'settings.security.totp.scanHint':
    '打开手机验证器，选择添加账号，再扫描下方生成的二维码。',
  'settings.security.totp.regenerateWarn': '生成后旧密钥立即失效。',
  'settings.security.totp.rebindConfirm': '若已绑定，请确认需要重新绑定。',
  'settings.security.totp.generating': '生成中…',
  'settings.security.totp.generateManual': '生成手动录入密钥',
  'settings.security.totp.generateQr': '生成绑定二维码',
  'settings.security.totp.manualSetupHint':
    '在验证器中选择手动添加，类型选「基于时间」，输入下方密钥。',
  'settings.security.totp.secretLabel': '密钥（Base32，可手工录入）',
  'settings.security.totp.uriLabel': 'otpauth URI（可导入验证器）',
  'settings.security.totp.qrTitle': '动码令绑定二维码',
  'settings.security.totp.qrHint': '打开 LazyCoffee 等验证器，选择添加账号并扫描二维码。',
  'settings.security.totp.secretWarn':
    '二维码和密钥都能生成动态口令，请勿分享或截图。切换方式不会更换密钥。',
  'settings.security.totp.codePlaceholder': '输入手机验证器上的 6 位验证码',
  'settings.security.totp.verifying': '校验中…',
  'settings.security.totp.confirmBind': '确认绑定',
  'settings.security.totp.closeSetup': '关闭绑定信息',
  'settings.security.totp.regenerateConfirm':
    '重新生成会让当前二维码和密钥立即失效，确定继续？',
  'settings.security.totp.regenerate': '重新生成',
  'settings.security.totp.success':
    '✅ 动码令绑定成功：下次登录需要输入手机验证器上的 6 位动态码。',
  'settings.security.totp.rebind': '重新绑定',

  // 个人中心：安全设置（修改密码）
  'settings.security.password.title': '修改密码',
  'settings.security.password.badge': '安全',
  'settings.security.password.desc':
    '仅本地账号支持在此修改密码；企业目录（LDAP）账号请在企业目录中修改，忘记密码请联系管理员重置。修改成功后当前及所有已登录会话将失效，需使用新密码重新登录。',
  'settings.security.password.length': '新密码需 8~64 字符',
  'settings.security.password.mismatch': '两次输入的新密码不一致',
  'settings.security.password.sameAsOld': '新密码不能与原密码相同',
  'settings.security.password.changedNotice': '密码已修改，请使用新密码重新登录',
  'settings.security.password.changeFailed': '修改密码失败',
  'settings.security.password.oldPlaceholder': '原密码',
  'settings.security.password.newPlaceholder': '新密码（8-64 位）',
  'settings.security.password.confirmPlaceholder': '确认新密码',
  'settings.security.password.submitting': '提交中…',
} as const;

export const settingsEn: Record<keyof typeof settingsZh, string> = {
  // Settings: Chat (emoji effects and pinned chats)
  'settings.chat.emojiEffectTitle': 'Emoji effects',
  'settings.chat.emojiEffectDesc':
    'Play a full-screen zoom and ray burst effect in the center of the chat when sending or receiving animated emojis. Animated emojis still work normally when disabled.',
  'settings.chat.emojiEffectLabel': 'Show emoji effects',
  'settings.chat.pinTitle': 'Pinned chats',
  'settings.chat.pinDesc':
    'Pin conversations in the message list (hover a conversation row to show the pin button); pinned conversations always stay at the top. You can unpin them here with one click.',
  'settings.chat.emptyPinned': 'No pinned conversations',
  'settings.chat.memberCount': '{count} members',
  'settings.chat.privateChat': 'Direct chat',
  'settings.chat.unpin': 'Unpin',
  'settings.chat.group': 'Group chat',
  'settings.chat.direct': 'Direct chat',

  // Settings: To-dos (reminder and sticky note preferences)
  'settings.todo.remindTitle': 'Reminder time',
  'settings.todo.remindDesc':
    'Default "remind before start" minutes for new to-dos; each to-do can still be adjusted individually in its details.',
  'settings.todo.defaultRemind': 'Default advance reminder',
  'settings.todo.noRemind': 'No reminder',
  'settings.todo.beforeMinutes': '{minutes} minutes before start',
  'settings.todo.stickyTitle': 'Sticky notes',
  'settings.todo.stickyDesc':
    'On desktop it appears as an always-on-top floating window on the right side of the screen; in the browser it appears as an in-page sticky note. It closes automatically when expired.',
  'settings.todo.startSticky': 'Start reminder duration',
  'settings.todo.endSticky': 'Due reminder duration',
  'settings.todo.seconds': '{seconds} seconds',
  'settings.todo.switchesTitle': 'Reminder switches',
  'settings.todo.endReminder': 'Due reminder',
  'settings.todo.endReminderHint':
    'Show a "To-do is due" sticky note when the end time is reached',
  'settings.todo.systemNotify': 'System notifications (browser)',
  'settings.todo.systemNotifyHint':
    'Push system notifications when the tab is in the background; requires browser notification permission',

  // Settings: Profile
  'settings.profile.loadFailed': 'Failed to load profile. Please refresh and try again.',
  'settings.profile.avatarSaved': 'Avatar saved',
  'settings.profile.avatarSaveFailed': 'Failed to save avatar',
  'settings.profile.saved': 'Saved. Your profile updates immediately in contacts and chats.',
  'settings.profile.saveFailed': 'Failed to save',
  'settings.profile.noTitleDept': 'No job title or department set',
  'settings.profile.avatarSaving': 'Saving avatar…',
  'settings.profile.changeAvatar': 'Change avatar',
  'settings.profile.basicInfo': 'Basic information',
  'settings.profile.nickname': 'Nickname',
  'settings.profile.nicknamePlaceholder': '1–32 characters',
  'settings.profile.gender': 'Gender',
  'settings.profile.notSet': 'Not set',
  'settings.profile.male': 'Male',
  'settings.profile.female': 'Female',
  'settings.profile.birthday': 'Birthday',
  'settings.profile.department': 'Department',
  'settings.profile.departmentPlaceholder': 'Managed by administrators',
  'settings.profile.departmentReadonly': 'Department is managed by administrators. Contact an administrator to change it.',
  'settings.profile.jobTitle': 'Job title',
  'settings.profile.jobTitlePlaceholder': 'e.g. Product Manager (optional)',
  'settings.profile.account': 'Account',
  'settings.profile.accountReadonly': 'Account cannot be changed',
  'settings.profile.contactInfo': 'Contact information',
  'settings.profile.phone': 'Mobile phone',
  'settings.profile.optional': 'Optional',
  'settings.profile.landline': 'Landline',
  'settings.profile.landlinePlaceholder': 'e.g. 010-8888-6666 (optional)',
  'settings.profile.email': 'Email',
  'settings.profile.privacyHint':
    'Phone / landline / email / birthday / bio are visible only to you and administrators',
  'settings.profile.bioTitle': 'Personal bio',
  'settings.profile.bioLabel': 'Introduce yourself in one sentence',
  'settings.profile.footHint':
    'Changes sync immediately to contacts, chats and the sidebar after saving',
  'settings.profile.saving': 'Saving…',
  'settings.profile.save': 'Save changes',

  // Settings: Security (TOTP)
  'settings.security.title': 'Security settings',
  'settings.security.subtitle':
    'Account security and two-factor authentication (TOTP) management',
  'settings.security.copyFailed':
    'Copy failed (browser permission restriction). Please select and copy manually.',
  'settings.security.copy': 'Copy',
  'settings.security.copied': 'Copied',
  'settings.security.totp.title': 'TOTP (two-factor authentication)',
  'settings.security.totp.desc':
    'TOTP is enabled by your administrator. Once enabled, signing in requires a 6-digit code from your authenticator app (refreshed every 30 seconds) in addition to your account and password. Binding information is shown only once, so scan the QR code or enter it manually in your authenticator app right away.',
  'settings.security.totp.generateFailed': 'Failed to generate binding information',
  'settings.security.totp.codeRequired':
    'Enter the 6-digit number from your authenticator app',
  'settings.security.totp.verifyFailed': 'Failed to verify the code',
  'settings.security.totp.bindMethodAria': 'Binding method',
  'settings.security.totp.scanBind': 'Scan QR code',
  'settings.security.totp.manualEntry': 'Manual entry',
  'settings.security.totp.manualHint':
    'Choose manual add in your phone authenticator app to enter the secret.',
  'settings.security.totp.scanHint':
    'Open your phone authenticator app, choose to add an account, then scan the QR code generated below.',
  'settings.security.totp.regenerateWarn':
    'The old secret becomes invalid immediately after generating.',
  'settings.security.totp.rebindConfirm':
    'If already bound, please confirm that you want to re-bind.',
  'settings.security.totp.generating': 'Generating…',
  'settings.security.totp.generateManual': 'Generate manual entry secret',
  'settings.security.totp.generateQr': 'Generate binding QR code',
  'settings.security.totp.manualSetupHint':
    'In your authenticator app, choose manual add, select "Time-based", and enter the secret below.',
  'settings.security.totp.secretLabel': 'Secret (Base32, can be entered manually)',
  'settings.security.totp.uriLabel': 'otpauth URI (importable into authenticator apps)',
  'settings.security.totp.qrTitle': 'TOTP binding QR code',
  'settings.security.totp.qrHint':
    'Open an authenticator app such as LazyCoffee, choose to add an account and scan the QR code.',
  'settings.security.totp.secretWarn':
    'Both the QR code and the secret can generate one-time codes; do not share or screenshot them. Switching methods does not change the secret.',
  'settings.security.totp.codePlaceholder': 'Enter the 6-digit code from your authenticator app',
  'settings.security.totp.verifying': 'Verifying…',
  'settings.security.totp.confirmBind': 'Confirm binding',
  'settings.security.totp.closeSetup': 'Close binding information',
  'settings.security.totp.regenerateConfirm':
    'Regenerating will immediately invalidate the current QR code and secret. Continue?',
  'settings.security.totp.regenerate': 'Regenerate',
  'settings.security.totp.success':
    '✅ TOTP bound successfully. Next time you sign in, you will need the 6-digit code from your authenticator app.',
  'settings.security.totp.rebind': 'Re-bind',

  // Settings: Security (change password)
  'settings.security.password.title': 'Change password',
  'settings.security.password.badge': 'Security',
  'settings.security.password.desc':
    'Only local accounts can change their password here. For enterprise directory (LDAP) accounts, change your password in the enterprise directory; if you forgot your password, contact your administrator to reset it. After a successful change, the current session and all signed-in sessions will be invalidated, and you must sign in again with the new password.',
  'settings.security.password.length': 'The new password must be 8–64 characters',
  'settings.security.password.mismatch': 'The two new passwords do not match',
  'settings.security.password.sameAsOld': 'The new password cannot be the same as the old password',
  'settings.security.password.changedNotice':
    'Password changed. Please sign in again with your new password.',
  'settings.security.password.changeFailed': 'Failed to change password',
  'settings.security.password.oldPlaceholder': 'Current password',
  'settings.security.password.newPlaceholder': 'New password (8–64 characters)',
  'settings.security.password.confirmPlaceholder': 'Confirm new password',
  'settings.security.password.submitting': 'Submitting…',
};
