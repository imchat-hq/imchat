/** 待办任务 API（经网关代理到 task-service） */
import { api } from './client';

export type TaskStatus = 'open' | 'done';
export type TaskPriority = 'low' | 'normal' | 'high';
export type TaskScope = 'assigned' | 'created' | 'all';

export interface Task {
  id: string;
  title: string;
  description: string;
  status: TaskStatus;
  priority: TaskPriority;
  /** 截止时间（unix 毫秒；null = 无） */
  due_at: number | null;
  assignee_id: string;
  creator_id: string;
  created_at: number;
  updated_at: number;
  done_at: number | null;
  source_conv_id: string | null;
  source_msg_id: string | null;
}

export interface TaskList {
  tasks: Task[];
  total: number;
}

export interface TaskQuery {
  scope?: TaskScope;
  status?: TaskStatus;
  q?: string;
  limit?: number;
  offset?: number;
}

function toQuery(params?: TaskQuery): string {
  if (!params) return '';
  const sp = new URLSearchParams();
  if (params.scope) sp.set('scope', params.scope);
  if (params.status) sp.set('status', params.status);
  if (params.q) sp.set('q', params.q);
  if (params.limit !== undefined) sp.set('limit', String(params.limit));
  if (params.offset !== undefined) sp.set('offset', String(params.offset));
  const s = sp.toString();
  return s ? `?${s}` : '';
}

export function listTasks(params?: TaskQuery): Promise<TaskList> {
  return api<TaskList>(`/api/v1/tasks${toQuery(params)}`);
}

export interface CreateTaskInput {
  title: string;
  description?: string;
  due_at?: number | null;
  priority?: TaskPriority;
  assignee_id?: string;
}

export function createTask(input: CreateTaskInput): Promise<Task> {
  return api<Task>('/api/v1/tasks', {
    method: 'POST',
    body: JSON.stringify(input),
  });
}

export interface PatchTaskInput {
  title?: string;
  description?: string;
  priority?: TaskPriority;
  assignee_id?: string;
  /** undefined = 不修改；null = 清除截止时间；数字 = 设置 */
  due_at?: number | null;
  /** open / done（完成 / 重开） */
  status?: TaskStatus;
}

export function patchTask(id: string, patch: PatchTaskInput): Promise<Task> {
  // 显式构造 body：due_at 为 null 时必须序列化进 JSON（清除语义）
  const body: Record<string, unknown> = {};
  if (patch.title !== undefined) body.title = patch.title;
  if (patch.description !== undefined) body.description = patch.description;
  if (patch.priority !== undefined) body.priority = patch.priority;
  if (patch.assignee_id !== undefined) body.assignee_id = patch.assignee_id;
  if ('due_at' in patch) body.due_at = patch.due_at;
  if (patch.status !== undefined) body.status = patch.status;
  return api<Task>(`/api/v1/tasks/${id}`, {
    method: 'PATCH',
    body: JSON.stringify(body),
  });
}

export async function deleteTask(id: string): Promise<void> {
  await api<void>(`/api/v1/tasks/${id}`, { method: 'DELETE' });
}