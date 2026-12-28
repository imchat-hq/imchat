// 管理后台 API 客户端：独立 token 存储（与员工端隔离），统一错误处理。
import { msg } from './i18n/core';

/**
 * 审计 S5：管理端登录态由服务端 HttpOnly + SameSite=Strict Cookie 承载，
 * 令牌不再进入 localStorage / JS 可读存储；此处仅清理旧版本遗留键。
 */
const LEGACY_TOKEN_KEY = 'eim_admin_token';

export function clearToken(): void {
  localStorage.removeItem(LEGACY_TOKEN_KEY);
}

export interface MeInfo {
  user_id: string;
  username: string;
  department: string;
  roles: string[];
  expires_at: number;
}

export interface ModuleView {
  id: string;
  label: string;
  icon: string;
  route: string;
  enabled: boolean;
  ready: boolean;
  description: string;
  roles: string[];
}

// ==================== 角色库（RBAC） ====================

export interface Role {
  id: string;
  name: string;
  description: string;
  /** 内置角色：不可删除 */
  builtin: boolean;
  /** true = 可见所有启用菜单（内置 admin 语义） */
  all_menus: boolean;
  /** 菜单权限：可见模块 id 列表 */
  menu_ids: string[];
  /** 操作权限（预留：user.manage 等） */
  permissions: string[];
}

export interface RolesResponse {
  roles: Role[];
}

export function listRoles(): Promise<RolesResponse> {
  return api<RolesResponse>('/api/v1/admin/roles');
}

/** 创建角色（id 由调用方指定） */
export function createRole(role: {
  id: string;
  name: string;
  description?: string;
  all_menus?: boolean;
  menu_ids?: string[];
  permissions?: string[];
}): Promise<RolesResponse> {
  return api<RolesResponse>('/api/v1/admin/roles', {
    method: 'POST',
    body: JSON.stringify(role),
  });
}

/** 更新角色（id 不可改；内置角色保护字段由服务端强制） */
export function updateRole(
  id: string,
  patch: {
    name: string;
    description?: string;
    all_menus?: boolean;
    menu_ids?: string[];
    permissions?: string[];
  },
): Promise<RolesResponse> {
  return api<RolesResponse>(`/api/v1/admin/roles/${encodeURIComponent(id)}`, {
    method: 'PUT',
    body: JSON.stringify(patch),
  });
}

/** 删除角色（内置角色受保护，服务端拒绝） */
export function deleteRole(id: string): Promise<RolesResponse> {
  return api<RolesResponse>(`/api/v1/admin/roles/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

// ==================== 系统公告（8.3 / 17.7） ====================

export type AnnouncementStatus =
  | 'draft'
  | 'scheduled'
  | 'publishing'
  | 'published'
  | 'withdrawn';

export interface AnnouncementAudience {
  all?: boolean;
  user_ids?: string[];
  org_ids?: string[];
  role_ids?: string[];
  /** 兼容字段：与 role_ids 合并 */
  roles?: string[];
}

export interface Announcement {
  id: string;
  title: string;
  body: string;
  payload: Record<string, unknown>;
  priority: number;
  audience: AnnouncementAudience;
  status: AnnouncementStatus;
  publish_at?: number | null;
  expire_at?: number | null;
  created_by: string;
  created_at: number;
  updated_at: number;
  snapshot_version?: number | null;
  total_targets: number;
  dispatched_at?: number | null;
  withdrawn_at?: number | null;
  dispatch_id?: string | null;
}

export interface AnnouncementListResponse {
  announcements: Announcement[];
}

export interface AnnouncementStats {
  announcement_id: string;
  status: AnnouncementStatus;
  snapshot_version?: number | null;
  total_targets: number;
  total: number;
  read: number;
  unread: number;
  deleted: number;
  dispatch?: {
    dispatch_id?: string;
    status?: string;
    processed_count?: number;
    total_targets?: number;
    last_error?: string | null;
  } | null;
}

export interface AnnouncementInput {
  title: string;
  body: string;
  payload?: Record<string, unknown>;
  priority: number;
  audience: AnnouncementAudience;
  publish_at?: number;
  expire_at?: number;
}

export function listAnnouncements(params?: {
  status?: string;
  limit?: number;
  before?: number;
}): Promise<AnnouncementListResponse> {
  const q = new URLSearchParams();
  if (params?.status) q.set('status', params.status);
  if (params?.limit) q.set('limit', String(params.limit));
  if (params?.before) q.set('before', String(params.before));
  const suffix = q.toString() ? `?${q.toString()}` : '';
  return api<AnnouncementListResponse>(`/api/v1/admin/announcements${suffix}`);
}

export function getAnnouncement(id: string): Promise<Announcement> {
  return api<Announcement>(`/api/v1/admin/announcements/${encodeURIComponent(id)}`);
}

export function createAnnouncement(input: AnnouncementInput): Promise<Announcement> {
  return api<Announcement>('/api/v1/admin/announcements', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export function updateAnnouncement(
  id: string,
  patch: Partial<AnnouncementInput>,
): Promise<Announcement> {
  return api<Announcement>(`/api/v1/admin/announcements/${encodeURIComponent(id)}`, {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

export function previewAnnouncementAudience(
  audience: AnnouncementAudience,
): Promise<{ total: number }> {
  return api<{ total: number }>('/api/v1/admin/announcements/preview-audience', {
    method: 'POST',
    body: JSON.stringify({ audience }),
  });
}

export function publishAnnouncement(
  id: string,
  opts: { confirm: boolean; publish_at?: number },
): Promise<Announcement> {
  return api<Announcement>(`/api/v1/admin/announcements/${encodeURIComponent(id)}/publish`, {
    method: 'POST',
    body: JSON.stringify(opts),
  });
}

export function withdrawAnnouncement(id: string): Promise<Announcement> {
  return api<Announcement>(`/api/v1/admin/announcements/${encodeURIComponent(id)}/withdraw`, {
    method: 'POST',
  });
}

export function getAnnouncementStats(id: string): Promise<AnnouncementStats> {
  return api<AnnouncementStats>(
    `/api/v1/admin/announcements/${encodeURIComponent(id)}/stats`,
  );
}

export interface TotpPolicy {
  /** 发行方：动码令 App 绑定展示的应用名 */
  issuer: string;
  /** 时间步长（秒） */
  step: number;
  /** 验证码位数 */
  digits: number;
  /** 时间窗容差（±N 步） */
  window: number;
  /** 绑定提醒次数上限（用尽后强制绑定；0 = 不提醒） */
  bind_prompt_limit: number;
}

export interface SecurityPolicy {
  /** 开放自助注册：关闭后登录页隐藏注册入口，且服务端拒绝注册请求 */
  registration_enabled: boolean;
  mfa_force: boolean;
  radius_enabled: boolean;
  session_ttl_hours: number;
  totp: TotpPolicy;
}

// ==================== 邮件账号（用户级数据，代理 mail-service） ====================

/** 参与映射的四个角色（收件箱固定 INBOX，不需要映射） */
export type MailRole = 'sent' | 'drafts' | 'trash' | 'archive';

export interface FolderRoleView {
  role: MailRole | string;
  /** null = 服务器上没有对应文件夹（归档会降级到数据库） */
  mailbox: string | null;
  /** manual = 管理端指定；auto = 自动探测；none = 无 */
  source: string;
  /** 手动指定的文件夹已 SELECT 失败，等待重新探测 */
  stale: boolean;
}

export interface AdminMailAccount {
  user_id: string;
  email: string;
  /** 绑定时间（unix 毫秒） */
  bound_at: number;
  updated_at: number;
  roles: FolderRoleView[];
  probed_at: number | null;
}

export interface FolderConfigView {
  user_id: string;
  roles: FolderRoleView[];
  /** 上次探测 LIST 到的文件夹（下拉候选） */
  listed: string[];
  can_move: boolean;
  can_uidplus: boolean;
  probed_at: number | null;
}

export interface MailAuditEntry {
  role: string;
  old_value: string | null;
  new_value: string | null;
  actor: string | null;
  at: number;
}

/** 已绑定邮箱的用户（含四个角色当前归属） */
export async function listMailAccounts(): Promise<AdminMailAccount[]> {
  const resp = await api<{ accounts: AdminMailAccount[] }>('/api/v1/admin/mail/accounts');
  return resp.accounts;
}

/** 某个用户的文件夹映射详情（含可选项） */
export function getMailFolders(userId: string): Promise<FolderConfigView> {
  return api<FolderConfigView>(`/api/v1/admin/mail/accounts/${userId}/folders`);
}

/** 手动指定角色文件夹（只提交要改的角色） */
export function putMailFolders(
  userId: string,
  body: Partial<Record<MailRole, string>>,
): Promise<FolderConfigView> {
  return api<FolderConfigView>(`/api/v1/admin/mail/accounts/${userId}/folders`, {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

/** 恢复自动：删掉手动映射并立即重新探测 */
export function clearMailFolder(userId: string, role: string): Promise<FolderConfigView> {
  return api<FolderConfigView>(`/api/v1/admin/mail/accounts/${userId}/folders/${role}`, {
    method: 'DELETE',
  });
}

/** 重新探测（员工端会看到新的文件夹归属） */
export function probeMailFolders(userId: string): Promise<FolderConfigView> {
  return api<FolderConfigView>(`/api/v1/admin/mail/accounts/${userId}/folders/probe`, {
    method: 'POST',
  });
}

/** 最近几条映射变更 */
export async function listMailAudit(userId: string, limit = 5): Promise<MailAuditEntry[]> {
  const resp = await api<{ entries: MailAuditEntry[] }>(
    `/api/v1/admin/mail/accounts/${userId}/audit?limit=${limit}`,
  );
  return resp.entries;
}

// ==================== 监控（admin-service 聚合） ====================

export interface DiskInfo {
  mount: string;
  fs: string;
  total_bytes: number;
  free_bytes: number;
  used_percent: number;
}

export interface HostStats {
  hostname: string;
  kernel_version: string;
  host_uptime_secs: number;
  cpu_count: number;
  cpu_percent: number;
  load_1: number;
  load_5: number;
  load_15: number;
  mem_total_bytes: number;
  mem_used_bytes: number;
  mem_available_bytes: number;
  mem_percent: number;
  swap_total_bytes: number;
  swap_used_bytes: number;
  disks: DiskInfo[];
}

export interface ServiceStatusView {
  name: string;
  up: boolean;
  error?: string | null;
  version?: string | null;
  node?: string | null;
  listen?: string | null;
  uptime_secs?: number | null;
  rss_bytes?: number | null;
  cpu_percent?: number | null;
  details?: Record<string, string> | null;
  /** 实例地址（注册表条目；多实例时区分节点） */
  url?: string | null;
  /** 实例备注（机房/位置等） */
  label?: string | null;
  /** 实例类型（注册表条目：http / redis / rtmp / sfu / asr-worker） */
  kind?: ServiceKind;
  /** 注册表启用状态（停用实例也出现在监控列表，标记为已停用） */
  enabled?: boolean;
  /** 该实例所在节点的宿主指标（采集成功时携带） */
  host?: HostStats | null;
}

export interface SystemOverview {
  /** 采集时刻（unix 毫秒） */
  collected_at: number;
  host: HostStats;
  services: ServiceStatusView[];
}

// ==================== 服务实例注册表（扩容节点管理） ====================

export type ServiceKind = 'http' | 'redis' | 'rtmp' | 'sfu' | 'asr-worker';

export interface ServiceInstance {
  /** 服务名（gateway / auth-service / im-service / file-service / ai-service / admin-service） */
  service: string;
  /** 访问地址（http://host:port；Redis 为 redis://host:port/db） */
  url: string;
  enabled: boolean;
  label?: string | null;
  /** 服务类型；缺省 http（网关只对 http 类型做轮询路由） */
  kind?: ServiceKind;
  /** 区域/机房（预留） */
  region?: string | null;
  /** 可用区（预留） */
  zone?: string | null;
  /** 路由权重（预留） */
  weight?: number | null;
}

export interface ServicesResponse {
  instances: ServiceInstance[];
}

/** 服务实例列表 */
export function listServices(): Promise<ServicesResponse> {
  return api<ServicesResponse>('/api/v1/admin/services');
}

/** 新增/更新服务实例（同 service+url 覆盖；扩容节点登记） */
export function upsertService(inst: {
  service: string;
  url: string;
  enabled?: boolean;
  label?: string | null;
  kind?: ServiceKind;
  region?: string | null;
  zone?: string | null;
  weight?: number | null;
}): Promise<ServicesResponse> {
  return api<ServicesResponse>('/api/v1/admin/services', {
    method: 'POST',
    body: JSON.stringify(inst),
  });
}

/** 删除服务实例（缩容下线） */
export function removeService(service: string, url: string): Promise<ServicesResponse> {
  return api<ServicesResponse>('/api/v1/admin/services', {
    method: 'DELETE',
    body: JSON.stringify({ service, url }),
  });
}

/** 管理员为用户下发动码令绑定信息（手机扫码/录入） */
export function adminTotpBind(id: string): Promise<TotpSetupResult> {
  return api<TotpSetupResult>(`/api/v1/admin/users/${id}/totp/bind`, { method: 'POST' });
}

/** 管理员重置用户动码令（清除种子与提醒计数） */
export function adminTotpReset(id: string): Promise<void> {
  return api<void>(`/api/v1/admin/users/${id}/totp/reset`, { method: 'POST' });
}

export interface TotpSetupResult {
  secret: string;
  otpauth_uri: string;
  issuer: string;
}

export interface ServiceTestResult {
  reachable: boolean;
  detail: string;
}

/** 新增实例前的连通性测试（TCP 可达性，3s 超时） */
export function testService(url: string): Promise<ServiceTestResult> {
  return api<ServiceTestResult>('/api/v1/admin/services/test', {
    method: 'POST',
    body: JSON.stringify({ url }),
  });
}

// ==================== 能力配置（部署模式 / 消息总线） ====================

export type DeploymentMode = 'standalone' | 'cluster' | 'ha-pair' | 'edge-core';

export interface DeploymentParams {
  mode: DeploymentMode;
  site_id?: string | null;
}

export type BusMode = 'memory' | 'pubsub' | 'stream';

export interface BusParams {
  mode: BusMode;
  channel: string;
  /** Redis 地址；管理端读取时为掩码形式（含 ***） */
  redis_url: string;
  allow_degraded: boolean;
}

export interface CapabilityConfig<T> {
  name: string;
  enabled: boolean;
  version: number;
  updated_at: number;
  updated_by: string;
  /** hot = 热更新；restart = 重启生效 */
  apply: 'hot' | 'restart';
  params: T;
}

export interface BusTestResult {
  reachable: boolean;
  detail: string;
}

/** 读取能力配置（密码字段已掩码） */
export function getCapability<T>(name: 'deployment' | 'bus'): Promise<CapabilityConfig<T>> {
  return api<CapabilityConfig<T>>(`/api/v1/admin/capabilities/${name}`);
}

/** 写入能力配置（params 省略 = 沿用当前值） */
export function putCapability<T>(
  name: 'deployment' | 'bus',
  body: { enabled?: boolean; params?: T },
): Promise<CapabilityConfig<T>> {
  return api<CapabilityConfig<T>>(`/api/v1/admin/capabilities/${name}`, {
    method: 'PUT',
    body: JSON.stringify(body),
  });
}

/** Redis 总线连通测试（TCP + PING） */
export function testBus(): Promise<BusTestResult> {
  return api<BusTestResult>('/api/v1/admin/capabilities/bus/test', { method: 'POST' });
}

// ==================== 用户管理（auth-service 经 admin-service 代理） ====================

export interface AdminUser {
  id: string;
  username: string;
  display_name: string;
  department: string;
  /** 主部门 id（P1 仅主部门） */
  department_id?: string;
  /** 主部门完整路径（如「技术部 / 后端组」） */
  department_path?: string;
  source: 'ldap' | 'local';
  status: 'active' | 'disabled' | 'pending';
  roles: string[];
  /** 动码令策略：null = 跟随全局策略；true = 强制接入；false = 豁免 */
  mfa_required: boolean | null;
  /** 创建时间（unix 毫秒） */
  created_at: number;
}

export interface AdminUserPatch {
  status?: 'active' | 'disabled' | 'pending';
  roles?: string[];
  display_name?: string;
  /** 按用户动码令策略（字段缺省 = 不修改）：follow = 跟随全局；required = 强制；exempt = 豁免 */
  mfa_required?: 'follow' | 'required' | 'exempt';
}

export interface ApiError extends Error {
  code: number;
  /** 服务端原始响应体（保留 conflicts 等结构化错误详情） */
  body?: unknown;
}

const LOGIN_PATH = '/api/v1/auth/login';

/** 登录失败保留认证错误码，只有已认证请求的 401 才提示会话失效。 */
export async function api<T>(path: string, init?: RequestInit): Promise<T> {
  const headers: Record<string, string> = { 'content-type': 'application/json' };
  const resp = await fetch(path, { ...init, headers, credentials: 'same-origin' });
  if (resp.status === 401 && path !== LOGIN_PATH) {
    clearToken();
    if (!location.pathname.endsWith('/login')) {
      location.replace(`${import.meta.env.BASE_URL}login`);
    }
    throw Object.assign(new Error(msg('api.sessionExpired')), { code: 1005 });
  }
  const text = await resp.text();
  let body: unknown = null;
  try {
    body = text ? JSON.parse(text) : null;
  } catch {
    body = null;
  }
  if (!resp.ok) {
    const message =
      (body as { message?: string } | null)?.message ??
      msg('api.requestFailed', { status: resp.status });
    const code = (body as { code?: number } | null)?.code ?? resp.status;
    throw Object.assign(new Error(message), { code, body });
  }
  return body as T;
}

/** 设备类别：管理后台单独一类（admin），与桌面客户端（pc）、手机端（mobile）互不顶号 */
function deviceClass(): 'admin' {
  return 'admin';
}

export async function login(username: string, password: string, totpCode?: string): Promise<MeInfo> {
  await api<{ user: { username: string } }>(LOGIN_PATH, {
    method: 'POST',
    body: JSON.stringify({
      username,
      password,
      device: deviceClass(),
      totp_code: totpCode || undefined,
    }),
  });
  // 登录态由 HttpOnly Cookie 维持，直接以 /api/v1/me 校验当前身份
  return me();
}

export function me(): Promise<MeInfo> {
  return api<MeInfo>('/api/v1/me');
}

/** 读取当前管理员个人偏好（服务端按账号存储） */
export async function getPreferences(keys: string[]): Promise<Record<string, unknown>> {
  const query = encodeURIComponent(keys.join(','));
  const res = await api<{ values?: Record<string, unknown> }>(
    `/api/v1/me/preferences?keys=${query}`,
  );
  return res?.values ?? {};
}

/** 写入当前管理员单条个人偏好；成功 204 */
export function savePreference(key: string, value: unknown): Promise<void> {
  return api<void>('/api/v1/me/preferences', {
    method: 'PUT',
    body: JSON.stringify({ key, value }),
  });
}

export function systemOverview(): Promise<SystemOverview> {
  return api<SystemOverview>('/api/v1/admin/system/overview');
}

/** 用户列表分页响应（服务端分页） */
export interface AdminUserPage {
  items: AdminUser[];
  total: number;
}

export interface AdminUsersQuery {
  limit?: number;
  offset?: number;
  /** 关键字：模糊匹配用户名/昵称 */
  q?: string;
}

/** 用户列表（服务端分页）：管理端用户管理页按页拉取 */
export function adminUsersPage(params: AdminUsersQuery = {}): Promise<AdminUserPage> {
  const qs = new URLSearchParams();
  if (params.limit != null) qs.set('limit', String(params.limit));
  if (params.offset != null) qs.set('offset', String(params.offset));
  if (params.q) qs.set('q', params.q);
  const suffix = qs.toString();
  return api<AdminUserPage>(`/api/v1/admin/users${suffix ? `?${suffix}` : ''}`);
}

/** 全量用户（组织架构/邮箱映射等需要完整候选集的页面；内部按页拉全） */
export async function adminUsers(): Promise<AdminUser[]> {
  const pageSize = 500;
  const first = await adminUsersPage({ limit: pageSize, offset: 0 });
  const all = [...first.items];
  while (all.length < first.total) {
    const next = await adminUsersPage({ limit: pageSize, offset: all.length });
    if (next.items.length === 0) break;
    all.push(...next.items);
  }
  return all;
}

export function patchAdminUser(id: string, patch: AdminUserPatch): Promise<AdminUser> {
  return api<AdminUser>(`/api/v1/admin/users/${id}`, {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

export function resetAdminUserPassword(id: string, password: string): Promise<{ status: string }> {
  return api<{ status: string }>(`/api/v1/admin/users/${id}/reset-password`, {
    method: 'POST',
    body: JSON.stringify({ password }),
  });
}

/** 管理端新增本地账号（直接启用；返回 201 + 用户视图） */
export interface CreateAdminUserReq {
  username: string;
  display_name?: string;
  department?: string;
  /** 主部门 id（推荐；与 department 文本二选一） */
  department_id?: string;
  password: string;
  roles?: string[];
}

export function createAdminUser(req: CreateAdminUserReq): Promise<AdminUser> {
  return api<AdminUser>('/api/v1/admin/users', {
    method: 'POST',
    body: JSON.stringify(req),
  });
}

// ==================== 组织架构（部门树） ====================

export interface Department {
  id: string;
  parent_id: string | null;
  name: string;
  sort_order: number;
  manager_user_id: string | null;
  /** 直属成员数 */
  member_count?: number;
  /** 含子树的成员数（去重） */
  total_member_count?: number;
}

export interface DepartmentCreateReq {
  parent_id?: string | null;
  name: string;
  sort_order?: number;
  manager_user_id?: string | null;
}

export interface DepartmentPatchReq {
  name?: string;
  sort_order?: number;
  manager_user_id?: string | null;
}

export interface DepartmentMoveReq {
  parent_id?: string | null;
  sort_order?: number;
}

/** 部门扁平列表（管理端表格/选择器用） */
export async function listDepartments(): Promise<Department[]> {
  const resp = await api<{ departments: Department[] }>('/api/v1/admin/departments');
  return resp.departments;
}

export function createDepartment(req: DepartmentCreateReq): Promise<Department> {
  return api<Department>('/api/v1/admin/departments', {
    method: 'POST',
    body: JSON.stringify(req),
  });
}

/** 改名、排序、负责人（字段缺省 = 不修改） */
export function updateDepartment(
  id: string,
  patch: DepartmentPatchReq,
): Promise<Department> {
  return api<Department>(`/api/v1/admin/departments/${encodeURIComponent(id)}`, {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

/** 移动部门（parent_id 缺省/ null = 移到顶层） */
export function moveDepartment(id: string, req: DepartmentMoveReq): Promise<void> {
  return api<void>(`/api/v1/admin/departments/${encodeURIComponent(id)}/move`, {
    method: 'POST',
    body: JSON.stringify(req),
  });
}

/** 删除部门（仅空叶子；有子部门/成员时 409） */
export function deleteDepartment(id: string): Promise<void> {
  return api<void>(`/api/v1/admin/departments/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

/** 合并部门到目标（冲突时 409 merge_conflict，body.conflicts 为冲突列表） */
export function mergeDepartment(id: string, targetId: string): Promise<void> {
  return api<void>(`/api/v1/admin/departments/${encodeURIComponent(id)}/merge`, {
    method: 'POST',
    body: JSON.stringify({ target_id: targetId }),
  });
}

/** 全量替换用户部门（P1 仅提交一个主部门；空数组 = 清空） */
export function putUserDepartments(
  userId: string,
  req: { department_ids: string[]; primary_id?: string },
): Promise<void> {
  return api<void>(`/api/v1/admin/users/${encodeURIComponent(userId)}/departments`, {
    method: 'PUT',
    body: JSON.stringify(req),
  });
}

export interface DepartmentAuditEntry {
  id: number | string;
  actor_id: string | null;
  /** create | rename | move | merge | delete | assign */
  action: string;
  target_id: string | null;
  before?: unknown;
  after?: unknown;
  created_at: number;
}

/** 最近部门操作（时间倒序） */
export async function listDepartmentAudit(
  limit = 20,
  offset = 0,
): Promise<DepartmentAuditEntry[]> {
  const resp = await api<{ entries: DepartmentAuditEntry[] }>(
    `/api/v1/admin/departments/audit?limit=${limit}&offset=${offset}`,
  );
  return resp.entries;
}

// ==================== 菜单管理（数据驱动 CRUD + 排序） ====================

export interface ModuleCreateReq {
  id: string;
  label: string;
  /** 图标：前端精灵名（如 folder）或 emoji 字符 */
  icon?: string;
  route: string;
  description?: string;
  /** 缺省 = 停用 */
  enabled?: boolean;
  roles?: string[];
}

export interface ModuleUpdateReq {
  label?: string;
  icon?: string;
  route?: string;
  description?: string;
  enabled?: boolean;
  ready?: boolean;
  roles?: string[];
}

export function createModule(req: ModuleCreateReq): Promise<{ modules: ModuleView[] }> {
  return api<{ modules: ModuleView[] }>('/api/v1/admin/modules', {
    method: 'POST',
    body: JSON.stringify(req),
  });
}

export function updateModule(
  id: string,
  patch: ModuleUpdateReq,
): Promise<{ modules: ModuleView[] }> {
  return api<{ modules: ModuleView[] }>(`/api/v1/admin/modules/${encodeURIComponent(id)}`, {
    method: 'PUT',
    body: JSON.stringify(patch),
  });
}

export function deleteModule(id: string): Promise<{ modules: ModuleView[] }> {
  return api<{ modules: ModuleView[] }>(`/api/v1/admin/modules/${encodeURIComponent(id)}`, {
    method: 'DELETE',
  });
}

/** 调整导航顺序（全量 id 排列） */
export function reorderModules(ids: string[]): Promise<{ modules: ModuleView[] }> {
  return api<{ modules: ModuleView[] }>('/api/v1/admin/modules/reorder', {
    method: 'POST',
    body: JSON.stringify({ ids }),
  });
}

export function logout(): void {
  void fetch('/api/v1/auth/logout', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    credentials: 'same-origin',
    body: '{}',
  })
    .catch(() => {})
    .finally(() => {
      clearToken();
      location.replace(`${import.meta.env.BASE_URL}login`);
    });
}
// ==================== 服务配置：客户端品牌 ====================

export interface BrandConfig {
  app_name: string;
  company_name: string;
  /** data URL（data:image/...;base64,...）；null = 内置默认图标 */
  logo: string | null;
}

export function getBrand(): Promise<BrandConfig> {
  return api('/api/v1/admin/brand');
}

export function setBrand(patch: {
  app_name?: string;
  company_name?: string;
  logo?: string | null;
}): Promise<BrandConfig> {
  return api('/api/v1/admin/brand', { method: 'PUT', body: JSON.stringify(patch) });
}

// ==================== 服务配置：LDAP/企业目录 ====================

export type LdapProvider = 'mock' | 'ldap' | 'oidc';

export interface LdapConfigView {
  provider: LdapProvider;
  url: string;
  base_dn: string;
  directory_id: string;
  directory_filter: string;
  bind_dn: string;
  /** 是否已设置绑定密码（密码本身永不回传） */
  bind_pass_set: boolean;
  user_filter: string;
  timeout_secs: number;
}

export interface LdapConfigPatch {
  provider?: LdapProvider;
  url?: string;
  base_dn?: string;
  directory_id?: string;
  directory_filter?: string;
  bind_dn?: string;
  /** 空串 = 不修改 */
  bind_pass?: string;
  user_filter?: string;
  timeout_secs?: number;
}

export interface LdapTestResult {
  reachable: boolean;
  detail: string;
}

export function getLdap(): Promise<LdapConfigView> {
  return api('/api/v1/admin/ldap');
}

export function setLdap(patch: LdapConfigPatch): Promise<LdapConfigView> {
  return api('/api/v1/admin/ldap', { method: 'PUT', body: JSON.stringify(patch) });
}

export function testLdap(): Promise<LdapTestResult> {
  return api('/api/v1/admin/ldap/test', { method: 'POST' });
}

export interface LdapSyncStatus {
  enabled: boolean;
  report: {
    last_attempt_at: number | null;
    last_success_at: number | null;
    seen: number;
    applied: number;
    conflicts: number;
    disabled: number;
    absence_paused: boolean;
    local_admin_available?: boolean | null;
    error: string | null;
  };
}

export function getLdapSyncStatus(): Promise<LdapSyncStatus> {
  return api('/api/v1/admin/ldap/sync');
}

export function triggerLdapSync(): Promise<void> {
  return api('/api/v1/admin/ldap/sync', { method: 'POST' });
}

// ==================== 服务配置：会议服务（LiveKit） ====================

export interface MeetConfigView {
  /** LiveKit 信令地址（ws:// 或 wss://） */
  url: string;
  api_key: string;
  /** 是否已设置 API Secret（密码本身永不回传） */
  api_secret_set: boolean;
  token_ttl_secs: number;
  allow_screen_share: boolean;
  /** 是否具备签发入会令牌的必要配置 */
  configured: boolean;
}

export interface MeetConfigPatch {
  url?: string;
  api_key?: string;
  /** 空串 = 不修改已存密钥 */
  api_secret?: string;
  token_ttl_secs?: number;
  allow_screen_share?: boolean;
}

export interface MeetTestResult {
  reachable: boolean;
  detail: string;
}

export function getMeet(): Promise<MeetConfigView> {
  return api('/api/v1/admin/meet');
}

export function setMeet(patch: MeetConfigPatch): Promise<MeetConfigView> {
  return api('/api/v1/admin/meet', { method: 'PATCH', body: JSON.stringify(patch) });
}

export function testMeet(): Promise<MeetTestResult> {
  return api('/api/v1/admin/meet/test', { method: 'POST' });
}

// ---- 统一配置中心（经 admin-service BFF 透传 config-service） ----

export interface CcApp {
  app_id: string;
  name: string;
  description: string;
  enabled: boolean;
}

export interface CcItemMeta {
  app_id: string;
  key: string;
  title: string;
  description: string;
  domain: string;
  type: string;
  default: unknown;
  options?: string[];
  min?: number;
  max?: number;
  reload: 'hot' | 'restart' | 'snapshot';
  sensitivity: 'internal' | 'public' | 'secret';
  visible: boolean;
}

export interface CcEntry {
  app_id: string;
  env: string;
  key: string;
  value: unknown;
  group: string;
  reload: string;
  sensitivity: string;
  updated_by: string;
  updated_at: number;
}

export interface CcRelease {
  targets?: Record<string, number | null> | null;
  id: number;
  app_id: string;
  env: string;
  revision: number;
  snapshot: Record<string, unknown>;
  source: string;
  commit_sha?: string | null;
  note: string;
  created_by: string;
  created_at: number;
  active: boolean;
}

export interface CcAudit {
  id: number;
  app_id: string;
  env: string;
  key: string;
  action: string;
  before: unknown;
  after: unknown;
  source: string;
  actor: string;
  at: number;
}

export interface CcInstance {
  instance_id: string;
  app_id: string;
  env: string;
  revision: string;
  delivery?: {
    received: string;
    pending_restart: string[];
    runtime?: { source: string; backup_revision: number; backup_failed: boolean; apply_failed: boolean };
  };
  applied_ok: boolean;
  last_error?: string | null;
  heartbeat_at: number;
}

const CC = '/api/v1/config-center';

export function ccApps(): Promise<CcApp[]> {
  return api(`${CC}/apps`);
}

export function ccItems(app: string): Promise<CcItemMeta[]> {
  return api(`${CC}/items?app=${encodeURIComponent(app)}`);
}

export function ccEntries(
  app: string,
  env: string,
): Promise<{ entries: CcEntry[]; active_revision: number | null }> {
  return api(`${CC}/entries?app=${encodeURIComponent(app)}&env=${env}`);
}

export function ccPutEntry(body: {
  app_id: string;
  env: string;
  key: string;
  value: unknown;
  base_revision?: number | null;
  confirm_env?: string;
  note?: string;
}): Promise<{ entry: CcEntry; release: CcRelease }> {
  return api(`${CC}/entries`, { method: 'PUT', body: JSON.stringify(body) });
}

export function ccDeleteEntry(
  app: string,
  env: string,
  key: string,
  baseRevision?: number | null,
): Promise<{ deleted: string; release: CcRelease }> {
  const q = new URLSearchParams({ app, env, key });
  if (baseRevision != null) q.set('base_revision', String(baseRevision));
  if (env === 'prod') q.set('confirm_env', 'prod');
  return api(`${CC}/entries?${q}`, { method: 'DELETE' });
}

export function ccReleases(app: string, env: string, activeOnly = false): Promise<CcRelease[]> {
  return api(`${CC}/releases?app=${encodeURIComponent(app)}&env=${env}&active_only=${activeOnly}`);
}

export function ccRollback(body: {
  app_id: string;
  env: string;
  revision: number;
  base_revision?: number | null;
  confirm_env?: string;
}): Promise<CcRelease> {
  return api(`${CC}/rollback`, { method: 'POST', body: JSON.stringify(body) });
}

export function ccAudit(app: string, env: string): Promise<CcAudit[]> {
  return api(`${CC}/audit?app=${encodeURIComponent(app)}&env=${env}&limit=100`);
}

export function ccInstances(app: string, env: string): Promise<CcInstance[]> {
  return api(`${CC}/instances?app=${encodeURIComponent(app)}&env=${env}`);
}

// ==================== 日志中心 / 应用日志 ====================

export interface AdminLogOperation {
  id: string;
  at: string;
  at_ms: number;
  actor: string;
  category: 'create' | 'update' | 'delete' | 'publish' | 'move' | 'other' | string;
  action: string;
  target: string;
  detail: string;
  ip: string;
  result: 'success' | 'failed' | string;
  status: number;
  method: string;
  path: string;
  trace_id: string;
  duration_ms: number;
  request?: unknown;
}

export interface AdminLogLogin {
  id: string;
  at: string;
  at_ms: number;
  username: string;
  result: 'success' | 'failed' | string;
  reason: string;
  ip: string;
  client: string;
  session: 'active' | 'none' | string;
  trace_id: string;
}

export interface AdminLogOverview {
  operations_total: number;
  operations_ok: number;
  operations_failed: number;
  logins_failed: number;
  config_publishes: number;
  retention_days: number;
}

export interface AdminLogOperationPage {
  total: number;
  page: number;
  page_size: number;
  items: AdminLogOperation[];
}

export interface AdminLogLoginPage {
  total: number;
  page: number;
  page_size: number;
  items: AdminLogLogin[];
}

export interface AppLogLine {
  ts?: string;
  at_ms?: number;
  level: string;
  target: string;
  message: string;
  raw: string;
}

export interface AppLogResponse {
  service: string;
  available: boolean;
  size_bytes: number;
  updated_at: string | null;
  total_matched: number;
  items: AppLogLine[];
}

export interface AppLogService {
  name: string;
  available: boolean;
  size_bytes: number;
  updated_at: string | null;
}

export interface RelatedLog {
  service: string;
  ts?: string;
  level: string;
  message: string;
  raw: string;
}

export function adminLogOverview(range: string): Promise<AdminLogOverview> {
  return api<AdminLogOverview>(`/api/v1/admin/logs/overview?range=${encodeURIComponent(range)}`);
}

export function adminLogOperations(params: {
  range: string;
  category?: string;
  result?: string;
  q?: string;
  actor?: string;
  page?: number;
  page_size?: number;
}): Promise<AdminLogOperationPage> {
  const q = new URLSearchParams({ range: params.range });
  if (params.category) q.set('category', params.category);
  if (params.result) q.set('result', params.result);
  if (params.q) q.set('q', params.q);
  if (params.actor) q.set('actor', params.actor);
  if (params.page) q.set('page', String(params.page));
  if (params.page_size) q.set('page_size', String(params.page_size));
  return api<AdminLogOperationPage>(`/api/v1/admin/logs/operations?${q}`);
}

export function adminLogLogins(params: {
  range: string;
  result?: string;
  q?: string;
  page?: number;
  page_size?: number;
}): Promise<AdminLogLoginPage> {
  const q = new URLSearchParams({ range: params.range });
  if (params.result) q.set('result', params.result);
  if (params.q) q.set('q', params.q);
  if (params.page) q.set('page', String(params.page));
  if (params.page_size) q.set('page_size', String(params.page_size));
  return api<AdminLogLoginPage>(`/api/v1/admin/logs/logins?${q}`);
}

export function adminAppLogServices(): Promise<AppLogService[]> {
  return api<AppLogService[]>('/api/v1/admin/logs/app/services');
}

export function adminAppLogs(params: {
  service: string;
  range: string;
  level?: string;
  q?: string;
  lines?: number;
}): Promise<AppLogResponse> {
  const q = new URLSearchParams({ service: params.service, range: params.range });
  if (params.level) q.set('level', params.level);
  if (params.q) q.set('q', params.q);
  if (params.lines) q.set('lines', String(params.lines));
  return api<AppLogResponse>(`/api/v1/admin/logs/app?${q}`);
}

export function adminRelatedLogs(traceId: string): Promise<RelatedLog[]> {
  return api<RelatedLog[]>(
    `/api/v1/admin/logs/related?trace_id=${encodeURIComponent(traceId)}`,
  );
}
