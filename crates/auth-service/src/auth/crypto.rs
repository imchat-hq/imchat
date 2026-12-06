//! TOTP 种子信封加密（AES-256-GCM）— FR-AUTH-03 / NFR-SEC
//!
//! 存储格式：`base64(nonce[12] || ciphertext||tag)`
//! AAD 绑定 user_id：种子密文不能跨用户搬运（防止把 A 的密文写到 B 行）。
//!
//! 密钥来源：配置 `[auth.mfa.totp].seed_key`（Base64 32 字节，生产由 Vault 注入）；
//! 留空时开发模式生成随机密钥（种子不跨重启存活，启动日志会警告）。

use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use uuid::Uuid;

#[derive(Clone)]
pub struct SeedCipher {
    key: [u8; 32],
}

impl SeedCipher {
    /// 从 Base64 解码 32 字节密钥
    pub fn from_base64(s: &str) -> anyhow::Result<Self> {
        let bytes = B64.decode(s.trim())?;
        let len = bytes.len();
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("seed_key 需为 32 字节（Base64 解码后），实际 {len}"))?;
        Ok(Self { key: arr })
    }

    /// 随机密钥（仅限开发：进程重启后旧种子无法解密）
    pub fn random() -> Self {
        // uuid v4 底层为 OS CSPRNG；两个 v4 拼出 32 字节
        let mut arr = [0u8; 32];
        arr[..16].copy_from_slice(Uuid::new_v4().as_bytes());
        arr[16..].copy_from_slice(&Uuid::new_v4().as_bytes()[..16]);
        Self { key: arr }
    }

    fn gcm(&self) -> Aes256Gcm {
        // 长度已在构造时校验（32 字节），此处不会失败
        Aes256Gcm::new_from_slice(&self.key).expect("密钥长度恒为 32 字节")
    }

    /// 加密种子（AAD = user_id）
    pub fn encrypt(&self, user_id: Uuid, plaintext: &str) -> anyhow::Result<String> {
        let cipher = self.gcm();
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

    /// 解密种子（密钥不符或密文被篡改 → 报错，绝不返回明文猜测）
    pub fn decrypt(&self, user_id: Uuid, encoded: &str) -> anyhow::Result<String> {
        let cipher = self.gcm();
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
        assert!(c.decrypt(uid, &B64.encode(raw)).is_err(), "GCM tag 校验应拒绝篡改");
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
    fn decrypt_rejects_garbage() {
        let c = SeedCipher::random();
        assert!(c.decrypt(Uuid::new_v4(), "AAAA").is_err());
        assert!(c.decrypt(Uuid::new_v4(), &B64.encode([7u8; 5])).is_err());
    }
}