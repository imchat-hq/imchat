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

## 第二轮复扫

本轮检查基础提交 `17d1197` 上的当前工作树，包含未提交的安卓与扫码登录实现。上文为初扫快照。

### 初扫问题逐项复核

| 编号 | 本轮状态 | 当前证据 |
| --- | --- | --- |
| A01 | 已修复 | 工作台在 App 内取票并下载，限制网关地址与文件路径。外部打开使用单文件 `content://` URI。 |
| A02 | 已修复 | Release APK 的网络配置只包含禁止明文的 base-config。模拟器和本机 HTTP 例外放在 debug 资源。 |
| A03 | 部分修复 | 退出与过期会撤销提醒并清理快照，锁屏隐私版本不含标题。旧任务请求仍可能在清理后提交给调度器，见 B03。 |
| A04 | 已修复 | 地图页新增导航阻断、资源域限制和禁止框架的 CSP。发送位置增加原生确认。尚未做真机 WebView 验收。 |
| A05 | 部分修复 | FileProvider 缩到专用目录，下载使用唯一文件名和有上限的流式写入。退出期间的下载完成处理仍待收口，见 B03。 |
| A06 | 部分修复 | 已合并同代并发刷新、清理切换服务器前的会话，并按代际校验 access token。Cookie 写入仍有独立并发路径，见 B02。 |
| A07 | 已修复 | 种子页面启用 `FLAG_SECURE`，复制标记为敏感，退出流程清理种子和临时密码。 |

### 本轮发现

| 编号 | 优先级 | 发现与影响 | 修复建议 |
| --- | --- | --- | --- |
| B01 | 高，扫码登录发布前 | 扫码及确认接口接受通用 access token，只校验用户 ID，未限定受信任的移动端会话或近期认证。现有集成测试通过默认登录类别的会话完成扫码确认。浏览器领票时会签发一套新 PC access/refresh，且没有重新核验 MFA 强度。已经取得普通会话的主体可以延长对该账号会话的控制。当前实现仍要求同一用户确认并限制轮询票据一次性使用。 | 给扫码授权设置独立的会话与认证强度要求，必要时二次确认。将扫码与确认绑定当前授权会话，在签发时重查账号和原会话状态。补充拒绝普通 PC 会话、已撤销会话和未满足 MFA 策略的回归。 |
| B02 | 中，试点前 | OkHttp 的 CookieJar 按域名、路径等属性保存响应 Cookie，没有会话代际判断。刷新响应迟到时，CookieJar 可以在业务层拒绝旧 access token 前写入新 refresh Cookie，且保存和清除操作未统一同步。旧凭据可能在退出或切换后残留。 | 在同一会话边界内处理请求、Cookie 提交、access 更新与清除。将刷新 Cookie 与服务器 origin 和会话代际绑定，拒绝迟到写入。 |
| B03 | 中，试点前 | 待办同步在异步请求结束后读取当前账号归属，未在调度前再次检查请求归属。下载在开始写缓存时和完成后的回调也缺少完整退出校验。退出或换号与这些回调重叠时，旧任务或文件仍有机会在清理后重新出现。 | 用会话作用域取消旧任务，在写入、调度和分享之前再次检查归属，跨会话结果直接丢弃并清理临时文件。 |
| B04 | 中，发布前 | 扫码开始及轮询是公开接口，现有通用网关限流之外，未见扫码专用配额或服务端最小轮询间隔。状态保存在单进程内存，达到上限后会淘汰旧请求，多副本模型也需要单独验收。 | 首版加路由级创建及轮询限额、全局容量保护和监控。认证信息响应加 `Cache-Control: no-store`。多副本前落实共享状态和原子消费。 |
| B05 | 低，发布加固 | 公告相关链接可把明文 HTTP 地址交给外部浏览器。App 的 Release 明文限制不约束外部应用。该路径需用户点击。 | 外部公告链接统一解析并只允许 HTTPS，打开前清楚显示目标域名。 |

B01 依据 [扫码及确认接口](../../crates/auth-service/src/routes.rs#L599)、[通用 access 鉴权](../../crates/auth-service/src/routes.rs#L754)、[PC 会话签发](../../crates/auth-service/src/auth/service.rs#L669) 和 [现有合法流程测试](../../crates/auth-service/tests/api.rs#L315)。扫码授权防误用可参考 [RFC 8628 的远程钓鱼防护](https://www.rfc-editor.org/rfc/rfc8628.html#section-5.4)。

B02 依据 [Cookie 持久化与清理](../../clients/android/app/src/main/java/com/imchat/android/data/ApiClient.kt#L160) 和 [刷新代际检查](../../clients/android/app/src/main/java/com/imchat/android/data/ApiClient.kt#L350)。B03 依据 [待办同步](../../clients/android/app/src/main/java/com/imchat/android/data/AppController.kt#L1698) 和 [下载完成回调](../../clients/android/app/src/main/java/com/imchat/android/data/AppController.kt#L1485)。B04 依据 [扫码状态容量限制](../../crates/auth-service/src/qr_login.rs#L124) 与 [轮询接口](../../crates/auth-service/src/routes.rs#L544)。B05 依据 [公告打开链接](../../clients/android/app/src/main/java/com/imchat/android/ui/screens/AnnouncementScreens.kt#L226)。

### 本轮验证结果

- Gradle Release 构建与 Lint 成功。4 项安卓单元测试通过，Lint 0 错误、16 警告、20 信息。
- 认证服务已有 5 项扫码登录测试通过，覆盖过期、一次性领票、不同账号确认、取消及正常流程。跨会话和 MFA 收口仍需增加覆盖。
- 重新解析并扫描 130 个 Release Maven 运行时坐标，OSV 无命中。未签名 APK SHA-256 为 `f35c331696d775d4259e78f60b1cce974b1be0ec71b3087b0bbfd97b6a9fa3d4`。
- 本轮未在已连接的手机上安装、清理数据或登录，未对线上服务发起安全测试。建议在关闭扫码登录或修复 B01 后安排试点，并优先验证 B02、B03 的真机并发场景。

### ADB 真机补充验证

- 在已连接的华为 TAS-AN00（API 31）核对了 `com.imchat.android` 0.1.0 Debug 包。已安装 APK 和本地 Debug APK 的 SHA-256 一致，ADB 启动检查通过。
- 从当前安卓源码构建并以独立包名侧载临时签名的 Release 样本。样本无 `DEBUGGABLE` 标记，冷启动进入登录页。以 USB 回环的本地测试服务验证，输入本地 HTTP 地址时收到的是 TLS ClientHello，无明文 HTTP 请求。连接未完成 TLS 握手时，客户端显示失败。
- 同一 Release 样本通过内置的服务器连接测试功能连接现有测试网关，HTTPS 探活成功。验证后卸载临时包，原包哈希一致，未清除原有应用数据。
- 此轮未使用账号登录。扫码授权、退出/换号时的迟到回调以及附件归属需要在整改实现完成后用专用测试账号验收。
