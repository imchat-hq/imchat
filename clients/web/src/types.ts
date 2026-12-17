/** 与后端 protocol crate 对齐的类型定义 */

export interface UserSummary {
  id: string;
  username: string;
  display_name: string;
  department: string;
  /** 头像："" = 默认字母头像；/avatars/xx.png 或 data:image/... */
  avatar: string;
  /** 头像底色（#rrggbb；"" = 按用户名哈希取色） */
  avatar_color: string;
  /** 职务/职位（通讯录展示；"" = 未设置） */
  title: string;
  /** 主部门 id（部门树归属；可选，向后兼容） */
  department_id?: string;
  /** 主部门完整路径，以 / 分隔（可选，向后兼容） */
  department_path?: string;
}

/** 完整个人资料（含隐私字段；仅本人与 admin 可读） */
export interface ProfileView extends UserSummary {
  /** ""（未设置）| male | female */
  gender: string;
  /** YYYY-MM-DD；"" = 未设置 */
  birthday: string;
  phone: string;
  /** 座机号；"" = 未设置 */
  landline: string;
  email: string;
  /** 个性签名 */
  bio: string;
}

/** 个人资料更新补丁：字段缺省 = 不修改；空串 = 清空 */
export interface ProfilePatch {
  display_name?: string;
  gender?: string;
  birthday?: string;
  phone?: string;
  landline?: string;
  email?: string;
  title?: string;
  bio?: string;
  avatar?: string;
  avatar_color?: string;
  /** 部门：用户可自行维护（登录同步不覆盖） */
  department?: string;
}

export interface MeInfo {
  user_id: string;
  username: string;
  department: string;
  roles: string[];
  expires_at: number;
}

/** 登录页公开配置（未登录可读，由服务端安全策略下发） */
export interface AuthPublicConfig {
  /** 是否开放自助注册；关闭后登录页隐藏注册入口且后端拒绝注册 */
  registration_enabled: boolean;
  /** 尚未存在启用中的管理员：登录页展示首启管理员初始化入口 */
  needs_admin?: boolean;
}

export interface LoginResponse {
  token: string;
  expires_at: number;
  /** 刷新令牌（access 过期后自动轮换；一次性） */
  refresh_token?: string;
  refresh_expires_at?: number;
  user: UserSummary & { roles?: string[] };
  /** 管理员已要求动码令但尚未绑定：登录放行，客户端提示绑定 */
  mfa_bind_required?: boolean;
  /** 剩余绑定提醒次数（0 = 下次登录将被强制要求绑定） */
  mfa_bind_prompts_remaining?: number;
}

export interface TotpSetupResponse {
  secret: string;
  otpauth_uri: string;
  issuer: string;
}

/** 当前登录用户的动码令状态（会话恢复时用于提示绑定） */
export interface TotpStatus {
  required: boolean;
  bound: boolean;
  prompts_remaining: number;
}

/** 自助注册请求（本地账号；LDAP 目录账号无需注册） */
export interface RegisterRequest {
  username: string;
  password: string;
  display_name?: string;
  department?: string;
}

/** 自助注册响应（当前固定 pending：需管理员审核） */
export interface RegisterResponse {
  status: string;
  message: string;
}

/** 首启管理员初始化请求（仅在尚无启用中管理员时允许） */
export interface BootstrapAdminRequest {
  username: string;
  password: string;
  display_name?: string;
}

/** 模块注册表项（服务端下发：导航与功能开关，见 auth-service modules.rs） */
export interface ModuleInfo {
  id: string;
  label: string;
  icon: string;
  route: string;
  enabled: boolean;
  /** 前端是否已实现（false = 占位页） */
  ready: boolean;
  description: string;
}

export interface Conversation {
  id: string;
  kind: string;
  title: string | null;
  members: string[];
  created_at: number;
  /** 会话最新序号（服务端下发，用于缺口检测） */
  last_seq?: number;
  /** 最后一条消息时间（服务端下发，用于会话排序） */
  last_msg_ts?: number;
  /** 当前用户未读数（服务端下发，仅会话列表接口） */
  unread?: number;
  /** 群主 user_id（仅 group 会话有值；dm 为 null） */
  owner?: string | null;
  /** 群公告（仅 group 会话） */
  announcement?: string | null;
  /** 管理员 user_id 列表（仅 group 会话；不含群主） */
  admins?: string[];
}

/** 会议邀请卡片（IM 消息 payload） */
export interface MeetingInvitePayload {
  meeting_id: string;
  title: string;
  start_at: number;
  end_at: number;
  organizer_name: string;
  location_type: 'online' | 'offline';
  location: string;
}

/** 引用（回复）某条消息的快照 */
export interface QuoteRef {
  msg_id: string;
  /** 被引用消息发送者显示名 */
  name: string;
  /** 被引用内容摘要（≤120 字） */
  text: string;
}

/** 转发元信息：标明消息来源 */
export interface ForwardRef {
  /** 原消息发送者显示名 */
  name: string;
  /** 原消息时间 */
  ts: number;
}

export interface MsgPayload {
  text?: string;
  /** 文件消息附件（file-service 上传产物） */
  file?: FileRef;
  /** 会议邀请卡片 */
  meeting_invite?: MeetingInvitePayload;
  /** 引用（回复）快照 */
  quote?: QuoteRef;
  /** 转发来源标记 */
  forward?: ForwardRef;
  /** 撤回标记：撤回目标消息与操作者（本条消息仅作为提示展示） */
  recall?: { msg_id: string; sender_id: string };
  [key: string]: unknown;
}

/** 文件消息引用的已上传文件 */
export interface FileRef {
  file_id: string;
  name: string;
  size: number;
  mime: string;
}

export interface ChatMessage {
  msg_id: string;
  conv_id: string;
  seq: number;
  sender_id: string;
  client_msg_id?: string;
  payload: MsgPayload;
  ts: number;
  /** 本地乐观消息标记（尚未收到服务端回显） */
  pending?: boolean;
  failed?: boolean;
}

export interface WsFrame {
  /** snake_case：chat / ack / read_receipt / presence / ping / pong / error / system_notice */
  msg_type: string;
  msg_id?: string;
  conv_id?: string;
  conv_seq?: number;
  client_msg_id?: string;
  /** 发送者用户 id（服务端盖章；群聊多发送者渲染依据） */
  sender_id?: string;
  payload: Record<string, unknown>;
  ts: number;
}

/** 后端错误码（protocol::error::ErrorCode） */
export const ErrCode = {
  InvalidCredentials: 1001,
  MfaRequired: 1003,
  InvalidMfaCode: 1004,
  Forbidden: 1007,
  Unauthorized: 1006,
  TokenExpired: 1002,
  AccountDisabled: 1010,
  AccountPending: 1011,
  UsernameTaken: 1012,
  Conflict: 5002,
} as const;

// ==================== AI 助手（RAG） ====================

/** 知识库文档可见范围 */
export type KbVisibility =
  | { mode: 'all' }
  | { mode: 'depts'; dept_ids: string[] };

/** 知识库文档元数据 */
export interface KbDoc {
  doc_id: string;
  name: string;
  uploader: string;
  created_at: number;
  size: number;
  chunk_count: number;
  visibility: KbVisibility;
}

/** 回答引用条目 */
export interface AiCitation {
  n: number;
  doc_id: string;
  doc_name: string;
  chunk_idx: number;
  snippet: string;
  score: number;
  source: 'vector' | 'bm25' | 'hybrid';
}

/** 一轮问答结果 */
export interface AiAnswer {
  text: string;
  /** llm=生成式 / extractive=摘录式 / no_basis=未找到依据 */
  mode: 'llm' | 'extractive' | 'no_basis';
  citations: AiCitation[];
  confidence: number;
}