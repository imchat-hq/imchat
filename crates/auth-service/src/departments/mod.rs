//! 企业部门树（P1）：模型、树工具、存储抽象与两套实现。
//!
//! 设计依据：《15-组织架构与部门树设计方案》v1.1。
//! - 邻接表 + 递归/内存组装，最大 8 层；
//! - 所有结构写操作单事务 + PG advisory lock 串行化（内存用 Mutex）；
//! - `users.department` 保留为展示文本缓存，改名/合并/主部门变更同事务同步。

pub mod model;
pub mod store;
pub mod store_pg;
pub mod tree;

pub use model::{
    AuditEntry, CreateDepartmentRequest, Department, DepartmentDetail, DepartmentError,
    DepartmentNode, MergeDepartmentRequest, MoveDepartmentRequest, SetUserDepartmentsRequest,
    UpdateDepartmentRequest, UserDepartmentAssignment, UserDepartmentInfo, BACKFILL_MIGRATION,
    MAX_DEPTH,
};
pub use store::{DepartmentStore, MemoryDepartmentStore};
pub use store_pg::PgDepartmentStore;
