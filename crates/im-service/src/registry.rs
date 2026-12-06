//! 在线连接注册表（M1 单副本内存版）
//!
//! user_id → 该用户所有在线连接。
//! 集群部署时替换为 Redis 路由表 `route:{user_id}` + Stream 跨节点转发
//! （《03-架构设计文档》2.2），本模块接口保持不变。

use protocol::ws::WsFrame;
use std::collections::HashMap;
use std::sync::Mutex;
use tokio::sync::mpsc;
use uuid::Uuid;

struct Conn {
    id: Uuid,
    tx: mpsc::UnboundedSender<WsFrame>,
}

#[derive(Clone, Default)]
pub struct Registry {
    inner: std::sync::Arc<Mutex<HashMap<Uuid, Vec<Conn>>>>,
}

impl Registry {
    /// 注册一条连接，返回连接 ID（断开时用 remove 注销）
    pub fn add(&self, user: Uuid, tx: mpsc::UnboundedSender<WsFrame>) -> Uuid {
        let conn_id = Uuid::new_v4();
        self.inner
            .lock()
            .unwrap()
            .entry(user)
            .or_default()
            .push(Conn { id: conn_id, tx });
        conn_id
    }

    /// 注销一条连接；用户无剩余连接时清理键
    pub fn remove(&self, user: &Uuid, conn_id: Uuid) {
        let mut inner = self.inner.lock().unwrap();
        if let Some(list) = inner.get_mut(user) {
            list.retain(|c| c.id != conn_id);
            if list.is_empty() {
                inner.remove(user);
            }
        }
    }

    /// 向用户的所有在线连接广播一帧；返回成功送达的连接数
    pub fn send(&self, user: &Uuid, frame: &WsFrame) -> usize {
        let mut inner = self.inner.lock().unwrap();
        match inner.get_mut(user) {
            Some(list) => {
                list.retain(|c| c.tx.send(frame.clone()).is_ok());
                list.len()
            }
            None => 0,
        }
    }

    pub fn is_online(&self, user: &Uuid) -> bool {
        self.inner.lock().unwrap().contains_key(user)
    }
}