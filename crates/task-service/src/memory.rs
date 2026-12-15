//! 内存版任务存储（开发/测试；重启丢数据）

use crate::store::{
    StoreError, StoreResult, Task, TaskCursor, TaskFilter, TaskPatch, TaskScope, TaskStatus,
    TaskStore,
};
use async_trait::async_trait;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Default)]
pub struct MemoryStore {
    tasks: std::sync::RwLock<HashMap<Uuid, Task>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl TaskStore for MemoryStore {
    async fn create(&self, task: Task) -> StoreResult<Task> {
        self.tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(task.id, task.clone());
        Ok(task)
    }

    async fn get(&self, id: Uuid) -> StoreResult<Option<Task>> {
        Ok(self
            .tasks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned())
    }

    async fn list(&self, user_id: Uuid, filter: &TaskFilter) -> StoreResult<(Vec<Task>, u64)> {
        let q = filter.query.as_deref().map(|s| s.to_lowercase());
        let mut all: Vec<Task> = self
            .tasks
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|t| match filter.scope {
                TaskScope::Assigned => t.assignee_id == user_id,
                TaskScope::Created => t.creator_id == user_id,
                TaskScope::All => t.assignee_id == user_id || t.creator_id == user_id,
            })
            .filter(|t| filter.status.is_none_or(|s| t.status == s))
            .filter(|t| {
                q.as_ref().is_none_or(|q| {
                    t.title.to_lowercase().contains(q) || t.description.to_lowercase().contains(q)
                })
            })
            .cloned()
            .collect();
        let total = all.len() as u64;
        if let Some(cursor) = filter.cursor {
            all.retain(|t| TaskCursor::from(t).key() > cursor.key());
        }
        all.sort_by_key(|t| TaskCursor::from(t).key());
        let page: Vec<Task> = all
            .into_iter()
            .skip(filter.offset as usize)
            .take(filter.limit as usize)
            .collect();
        Ok((page, total))
    }

    async fn update(&self, id: Uuid, patch: &TaskPatch) -> StoreResult<Task> {
        let mut map = self.tasks.write().unwrap_or_else(|e| e.into_inner());
        let t = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        if let Some(title) = &patch.title {
            t.title = title.clone();
        }
        if let Some(desc) = &patch.description {
            t.description = desc.clone();
        }
        if let Some(p) = patch.priority {
            t.priority = p;
        }
        if let Some(a) = patch.assignee_id {
            t.assignee_id = a;
        }
        if let Some(due) = patch.due_at.clone() {
            t.due_at = due;
        }
        if let Some(start) = patch.start_at.clone() {
            t.start_at = start;
        }
        if let Some(end) = patch.end_at.clone() {
            t.end_at = end;
        }
        if let Some(rem) = patch.remind_before_min.clone() {
            t.remind_before_min = rem;
        }
        if let Some(p) = patch.project.clone() {
            t.project = p;
        }
        if let Some(tags) = &patch.tags {
            t.tags = tags.clone();
        }
        if let Some(s) = patch.starred {
            t.starred = s;
        }
        if let Some(subs) = &patch.subtasks {
            t.subtasks = subs.clone();
        }
        t.updated_at = chrono::Utc::now().timestamp_millis();
        Ok(t.clone())
    }

    async fn set_status(&self, id: Uuid, status: TaskStatus) -> StoreResult<Task> {
        let mut map = self.tasks.write().unwrap_or_else(|e| e.into_inner());
        let t = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        t.status = status;
        t.done_at = match status {
            TaskStatus::Done => Some(chrono::Utc::now().timestamp_millis()),
            _ => None,
        };
        t.updated_at = chrono::Utc::now().timestamp_millis();
        Ok(t.clone())
    }

    async fn add_comment(&self, id: Uuid, comment: crate::store::TaskComment) -> StoreResult<Task> {
        let mut map = self.tasks.write().unwrap_or_else(|e| e.into_inner());
        let t = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        t.comments.push(comment);
        t.updated_at = chrono::Utc::now().timestamp_millis();
        Ok(t.clone())
    }

    async fn remove_comment(&self, id: Uuid, comment_id: Uuid) -> StoreResult<Task> {
        let mut map = self.tasks.write().unwrap_or_else(|e| e.into_inner());
        let t = map.get_mut(&id).ok_or(StoreError::NotFound)?;
        let before = t.comments.len();
        t.comments.retain(|c| c.id != comment_id);
        if t.comments.len() == before {
            return Err(StoreError::NotFound);
        }
        t.updated_at = chrono::Utc::now().timestamp_millis();
        Ok(t.clone())
    }

    async fn delete(&self, id: Uuid) -> StoreResult<bool> {
        Ok(self
            .tasks
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id)
            .is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::TaskPriority;

    fn task(title: &str, assignee: Uuid, creator: Uuid, created_at: i64) -> Task {
        Task {
            id: Uuid::new_v4(),
            title: title.into(),
            description: String::new(),
            status: TaskStatus::Todo,
            priority: TaskPriority::Normal,
            due_at: None,
            start_at: None,
            end_at: None,
            remind_before_min: None,
            assignee_id: assignee,
            creator_id: creator,
            created_at,
            updated_at: created_at,
            done_at: None,
            source_conv_id: None,
            source_msg_id: None,
            project: None,
            tags: vec![],
            starred: false,
            subtasks: vec![],
            comments: vec![],
        }
    }

    #[tokio::test]
    async fn crud_flow() {
        let s = MemoryStore::new();
        let a = Uuid::new_v4();
        let b = Uuid::new_v4();
        let t = s.create(task("写周报", a, b, 100)).await.unwrap();

        // 负责人可见
        let (list, total) = s
            .list(
                a,
                &TaskFilter {
                    scope: TaskScope::Assigned,
                    limit: 20,
                    offset: 0,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(total, 1);
        assert_eq!(list[0].id, t.id);
        // 创建者 scope=created 可见；无关人不可见
        let (list2, total2) = s
            .list(
                b,
                &TaskFilter {
                    scope: TaskScope::Created,
                    limit: 20,
                    offset: 0,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(total2, 1);
        assert_eq!(list2[0].id, t.id);
        let c = Uuid::new_v4();
        let (_, total3) = s
            .list(
                c,
                &TaskFilter {
                    scope: TaskScope::All,
                    limit: 20,
                    offset: 0,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(total3, 0);

        // 完成 → done 排序最后 + done_at 设置
        let done = s.set_status(t.id, TaskStatus::Done).await.unwrap();
        assert_eq!(done.status, TaskStatus::Done);
        assert!(done.done_at.is_some());
        let reopened = s.set_status(t.id, TaskStatus::Todo).await.unwrap();
        assert!(reopened.done_at.is_none());

        // 更新标题 + 清除截止时间
        let up = s
            .update(
                t.id,
                &TaskPatch {
                    title: Some("写月报".into()),
                    due_at: Some(None),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(up.title, "写月报");
        assert!(up.due_at.is_none());

        // 扩展字段：项目/标签/星标/子任务
        let ext = s
            .update(
                t.id,
                &TaskPatch {
                    project: Some(Some("工作".into())),
                    tags: Some(vec!["紧急".into()]),
                    starred: Some(true),
                    subtasks: Some(vec![crate::store::Subtask {
                        title: "a".into(),
                        done: false,
                    }]),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(ext.project.as_deref(), Some("工作"));
        assert_eq!(ext.tags, vec!["紧急"]);
        assert!(ext.starred);
        assert_eq!(ext.subtasks.len(), 1);
        // 清除项目
        let cleared = s
            .update(
                t.id,
                &TaskPatch {
                    project: Some(None),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(cleared.project.is_none());

        // 评论增删
        let cid = Uuid::new_v4();
        let with_c = s
            .add_comment(
                t.id,
                crate::store::TaskComment {
                    id: cid,
                    author: "alice".into(),
                    text: "进展如何".into(),
                    ts: 1,
                },
            )
            .await
            .unwrap();
        assert_eq!(with_c.comments.len(), 1);
        let no_c = s.remove_comment(t.id, cid).await.unwrap();
        assert!(no_c.comments.is_empty());
        assert!(matches!(
            s.remove_comment(t.id, cid).await,
            Err(StoreError::NotFound)
        ));

        // 删除
        assert!(s.delete(t.id).await.unwrap());
        assert!(!s.delete(t.id).await.unwrap());
        assert!(s.get(t.id).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn query_and_sort() {
        let s = MemoryStore::new();
        let a = Uuid::new_v4();
        s.create(task("修复登录BUG", a, a, 300)).await.unwrap();
        s.create(task("修复支付BUG", a, a, 200)).await.unwrap();
        s.create(task(" unrelated", a, a, 100)).await.unwrap();

        let f = TaskFilter {
            scope: TaskScope::Assigned,
            query: Some("bug".into()),
            limit: 20,
            offset: 0,
            ..Default::default()
        };
        let (list, total) = s.list(a, &f).await.unwrap();
        assert_eq!(total, 2); // 不区分大小写
                              // 新创建的在前
        assert_eq!(list[0].title, "修复登录BUG");

        // 分页
        let (page, total) = s
            .list(
                a,
                &TaskFilter {
                    scope: TaskScope::Assigned,
                    limit: 1,
                    offset: 1,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(total, 3);
        assert_eq!(page.len(), 1);
    }

    #[tokio::test]
    async fn update_unknown_not_found() {
        let s = MemoryStore::new();
        let r = s.update(Uuid::new_v4(), &TaskPatch::default()).await;
        assert!(matches!(r, Err(StoreError::NotFound)));
    }

    #[tokio::test]
    #[ignore = "requires isolated EIM_TEST_DATABASE_URL"]
    async fn pg_stable_pages_after_reconnect() {
        use crate::postgres::PgStore;
        let url = std::env::var("EIM_TEST_DATABASE_URL").unwrap();
        let user = Uuid::new_v4();
        let db = PgStore::connect(&url, 2).await.unwrap();
        let mut expected = Vec::new();
        for _ in 0..101 {
            expected.push(db.create(task("same", user, user, 300)).await.unwrap().id);
        }
        expected.sort();
        drop(db);
        let db = PgStore::connect(&url, 2).await.unwrap();
        let mut actual = Vec::new();
        for page in 0..6 {
            let (items, total) = db
                .list(
                    user,
                    &TaskFilter {
                        limit: 20,
                        offset: page * 20,
                        ..Default::default()
                    },
                )
                .await
                .unwrap();
            assert_eq!(total, 101);
            actual.extend(items.into_iter().map(|t| t.id));
        }
        assert_eq!(actual, expected);
        let first = db
            .list(
                user,
                &TaskFilter {
                    limit: 20,
                    ..Default::default()
                },
            )
            .await
            .unwrap()
            .0;
        let cursor = TaskCursor::from(first.last().unwrap());
        db.create(task("new", user, user, 301)).await.unwrap();
        let (second, total) = db
            .list(
                user,
                &TaskFilter {
                    cursor: Some(cursor),
                    limit: 20,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(total, 102);
        assert_eq!(
            second.iter().map(|t| t.id).collect::<Vec<_>>(),
            expected[20..40]
        );
    }
}
