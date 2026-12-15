use super::{Folder, Uuid};
// ==================== 解析 / id 编码 ====================

/// 把 IMAP UID 编码为 UUID（首字节 1=收件箱 / 2=已发送，后续 4 字节大端 UID）。
///
/// `MailMessage.id` 是对外契约里的 UUID（路由 `Path<Uuid>`），但 IMAP 只能按 UID
/// 定位邮件；该编码可逆且稳定，保证阅读/标记已读/删除能回到同一条邮件。
/// `UIDVALIDITY` 归一：协议未禁止 0，但 0 会和 v1 布局的“全 0 尾部”撞车，
/// 编码与比对前统一映射成 1。
pub(super) fn norm_uidvalidity(v: u32) -> u32 {
    if v == 0 {
        1
    } else {
        v
    }
}

/// 邮件 id 布局（v2）：
/// `[0]=folder  [1..5]=uidvalidity  [5..9]=uid  [9..16]=0`
///
/// v1（历史数据）只有 `[0]=folder  [1..5]=uid`，其余全 0。
pub fn encode_uid(folder: Folder, uidvalidity: u32, uid: u32) -> Uuid {
    let mut bytes = [0u8; 16];
    bytes[0] = match folder {
        Folder::Inbox => 1,
        Folder::Sent => 2,
        Folder::Drafts => 3,
        Folder::Archive => 4,
        Folder::Trash => 5,
    };
    bytes[1..5].copy_from_slice(&norm_uidvalidity(uidvalidity).to_be_bytes());
    bytes[5..9].copy_from_slice(&uid.to_be_bytes());
    Uuid::from_bytes(bytes)
}

/// 解出 `(folder, uidvalidity, uid)`；`uidvalidity = None` 表示这是 v1 旧 id。
///
/// 判定必须看 `[5..16]` 全 0，不能只看 `[5..9]`：v2 的 uidvalidity 若为 0
/// 会和 v1 的 uid 混淆，导致把 uidvalidity 当成 uid 解、打开错误的邮件。
pub fn decode_uid(id: Uuid) -> Option<(Folder, Option<u32>, u32)> {
    let b = id.as_bytes();
    let folder = match b[0] {
        1 => Folder::Inbox,
        2 => Folder::Sent,
        3 => Folder::Drafts,
        4 => Folder::Archive,
        5 => Folder::Trash,
        _ => return None,
    };
    // encode_uid 生成的 id 尾部 [9..16] 恒为 0；随机 UUID 大多带非零尾巴，
    // 据此拒绝非本服务生成的 id（仅凭文件夹字节会有约 2% 误判）。
    if b[9..16].iter().any(|x| *x != 0) {
        return None;
    }
    if b[5..16].iter().all(|x| *x == 0) {
        let uid = u32::from_be_bytes([b[1], b[2], b[3], b[4]]);
        return (uid > 0).then_some((folder, None, uid));
    }
    let uidvalidity = u32::from_be_bytes([b[1], b[2], b[3], b[4]]);
    let uid = u32::from_be_bytes([b[5], b[6], b[7], b[8]]);
    (uid > 0).then_some((folder, Some(uidvalidity), uid))
}
