//! 个人通讯录分组（仅本人可见，与部门树完全独立）：模型、存储抽象与两套实现。

pub mod model;
pub mod store;
pub mod store_pg;

pub use model::{
    clean_name, dedup_ids, ContactGroup, ContactGroupError, ContactGroupView,
    CreateContactGroupRequest, SetContactGroupMembersRequest, UpdateContactGroupRequest,
    MAX_GROUPS_PER_USER, MAX_MEMBERS_PER_GROUP,
};
pub use store::{ContactGroupStore, MemoryContactGroupStore};
pub use store_pg::PgContactGroupStore;
