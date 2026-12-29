# IM-Chat Android 安全扫描报告

扫描对象为 `clients/android` 当前工作树和本地构建的 `com.imchat.android` Release APK，应用版本 `0.1.0`，基础提交 `6f2231d`。源码扫描覆盖会话、网络、WebView、邮件附件、文件共享、通知、权限、签名和运行时依赖。未使用真实账号或安装到已连接的手机，以下判断来自源码、构建和 APK 检查。

**结论。** 建议解决下表前四项后再发企业试点。当前证据显示存在附件凭据跨应用传递、退出后数据残留和发布传输策略风险。WebView 的影响依赖其加载内容的信任边界。未进行真机交互或服务端动态授权验收。

| 编号 | 优先级 | 发现与影响 | 修复与验收 |
| --- | --- | --- | --- |
| A01 | 高 | 工作台下载把带短期票据的 URL 通过 `ACTION_VIEW` 交给外部应用。接收应用、浏览器历史或其日志可能保留 URL。当前默认票据有效期为 300 秒，可配置。 | 在 App 内验证 HTTPS、网关 origin 及文件路径后下载。票据留在 App 内。需要使用其他应用打开时，只分享下载后的单文件 `content://` URI。验证外部 Intent 无票据。 |
| A02 | 中，试点前 | Release APK 的默认服务器为模拟器 HTTP 地址，二进制内网络配置仍放行三个本地 HTTP 地址。从这些地址登录时会使用明文传输。常规远程地址仍由配置限制。 | 将本地 HTTP 例外和默认地址移到 debug 变体。Release 只接收解析后的 HTTPS 地址，WebSocket 使用 WSS。检查最终 APK 及重定向策略。 |
| A03 | 中，试点前 | 待办标题和时间保存在按安装共享的偏好文件。退出和会话过期清空界面状态，却不撤销历史闹钟和通知。旧提醒可在退出后触发，重启还会按本地记录重排。通知正文含待办标题。 | 按账号与服务器隔离提醒。在退出、过期、切换服务器时取消闹钟和已发通知，并清理快照。锁屏默认展示通用提醒。用两个隔离测试账号验证退出、重启和切换。 |
| A04 | 中，试点前 | 地图页注册 `addJavascriptInterface`，其中 `onSend` 会进入位置消息发送流程。HTML 脚本随包提供，地图瓦片通过 HTTPS 获取。现有 `WebViewClient` 没有导航和 frame 来源的显式限制，未来导航或嵌入内容变化会扩大桥可达范围。 | 将最终发送确认放到原生层。限定本地可信页面和地图资源域，阻止意外导航和子帧，校验坐标有限且在有效范围内。用隔离测试页面检查桥的来源限制。 |
| A05 | 中 | 邮件附件以服务器文件名写到共享缓存根目录，同名附件可覆盖同路径。FileProvider 声明整个缓存目录为可授权范围，退出时未清理该目录内的附件。FileProvider 本身未导出，其他应用需要临时授权才能读取。 | 使用账号隔离、随机子目录和唯一文件名，FileProvider 仅开放专用分享目录。将下载改为有大小上限的流式写入，按用途设置保留时间。验证同名附件 URI 不互相覆盖。 |
| A06 | 中 | `401` 自动刷新缺少请求合并与会话代际校验。多个请求可能同时消费一次性刷新凭据，失败路径可能触发会话清除。保存新服务器代码也未主动清旧会话，服务器配置目前从登录页进入。 | 合并并发刷新，区分 401 与临时网络故障。会话切换或显式退出后丢弃旧响应，绑定凭据到规范化 origin。验证并发过期请求、退出期间刷新和服务切换。 |
| A07 | 中 | TOTP 注册页显示并可复制种子，未见该页面的防截图或剪贴板敏感标记。登录 MFA 暂存的密码目前仅在成功路径显式置空。 | 在种子页面启用屏幕捕获保护，按设备版本标记敏感剪贴板内容。退出 MFA 流程及会话结束时清空临时密码和种子。 |

## 证据入口

- A01 [外部下载 Intent](../../clients/android/app/src/main/java/com/imchat/android/ui/screens/WorkbenchScreens.kt#L1119) · [下载 URL 构造](../../clients/android/app/src/main/java/com/imchat/android/data/AppController.kt#L1315) · [票据存储](../../crates/file-service/src/ticket.rs#L18)
- A02 [默认服务及地址规整](../../clients/android/app/src/main/java/com/imchat/android/data/ApiClient.kt#L464) · [明文网络例外](../../clients/android/app/src/main/res/xml/network_security_config.xml#L3) · [Android 网络安全配置](https://developer.android.com/privacy-and-security/security-config)
- A03 [退出清理](../../clients/android/app/src/main/java/com/imchat/android/data/AppController.kt#L331) · [快照、通知及重启处理](../../clients/android/app/src/main/java/com/imchat/android/data/TaskReminder.kt#L43)
- A04 [地图 WebView 与发送桥](../../clients/android/app/src/main/java/com/imchat/android/ui/screens/ChatScreens.kt#L2616) · [Android 原生桥安全指南](https://developer.android.com/privacy-and-security/risks/insecure-webview-native-bridges)
- A05 [附件缓存与授权](../../clients/android/app/src/main/java/com/imchat/android/ui/screens/WorkbenchScreens.kt#L1439) · [FileProvider 路径](../../clients/android/app/src/main/res/xml/file_paths.xml#L3)
- A06 [刷新和重试](../../clients/android/app/src/main/java/com/imchat/android/data/ApiClient.kt#L255) · [切换服务器](../../clients/android/app/src/main/java/com/imchat/android/data/ApiClient.kt#L219)
- A07 [种子复制](../../clients/android/app/src/main/java/com/imchat/android/ui/screens/AuthScreens.kt#L1138) · [MFA 密码暂存](../../clients/android/app/src/main/java/com/imchat/android/data/AppController.kt#L252)

## 验证记录

- Gradle `:app:lintRelease :app:testDebugUnitTest :app:assembleRelease` 成功。4 项单元测试通过，Lint 报告 0 错误、10 警告、20 信息。Lint 提示复核 WebView JavaScript 和 Android 12+ 数据提取规则。APK 已设置 `allowBackup=false`，可补充显式迁移排除规则并验证目标机型。
- 解析 Release 运行时依赖，向 OSV Maven 数据库核查 130 个唯一坐标，无命中。覆盖范围为该依赖树与 OSV 已收录的公告。构建工具链、底层设备组件和未单独识别的原生库不在本次依赖结论内。 [OSV API](https://google.github.io/osv.dev/api/)
- APK 包含主启动 Activity、仅处理系统启动动作的待办接收器，以及受 `android.permission.DUMP` 保护的 ProfileInstaller 接收器。附件 FileProvider 和待办触发接收器未导出。访问令牌及刷新 Cookie 使用应用内 Android Keystore 保护的密钥加密存储。
- Release APK 未签名，文件 SHA-256 为 `9327810c2faab8996a3d2f231a1ef2d8c4a17965d1e5e9d74d541cf1a36efb05`。正式发布签名和真机验收仍需执行。
