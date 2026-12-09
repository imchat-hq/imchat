//! 开发联调辅助：根据 Base32 种子打印当前动码令验证码
//!
//! 用法：cargo run -p auth-service --example totp -- <BASE32_SECRET>
//! （模拟手机动码令 App，仅开发环境使用）

use otpauth::TOTP;

fn main() {
    let secret = std::env::args()
        .nth(1)
        .expect("用法: cargo run -p auth-service --example totp -- <BASE32_SECRET>");
    let totp = TOTP::from_base32(&secret).expect("无效的 Base32 种子");
    let now = chrono::Utc::now().timestamp().max(0) as u64;
    println!("{:06}", totp.generate(30, now));
    eprintln!("（当前码剩余有效期 {} 秒）", 30 - now % 30);
}
