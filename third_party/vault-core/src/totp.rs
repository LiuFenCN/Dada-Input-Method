//! RFC 6238 TOTP (time-based one-time password), SHA-1 / 6 digits / 30s.
//!
//! Secrets may be plain Base32 (RFC 4648, case-insensitive, padding optional)
//! or a full `otpauth://totp/...?secret=...` URI as exported by Bitwarden /
//! Google Authenticator. No secret is ever logged or persisted by this module.

use hmac::{Hmac, Mac};
use sha1::Sha1;

use crate::error::{Result, VaultError};

const STEP_SECS: u64 = 30;
const DIGITS: u32 = 6;

type HmacSha1 = Hmac<Sha1>;

/// Extract the `secret=` parameter from an otpauth URI; plain Base32 passes
/// through unchanged.
pub fn normalize_secret(input: &str) -> String {
    let s = input.trim();
    if !s.to_ascii_lowercase().starts_with("otpauth://") {
        return s.to_string();
    }
    let query = s.split_once('?').map(|(_, q)| q).unwrap_or("");
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k.eq_ignore_ascii_case("secret") {
                return v.to_string();
            }
        }
    }
    String::new()
}

/// Decode RFC 4648 Base32 (A-Z2-7), tolerating whitespace, padding and case.
fn decode_base32(input: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for c in input.chars() {
        if c == '=' {
            break;
        }
        if c.is_whitespace() || c == '-' {
            continue;
        }
        let v = match c.to_ascii_uppercase() {
            'A'..='Z' => c.to_ascii_uppercase() as u32 - 'A' as u32,
            '2'..='7' => c as u32 - '2' as u32 + 26,
            _ => return Err(VaultError::InvalidData("invalid base32 secret".into())),
        };
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1u32 << bits) - 1;
        }
    }
    if out.is_empty() {
        return Err(VaultError::InvalidData("empty TOTP secret".into()));
    }
    Ok(out)
}

/// Generate the current 6-digit TOTP code for `secret` at unix time `now_secs`.
pub fn generate_totp(secret: &str, now_secs: u64) -> Result<String> {
    generate_at_counter(secret, now_secs / STEP_SECS)
}

fn generate_at_counter(secret: &str, counter: u64) -> Result<String> {
    let key = decode_base32(&normalize_secret(secret))?;
    let mut mac = HmacSha1::new_from_slice(&key)
        .map_err(|e| VaultError::Crypto(format!("totp hmac: {e}")))?;
    mac.update(&counter.to_be_bytes());
    let result = mac.finalize().into_bytes();
    let offset = (result[19] & 0x0f) as usize;
    let binary = u32::from_be_bytes([
        result[offset],
        result[offset + 1],
        result[offset + 2],
        result[offset + 3],
    ]) & 0x7fff_ffff;
    Ok(format!("{:0width$}", binary % 10u32.pow(DIGITS), width = DIGITS as usize))
}

/// Seconds remaining until the current code rotates (for UI countdown).
pub fn seconds_remaining(now_secs: u64) -> u64 {
    STEP_SECS - (now_secs % STEP_SECS)
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 Appendix B test vectors (SHA-1, secret ASCII "12345678901234567890"
    // -> Base32 "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"), truncated to 6 digits.
    const RFC_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

    #[test]
    fn rfc6238_vectors() {
        let cases = [
            (59u64, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
        ];
        for (t, expect) in cases {
            assert_eq!(generate_totp(RFC_SECRET, t).unwrap(), expect, "t={t}");
        }
    }

    #[test]
    fn otpauth_uri_and_lowercase_secret() {
        let uri = "otpauth://totp/ACME:alice?secret=gezdgnbvgy3tqojqgezdgnbvgy3tqojq&issuer=ACME";
        assert_eq!(generate_totp(uri, 59).unwrap(), "287082");
        assert_eq!(normalize_secret(uri), "gezdgnbvgy3tqojqgezdgnbvgy3tqojq");
    }

    #[test]
    fn countdown_wraps_on_step() {
        assert_eq!(seconds_remaining(0), 30);
        assert_eq!(seconds_remaining(1), 29);
        assert_eq!(seconds_remaining(30), 30);
        assert_eq!(seconds_remaining(59), 1);
    }

    #[test]
    fn rejects_bad_secret() {
        assert!(generate_totp("", 0).is_err());
        assert!(generate_totp("not base32!!!", 0).is_err());
    }
}
