//! Secret 信封加密（AES-256-GCM）：主密钥 EIM_CONFIG_MASTER_KEY（Base64 32 字节，不入库）。
//! AAD 绑定 app|env|key，密文不能跨配置项搬运。主密钥必须随备份，否则重装后无法解密。

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use uuid::Uuid;

#[derive(Clone)]
pub struct SecretCipher {
    key: [u8; 32],
}

impl SecretCipher {
    pub fn from_base64(s: &str) -> anyhow::Result<Self> {
        let bytes = B64
            .decode(s.trim())
            .map_err(|_| anyhow::anyhow!("master_key 不是合法 Base64"))?;
        let key: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("master_key 需为 32 字节（Base64 解码后）"))?;
        let distinct = key.iter().collect::<std::collections::HashSet<_>>().len();
        anyhow::ensure!(distinct >= 8, "master_key 熵过低，请使用强随机密钥");
        Ok(Self { key })
    }

    fn gcm(&self) -> Aes256Gcm {
        Aes256Gcm::new_from_slice(&self.key).expect("密钥长度恒为 32 字节")
    }

    pub fn encrypt(&self, aad: &str, plaintext: &str) -> anyhow::Result<String> {
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&Uuid::new_v4().as_bytes()[..12]);
        let ct = self
            .gcm()
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("Secret 加密失败"))?;
        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(format!("enc:v1:{}", B64.encode(out)))
    }

    pub fn decrypt(&self, aad: &str, encoded: &str) -> anyhow::Result<String> {
        let raw = B64.decode(
            encoded
                .strip_prefix("enc:v1:")
                .ok_or_else(|| anyhow::anyhow!("Secret 密文格式非法"))?,
        )?;
        let (nonce, ct) = raw
            .split_at_checked(12)
            .ok_or_else(|| anyhow::anyhow!("Secret 密文长度非法"))?;
        let pt = self
            .gcm()
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("Secret 解密失败（主密钥不匹配或密文被篡改）"))?;
        String::from_utf8(pt).map_err(|e| anyhow::anyhow!("Secret 明文非 UTF-8: {e}"))
    }
}

pub fn aad(app: &str, env: &str, key: &str) -> String {
    format!("{app}|{env}|{key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher() -> SecretCipher {
        let key: Vec<u8> = (0..32).collect();
        SecretCipher::from_base64(&B64.encode(key)).unwrap()
    }

    #[test]
    fn roundtrip_and_aad_binding() {
        let c = cipher();
        let enc = c.encrypt("auth|prod|smtp.pass", "s3cret").unwrap();
        assert!(enc.starts_with("enc:v1:"));
        assert_eq!(c.decrypt("auth|prod|smtp.pass", &enc).unwrap(), "s3cret");
        assert!(c.decrypt("auth|dev|smtp.pass", &enc).is_err());
    }

    #[test]
    fn weak_key_rejected() {
        assert!(SecretCipher::from_base64(&B64.encode([0u8; 32])).is_err());
        assert!(SecretCipher::from_base64("not-base64!").is_err());
        assert!(SecretCipher::from_base64(&B64.encode([1u8; 16])).is_err());
    }
}
