//! 邮箱凭据加密（AES-256-GCM）
//!
//! - 存储格式：base64(12 字节随机 nonce || 密文 || 16 字节 tag)
//! - 密钥来源：环境变量 `EIM_MAIL_KEY`（任意长度，经 SHA-256 派生 32 字节密钥）
//! - 生产模式（EIM_ENV=production 或 EIM_STRICT_SECURITY=1）缺失密钥时拒绝启动；
//!   开发模式使用固定派生密钥并打印醒目告警，保证本地开箱即用。
//!
//! 接口层只暴露 `password_set` 布尔，密文与明文都不会出现在 API 响应或日志中。

use aes_gcm::{
    aead::{Aead, AeadCore, KeyInit, OsRng},
    Aes256Gcm, Key, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};
use std::sync::Arc;

const NONCE_LEN: usize = 12;

#[derive(Clone)]
pub struct MailCipher {
    cipher: Aes256Gcm,
}

impl MailCipher {
    /// 从环境变量加载密钥并构造加密器（启动时调用一次）。
    pub fn from_env() -> anyhow::Result<Arc<Self>> {
        match common::security::env_nonempty("EIM_MAIL_KEY") {
            Some(key) => Ok(Arc::new(Self::derive(key.as_bytes()))),
            None => {
                if common::security::strict_security() {
                    anyhow::bail!(
                        "[安全] 生产模式必须配置 EIM_MAIL_KEY（邮箱凭据加密密钥），拒绝启动"
                    );
                }
                tracing::warn!(
                    "[安全] 未配置 EIM_MAIL_KEY，使用固定开发密钥加密邮箱凭据；\
                     仅限本地联调，生产环境（EIM_ENV=production）将拒绝启动"
                );
                Ok(Arc::new(Self::derive(b"eim-dev-mail-key")))
            }
        }
    }

    fn derive(secret: &[u8]) -> Self {
        let key = Sha256::digest(secret);
        Self {
            cipher: Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key)),
        }
    }

    pub fn encrypt(&self, plain: &str) -> anyhow::Result<String> {
        let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
        let ciphertext = self
            .cipher
            .encrypt(&nonce, plain.as_bytes())
            .map_err(|e| anyhow::anyhow!("邮箱凭据加密失败: {e}"))?;
        let mut out = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        out.extend_from_slice(nonce.as_slice());
        out.extend_from_slice(&ciphertext);
        Ok(STANDARD.encode(out))
    }

    pub fn decrypt(&self, encoded: &str) -> anyhow::Result<String> {
        let raw = STANDARD
            .decode(encoded)
            .map_err(|e| anyhow::anyhow!("邮箱凭据解码失败（密文格式无效）: {e}"))?;
        if raw.len() <= NONCE_LEN {
            anyhow::bail!("邮箱凭据解码失败（密文长度不足）");
        }
        let (nonce, ciphertext) = raw.split_at(NONCE_LEN);
        let plain = self
            .cipher
            .decrypt(Nonce::from_slice(nonce), ciphertext)
            .map_err(|_| anyhow::anyhow!("邮箱凭据解密失败（密钥不匹配或密文损坏）"))?;
        String::from_utf8(plain).map_err(|e| anyhow::anyhow!("邮箱凭据解密后不是合法文本: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypt_decrypt_roundtrip() {
        let c = MailCipher::derive(b"unit-test-key");
        let secret = "qq-auth-code-123456";
        let enc = c.encrypt(secret).unwrap();
        assert_ne!(enc, secret);
        assert_eq!(c.decrypt(&enc).unwrap(), secret);
    }

    #[test]
    fn tampered_ciphertext_rejected() {
        let c = MailCipher::derive(b"unit-test-key");
        let mut enc = c.encrypt("secret").unwrap();
        enc.pop();
        assert!(c.decrypt(&enc).is_err());
    }

    #[test]
    fn different_nonce_produces_different_ciphertext() {
        let c = MailCipher::derive(b"unit-test-key");
        assert_ne!(c.encrypt("same").unwrap(), c.encrypt("same").unwrap());
    }
}
