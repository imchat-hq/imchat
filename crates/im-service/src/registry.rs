//! 在线连接注册表（M1 单副本内存版）
//!
//! user_id → 该用户所有在线连接。
//! 集群部署时替换为 Redis 路由表 `route:{user_id}` + Stream 跨节点转发
//! （《03-架构设计文档》2.2），本模块接口保持不变。
//!
//! 背压（审计 P-02）：每条连接使用**有界**队列；投递采用非阻塞 `try_send`，
//! 队列满即判定为慢消费者：记录指标并移除连接（写任务随发送端销毁退出），
//! 不影响其他在线用户。广播帧在锁外发送，且整批只序列化一次（Arc<str> 共享）。

use protocol::ws::WsFrame;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use uuid::Uuid;

/// 每条 WS 连接的待发送队列容量（超过则断开慢消费者）
pub fn queue_capacity() -> usize {
    std::env::var("EIM_WS_QUEUE_CAP")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n >= 8)
        .unwrap_or(256)
}

/// 下行数据：已序列化文本（广播共享）或待序列化帧（点对点响应）
#[derive(Debug, Clone)]
pub enum Outbound {
    Frame(WsFrame),
    Text(Arc<str>),
}

struct Conn {
    id: Uuid,
    tx: mpsc::Sender<Outbound>,
}

#[derive(Clone, Default)]
pub struct Registry {
    inner: Arc<Mutex<HashMap<Uuid, Vec<Conn>>>>,
    /// 因队列满被断开的连接数（慢消费者指标）
    dropped_slow: Arc<AtomicU64>,
}

/// 注册表快照（监控/统计用）
#[derive(Debug, Clone, Copy, Default)]
pub struct RegistryStats {
    pub users: usize,
    pub connections: usize,
    pub dropped_slow: u64,
}

impl Registry {
    /// 注册一条连接，返回连接 ID（断开时用 remove 注销）
    pub fn add(&self, user: Uuid, tx: mpsc::Sender<Outbound>) -> Uuid {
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

    /// 向用户的所有在线连接发送一帧；返回成功入队的连接数
    pub fn send(&self, user: &Uuid, frame: &WsFrame) -> usize {
        self.deliver(std::slice::from_ref(user), || {
            Outbound::Frame(frame.clone())
        })
    }

    /// 广播已序列化文本（整批只序列化一次，Arc 克隆共享）
    pub fn broadcast_text(&self, users: &[Uuid], text: &Arc<str>) -> usize {
        self.deliver(users, || Outbound::Text(text.clone()))
    }

    /// 锁外投递：先克隆发送端，再逐个 try_send；队列满/关闭的连接统一移除。
    fn deliver<F>(&self, users: &[Uuid], make: F) -> usize
    where
        F: Fn() -> Outbound,
    {
        let targets: Vec<(Uuid, Uuid, mpsc::Sender<Outbound>)> = {
            let inner = self.inner.lock().unwrap();
            let mut out = Vec::new();
            for user in users {
                if let Some(list) = inner.get(user) {
                    for c in list {
                        out.push((*user, c.id, c.tx.clone()));
                    }
                }
            }
            out
        };

        let mut ok = 0usize;
        let mut slow: Vec<(Uuid, Uuid)> = Vec::new();
        for (user, conn_id, tx) in targets {
            match tx.try_send(make()) {
                Ok(()) => ok += 1,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    slow.push((user, conn_id));
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    // 连接已断开（写任务退出），随下一轮 remove 清理
                    slow.push((user, conn_id));
                }
            }
        }

        if !slow.is_empty() {
            let n = slow.len();
            self.dropped_slow.fetch_add(n as u64, Ordering::Relaxed);
            tracing::warn!(
                dropped = n,
                "WS 慢消费者队列已满，断开连接（其他客户端不受影响）"
            );
            let mut inner = self.inner.lock().unwrap();
            for (user, conn_id) in slow {
                if let Some(list) = inner.get_mut(&user) {
                    list.retain(|c| c.id != conn_id);
                    if list.is_empty() {
                        inner.remove(&user);
                    }
                }
            }
        }
        ok
    }

    pub fn is_online(&self, user: &Uuid) -> bool {
        self.inner.lock().unwrap().contains_key(user)
    }

    pub fn stats(&self) -> RegistryStats {
        let inner = self.inner.lock().unwrap();
        RegistryStats {
            users: inner.len(),
            connections: inner.values().map(|v| v.len()).sum(),
            dropped_slow: self.dropped_slow.load(Ordering::Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn broadcast_text_reaches_all_connections() {
        let reg = Registry::default();
        let user = Uuid::new_v4();
        let (tx1, mut rx1) = mpsc::channel(4);
        let (tx2, mut rx2) = mpsc::channel(4);
        reg.add(user, tx1);
        reg.add(user, tx2);
        let text: Arc<str> = Arc::from("{\"hello\":1}");
        assert_eq!(reg.broadcast_text(&[user], &text), 2);
        for rx in [&mut rx1, &mut rx2] {
            match rx.try_recv().unwrap() {
                Outbound::Text(t) => assert_eq!(&*t, "{\"hello\":1}"),
                _ => panic!("应为文本帧"),
            }
        }
        assert_eq!(reg.stats().connections, 2);
    }

    /// 慢消费者：队列满 → 该连接被移除并计数，其他连接仍收到
    #[tokio::test]
    async fn slow_consumer_is_dropped_without_affecting_others() {
        let reg = Registry::default();
        let slow_user = Uuid::new_v4();
        let fast_user = Uuid::new_v4();

        // 容量 1 且不消费，第二次投递必满
        let (slow_tx, _slow_rx) = mpsc::channel(1);
        let (fast_tx, mut fast_rx) = mpsc::channel(8);
        reg.add(slow_user, slow_tx);
        reg.add(fast_user, fast_tx);

        let text: Arc<str> = Arc::from("first");
        reg.broadcast_text(&[slow_user, fast_user], &text);
        reg.broadcast_text(&[slow_user, fast_user], &text);

        assert!(!reg.is_online(&slow_user), "慢消费者应被移除");
        assert!(reg.is_online(&fast_user), "其他用户不受影响");
        let stats = reg.stats();
        assert_eq!(stats.dropped_slow, 1);
        // fast 至少收到两条
        assert!(fast_rx.try_recv().is_ok());
        assert!(fast_rx.try_recv().is_ok());
    }
}
