//! 自研最小 LDAP v3 协议栈 + 真实目录 Provider
//!
//! - [`ber`]：BER 编解码
//! - [`filter`]：RFC 4515 过滤器解析与编码（含注入转义）
//! - [`client`]：连接 / 绑定 / 检索 / 分页 / 解绑
//! - [`provider`]：映射为 `AuthProvider`（登录校验 + 目录枚举）

pub mod ber;
pub mod client;
pub mod filter;
pub mod provider;

pub use provider::LdapProvider;
