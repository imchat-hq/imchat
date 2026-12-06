//! file-service：文件传输服务（M2）
//!
//! 上传/下载/元数据 + 类型扫描 + sha256 秒传去重。
//! M2 开发版使用本地磁盘存储（blobs 内容寻址 + meta sidecar）；
//! 生产按 ADR-02 切换 MinIO 预签名直传（文件流不过业务服务器）。

pub mod routes;
pub mod scan;
pub mod store;

use common::config::FileSettings;
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub store: Arc<store::DiskStore>,
    pub scanner: Arc<dyn scan::VirusScanner>,
    pub settings: Arc<FileSettings>,
}