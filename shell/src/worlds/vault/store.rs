//! Vault presentation helpers. Ciphertext/legacy migration live in cyb-core.
pub use cyb_core::private_vault::Entry;
pub const KINDS: [&str;5] = ["password","key","seed","otp","custom"];
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// RFC 6238 TOTP for an `otp` entry: (six digits, seconds until they die).
/// The secret is the usual base32 blob authenticator apps exchange.
pub fn totp(secret_b32: &str, unix: u64) -> Option<(String, u64)> {
    use hmac::{Hmac, Mac};
    let cleaned: String = secret_b32
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '=')
        .collect();
    let key = base32::decode(
        base32::Alphabet::Rfc4648 { padding: false },
        &cleaned.to_ascii_uppercase(),
    )?;
    let step = unix / 30;
    let mut mac = <Hmac<sha1::Sha1> as Mac>::new_from_slice(&key).ok()?;
    mac.update(&step.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0xf) as usize;
    let code = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]) % 1_000_000;
    Some((format!("{code:06}"), 30 - unix % 30))
}


#[cfg(test)]
mod tests {
    use super::*;
    /// RFC 6238 Appendix B test vector (SHA-1, ASCII key "12345678901234567890"
    /// = base32 GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ), T = 59s -> 94287082.
    #[test]
    fn totp_matches_rfc_6238() {
        let (code, left) = totp("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 59).unwrap();
        assert_eq!(code, "287082"); // six-digit truncation of 94287082
        assert_eq!(left, 1);
    }

    #[test]
    fn totp_rejects_garbage() {
        assert!(totp("not base32 at all!!!", 59).is_none());
    }
}
