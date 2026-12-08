//! 文件写入辅助：运行期配置落盘时收紧权限（审计 S4，Unix 下 0600）
//! 并保证原子性（审计 A-05：先写临时文件 + fsync 再 rename，读者只会看到完整文件）

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// 原子写：先写临时文件再 rename；Unix 下权限 0600（仅属主可读写）。
pub fn write_private(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // 同一进程内并发写同一路径时临时文件名也不能冲突（存储层虽已加锁，仍兜底）
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    // rename 元数据落盘（崩溃后仍指向新内容）；部分文件系统不支持目录 fsync，忽略错误
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// 带乐观锁的原子写：仅当文件 mtime 仍等于 `expected` 时写入。
/// 返回 `Ok(false)` = 文件已被其他副本修改，调用方应重载后重试。
pub fn write_if_unchanged(
    path: &Path,
    contents: &[u8],
    expected: Option<std::time::SystemTime>,
) -> std::io::Result<bool> {
    if let Some(expected) = expected {
        let current = std::fs::metadata(path).ok().and_then(|m| m.modified().ok());
        // 期望有基线但文件消失/被替换 → 视为冲突（避免覆盖其他副本的删除/重建）
        if current != Some(expected) {
            return Ok(false);
        }
    }
    write_private(path, contents)?;
    Ok(true)
}
