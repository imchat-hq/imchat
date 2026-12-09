//! 通用用户偏好存储（仅本人可读写）：模型、存储抽象与两套实现。

pub mod model;
pub mod store;
pub mod store_pg;

pub use model::{
    validate_key, validate_value, PreferenceError, PreferencesResponse, SetPreferenceRequest,
    CONTACTS_SECTION_ORDER_KEY, CONTACT_SECTIONS, MAX_PREFERENCES, MAX_VALUE_BYTES,
};
pub use store::{MemoryUserPreferenceStore, UserPreferenceStore};
pub use store_pg::PgUserPreferenceStore;
