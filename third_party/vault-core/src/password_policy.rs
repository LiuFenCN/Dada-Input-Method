//! Master password strength policy.
//!
//! Enforced only when a vault is *created*. Existing vaults keep working with
//! whatever password they were created with (we never lock users out of their
//! own data because a rule changed later).

use crate::error::{Result, VaultError};

pub const MIN_LENGTH: usize = 12;

/// Common passwords that pass a naive "length + classes" check but are still
/// trivially guessable. Compared case-insensitively after stripping noise.
const WEAK_PASSWORDS: &[&str] = &[
    "password",
    "password123",
    "password1234",
    "12345678",
    "123456789",
    "1234567890",
    "qwerty123",
    "qwertyuiop",
    "letmein",
    "letmein123",
    "admin123",
    "admin12345",
    "welcome123",
    "iloveyou",
    "111111111111",
    "000000000000",
    "master-pw-1",
    "correct-pw",
    "demo-master-pw",
];

/// Validate a master password. Returns a human-readable error describing the
/// first failing rule, or `Ok(())` when acceptable.
pub fn validate_master_password(password: &str) -> Result<()> {
    let len = password.chars().count();
    if len < MIN_LENGTH {
        return Err(VaultError::InvalidData(format!(
            "master password too short: at least {MIN_LENGTH} characters required"
        )));
    }
    if len > 1024 {
        return Err(VaultError::InvalidData(
            "master password too long (max 1024 characters)".into(),
        ));
    }

    let mut has_lower = false;
    let mut has_upper = false;
    let mut has_digit = false;
    let mut has_symbol = false;
    for c in password.chars() {
        if c.is_ascii_lowercase() {
            has_lower = true;
        } else if c.is_ascii_uppercase() {
            has_upper = true;
        } else if c.is_ascii_digit() {
            has_digit = true;
        } else if !c.is_whitespace() {
            has_symbol = true;
        }
    }
    let classes = [has_lower, has_upper, has_digit, has_symbol]
        .iter()
        .filter(|&&present| present)
        .count();
    if classes < 3 {
        return Err(VaultError::InvalidData(
            "master password too weak: use at least 3 of lowercase / uppercase / digit / symbol"
                .into(),
        ));
    }

    // Reject repeated-character runs (e.g. "aaaaaaaaaaaa", "111111111111").
    let mut run = 1usize;
    let mut prev: Option<char> = None;
    for c in password.chars() {
        if Some(c) == prev {
            run += 1;
            if run >= 4 {
                return Err(VaultError::InvalidData(
                    "master password too weak: avoid 4 or more repeated characters in a row".into(),
                ));
            }
        } else {
            run = 1;
            prev = Some(c);
        }
    }

    // Normalize by dropping whitespace and common "decoration" symbols so
    // "Password123!" cannot slip past the blacklist used for "password123".
    let normalized: String = password
        .chars()
        .filter(|c| !c.is_whitespace() && !"!@#$%^&*()-_=+[]{};:'\",.<>?/\\|`~".contains(*c))
        .flat_map(|c| c.to_lowercase())
        .collect();
    if WEAK_PASSWORDS.iter().any(|weak| normalized == *weak) {
        return Err(VaultError::InvalidData(
            "master password is a known common password; choose something unique".into(),
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_strong_password() {
        assert!(validate_master_password("Tr0ub4dor&3-Correct").is_ok());
        assert!(validate_master_password("Correct-Pw-2026!x").is_ok());
        assert!(validate_master_password("Test@Unicode2026x").is_ok()); // unicode counted as symbol
    }

    #[test]
    fn rejects_short_password() {
        let err = validate_master_password("Ab1!xyz").unwrap_err().to_string();
        assert!(err.contains("too short"), "{err}");
    }

    #[test]
    fn rejects_single_class_password() {
        let err = validate_master_password("abcdefghijklmnop").unwrap_err().to_string();
        assert!(err.contains("too weak"), "{err}");
        let err = validate_master_password("12345678901234").unwrap_err().to_string();
        assert!(err.contains("repeated") || err.contains("too weak"), "{err}");
    }

    #[test]
    fn rejects_known_weak_and_repeats() {
        assert!(validate_master_password("Password123!")
            .err()
            .is_some()); // 3 classes but known-ish; symbol+len passes classes -> check result below
        assert!(validate_master_password("aaaaAAAA1111").is_err());
        assert!(validate_master_password("password123").is_err());
    }
}
