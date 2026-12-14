//! TOTP 种子信封加密（AES-256-GCM）— FR-AUTH-03 / NFR-SEC
//!
//! 存储格式：`base64(nonce[12] || ciphertext||tag)`
//! AAD 绑定 user_id：种子密文不能跨用户搬运（防止把 A 的密文写到 B 行）。
//!
//! 密钥来源：配置 `[auth.mfa.totp].seed_key`（Base64 32 字节，生产由 Vault 注入）；
//! 留空时开发模式使用 `data/totp-seed.key`（首次自动生成，重启复用），
//! 生产模式空值会拒绝启动。
//!
//! 轮换：新密钥上线后把旧密钥配置到 `EIM_TOTP_SEED_KEY_OLD`，解密时先试新密钥、
//! 失败再试旧密钥（双解密窗口）；用户下次验证通过即完成“可解密”验证，
//! 新绑定的种子始终用新密钥加密。确认无旧密钥请求后移除旧密钥配置。

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use uuid::Uuid;

#[derive(Clone)]
pub struct SeedCipher {
    key: [u8; 32],
    /// 轮换过渡期的旧密钥（仅用于解密；新写入始终使用 `key`）
    old_key: Option<[u8; 32]>,
}

/// 校验种子密钥强度：必须是 Base64 编码的 32 字节，且不能是低熵值
/// （全零 / 全相同字节 / 重复短模式），防止生产用占位值“看起来已配置”。
pub fn validate_seed_key(s: &str) -> anyhow::Result<()> {
    let bytes = B64
        .decode(s.trim())
        .map_err(|_| anyhow::anyhow!("seed_key 不是合法 Base64"))?;
    if bytes.len() != 32 {
        anyhow::bail!(
            "seed_key 需为 32 字节（Base64 解码后），实际 {}",
            bytes.len()
        );
    }
    let distinct = bytes.iter().collect::<std::collections::HashSet<_>>().len();
    if distinct < 8 {
        anyhow::bail!("seed_key 熵过低（32 字节中仅 {distinct} 种取值），请使用强随机密钥");
    }
    Ok(())
}

impl SeedCipher {
    /// 从 Base64 解码 32 字节密钥
    pub fn from_base64(s: &str) -> anyhow::Result<Self> {
        Ok(Self {
            key: decode_key(s)?,
            old_key: None,
        })
    }

    /// 带旧密钥的双解密窗口（密钥轮换过渡期使用）
    pub fn from_base64_with_old(current: &str, old: Option<&str>) -> anyhow::Result<Self> {
        let old_key = match old.map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => Some(decode_key(v)?),
            None => None,
        };
        Ok(Self {
            key: decode_key(current)?,
            old_key,
        })
    }

    /// 是否配置了旧密钥（启动日志提示用）
    pub fn has_old_key(&self) -> bool {
        self.old_key.is_some()
    }

    /// 随机密钥（仅限开发：进程重启后旧种子无法解密）
    pub fn random() -> Self {
        // uuid v4 底层为 OS CSPRNG；两个 v4 拼出 32 字节
        let mut arr = [0u8; 32];
        arr[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        arr[16..].copy_from_slice(&Uuid::new_v4().as_bytes()[..16]);
        Self {
            key: arr,
            old_key: None,
        }
    }

    /// 生成随机密钥的 Base64 文本（开发模式首次落盘，后续启动复用）
    pub fn random_base64() -> String {
        let mut arr = [0u8; 32];
        arr[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        arr[16..].copy_from_slice(&Uuid::new_v4().as_bytes()[..16]);
        B64.encode(arr)
    }

    fn gcm(key: &[u8; 32]) -> Aes256Gcm {
        Aes256Gcm::new_from_slice(key).expect("密钥长度恒为 32 字节")
    }

    /// 加密种子（AAD = user_id）；始终使用当前密钥（旧密钥只读）
    pub fn encrypt(&self, user_id: Uuid, plaintext: &str) -> anyhow::Result<String> {
        let cipher = Self::gcm(&self.key);
        // 96 bit nonce：uuid v4 有 122 bit 熵，足够
        let mut nonce = [0u8; 12];
        nonce.copy_from_slice(&Uuid::new_v4().as_bytes()[..12]);

        let ct = cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: user_id.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("种子加密失败"))?;

        let mut out = Vec::with_capacity(12 + ct.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        Ok(B64.encode(out))
    }

    /// 解密种子（密钥不符或密文被篡改 → 报错，绝不返回明文猜测）。
    /// 密钥轮换过渡期：当前密钥失败后尝试旧密钥，成功时不改写存储，
    /// 旧密钥移除前用户仍可正常验证 TOTP。
    pub fn decrypt(&self, user_id: Uuid, encoded: &str) -> anyhow::Result<String> {
        match Self::decrypt_with(&self.key, user_id, encoded) {
            Ok(pt) => Ok(pt),
            Err(first) => match &self.old_key {
                Some(old) => Self::decrypt_with(old, user_id, encoded).map_err(|_| first),
                None => Err(first),
            },
        }
    }

    fn decrypt_with(key: &[u8; 32], user_id: Uuid, encoded: &str) -> anyhow::Result<String> {
        let cipher = Self::gcm(key);
        let raw = B64.decode(encoded.trim())?;
        let (nonce, ct) = raw
            .split_at_checked(12)
            .ok_or_else(|| anyhow::anyhow!("种子密文长度非法"))?;
        let pt = cipher
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: user_id.as_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("种子解密失败（密钥不匹配或密文被篡改）"))?;
        String::from_utf8(pt).map_err(|e| anyhow::anyhow!("种子明文非 UTF-8: {e}"))
    }
}

fn decode_key(s: &str) -> anyhow::Result<[u8; 32]> {
    let bytes = B64.decode(s.trim())?;
    let len = bytes.len();
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("seed_key 需为 32 字节（Base64 解码后），实际 {len}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let c = SeedCipher::random();
        let uid = Uuid::new_v4();
        let enc = c.encrypt(uid, "JBSWY3DPEHPK3PXP").unwrap();
        assert_ne!(enc, "JBSWY3DPEHPK3PXP", "存储的必须是密文");
        assert_eq!(c.decrypt(uid, &enc).unwrap(), "JBSWY3DPEHPK3PXP");
    }

    #[test]
    fn wrong_key_fails() {
        let c1 = SeedCipher::random();
        let c2 = SeedCipher::random();
        let uid = Uuid::new_v4();
        let enc = c1.encrypt(uid, "secret").unwrap();
        assert!(c2.decrypt(uid, &enc).is_err(), "错误密钥应解密失败");
    }

    #[test]
    fn tampered_ciphertext_fails() {
        let c = SeedCipher::random();
        let uid = Uuid::new_v4();
        let enc = c.encrypt(uid, "secret").unwrap();
        let mut raw = B64.decode(&enc).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0x01; // 篡改 tag 一个 bit
        assert!(
            c.decrypt(uid, &B64.encode(raw)).is_err(),
            "GCM tag 校验应拒绝篡改"
        );
    }

    #[test]
    fn aad_binds_user_id() {
        let c = SeedCipher::random();
        let (u1, u2) = (Uuid::new_v4(), Uuid::new_v4());
        let enc = c.encrypt(u1, "secret").unwrap();
        assert!(
            c.decrypt(u2, &enc).is_err(),
            "密文换用户应解密失败（AAD 绑定）"
        );
    }

    #[test]
    fn from_base64_validates_length() {
        assert!(SeedCipher::from_base64(&B64.encode([0u8; 32])).is_ok());
        assert!(SeedCipher::from_base64(&B64.encode([0u8; 16])).is_err());
        assert!(SeedCipher::from_base64("not-base64!!").is_err());
    }

    #[test]
    fn validate_seed_key_rejects_low_entropy() {
        assert!(
            validate_seed_key(&B64.encode([0u8; 32])).is_err(),
            "全零密钥应拒绝"
        );
        assert!(
            validate_seed_key(&B64.encode([7u8; 32])).is_err(),
            "重复字节应拒绝"
        );
        assert!(
            validate_seed_key("REPLACE_WITH_BASE64_32_BYTES").is_err(),
            "占位值应拒绝"
        );
        let mut strong = [0u8; 32];
        for (i, b) in strong.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(37).wrapping_add(11);
        }
        assert!(validate_seed_key(&B64.encode(strong)).is_ok());
    }

    #[test]
    fn old_key_decrypts_during_rotation() {
        let new_key = [3u8; 32];
        let old_key = [9u8; 32];
        let old = SeedCipher::from_base64(&B64.encode(old_key)).unwrap();
        let uid = Uuid::new_v4();
        let enc = old.encrypt(uid, "JBSWY3DPEHPK3PXP").unwrap();

        // 仅新密钥无法解密旧密文
        let new_only = SeedCipher::from_base64(&B64.encode(new_key)).unwrap();
        assert!(new_only.decrypt(uid, &enc).is_err());

        // 双密钥窗口：旧密文可解密，新写入用新密钥
        let rotated =
            SeedCipher::from_base64_with_old(&B64.encode(new_key), Some(&B64.encode(old_key)))
                .unwrap();
        assert!(rotated.has_old_key());
        assert_eq!(rotated.decrypt(uid, &enc).unwrap(), "JBSWY3DPEHPK3PXP");
        let fresh = rotated.encrypt(uid, "NEWSEED").unwrap();
        assert_eq!(new_only.decrypt(uid, &fresh).unwrap(), "NEWSEED");
        assert!(old.decrypt(uid, &fresh).is_err(), "新密文不应被旧密钥解开");
    }

    #[test]
    fn same_fixed_key_works_across_instances() {
        let key = B64.encode(
            (0..32u8)
                .map(|i| i.wrapping_mul(11).wrapping_add(5))
                .collect::<Vec<_>>(),
        );
        let uid = Uuid::new_v4();
        let a = SeedCipher::from_base64(&key).unwrap();
        let enc = a.encrypt(uid, "SHAREDSEED").unwrap();
        // 模拟另一副本 / 重启：同一 seed_key 必须解密一致
        let b = SeedCipher::from_base64(&key).unwrap();
        assert_eq!(b.decrypt(uid, &enc).unwrap(), "SHAREDSEED");
    }

    #[test]
    fn random_base64_is_reusable_key() {
        let key = SeedCipher::random_base64();
        assert_eq!(B64.decode(&key).unwrap().len(), 32);
        let uid = Uuid::new_v4();
        let a = SeedCipher::from_base64(&key).unwrap();
        let enc = a.encrypt(uid, "DEVSECRET").unwrap();
        // 模拟重启：落盘密钥重新加载后仍可解密
        let b = SeedCipher::from_base64(&key).unwrap();
        assert_eq!(b.decrypt(uid, &enc).unwrap(), "DEVSECRET");
    }

    #[test]
    fn decrypt_rejects_garbage() {
        let c = SeedCipher::random();
        assert!(c.decrypt(Uuid::new_v4(), "AAAA").is_err());
        assert!(c.decrypt(Uuid::new_v4(), &B64.encode([7u8; 5])).is_err());
    }
}
