/** 待办任务 API（经网关代理到 task-service） */
import { api } from './client';

export type TaskStatus = 'todo' | 'doing' | 'done';
export type TaskPriority = 'low' | 'normal' | 'high';
export type TaskScope = 'assigned' | 'created' | 'all';

export interface Subtask {
  title: string;
  done: boolean;
}

export interface TaskComment {
  id: string;
  author: string;
  text: string;
  ts: number;
}

export interface Task {
  id: string;
  title: string;
  description: string;
  status: TaskStatus;
  priority: TaskPriority;
  /** 截止时间（unix 毫秒；null = 无） */
  due_at: number | null;
  /** 开始时间（unix 毫秒；null = 无） */
  start_at: number | null;
  /** 结束时间（unix 毫秒；null = 无） */
  end_at: number | null;
  /** 开始前多少分钟提醒（0 / null = 不提醒） */
  remind_before_min: number | null;
  assignee_id: string;
  creator_id: string;
  created_at: number;
  updated_at: number;
  done_at: number | null;
  source_conv_id: string | null;
  source_msg_id: string | null;
  project: string | null;
  tags: string[];
  starred: boolean;
  subtasks: Subtask[];
  comments: TaskComment[];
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
  start_at?: number | null;
  end_at?: number | null;
  remind_before_min?: number | null;
  priority?: TaskPriority;
  assignee_id?: string;
  project?: string;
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
  /** undefined = 不修改；null = 清除；数字 = 设置（毫秒） */
  start_at?: number | null;
  end_at?: number | null;
  /** undefined = 不修改；0 = 不提醒 */
  remind_before_min?: number | null;
  status?: TaskStatus;
  project?: string | null;
  tags?: string[];
  starred?: boolean;
  subtasks?: Subtask[];
}

export function patchTask(id: string, patch: PatchTaskInput): Promise<Task> {
  return api<Task>(`/api/v1/tasks/${id}`, {
    method: 'PATCH',
    body: JSON.stringify(patch),
  });
}

export async function deleteTask(id: string): Promise<void> {
  await api<void>(`/api/v1/tasks/${id}`, { method: 'DELETE' });
}
export function addTaskComment(id: string, text: string): Promise<Task> {
  return api<Task>(`/api/v1/tasks/${id}/comments`, {
    method: 'POST',
    body: JSON.stringify({ text }),
  });
}
