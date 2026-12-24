use aes_gcm::aead::{Aead, KeyInit, OsRng};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use argon2::{Algorithm, Argon2, Params, Version};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::{Result, VaultError};

pub const SALT_LEN: usize = 16;
pub const NONCE_LEN: usize = 12;
pub const KEY_LEN: usize = 32;
pub const VERIFIER_CONTEXT: &[u8] = b"daa-vault-v1-verifier";

/// Production Argon2id parameters (stored per-vault so they stay portable).
pub const DEFAULT_KDF_M: u32 = 65_536;
pub const DEFAULT_KDF_T: u32 = 3;
pub const DEFAULT_KDF_P: u32 = 4;

/// Lightweight params for unit tests only.
pub const TEST_KDF_M: u32 = 8_192;
pub const TEST_KDF_T: u32 = 1;
pub const TEST_KDF_P: u32 = 1;

#[derive(Clone)]
pub struct KdfParams {
    pub m_cost: u32,
    pub t_cost: u32,
    pub p_cost: u32,
}

impl Default for KdfParams {
    fn default() -> Self {
        Self {
            m_cost: DEFAULT_KDF_M,
            t_cost: DEFAULT_KDF_T,
            p_cost: DEFAULT_KDF_P,
        }
    }
}

impl KdfParams {
    pub fn test() -> Self {
        Self {
            m_cost: TEST_KDF_M,
            t_cost: TEST_KDF_T,
            p_cost: TEST_KDF_P,
        }
    }
}

#[derive(Zeroize, ZeroizeOnDrop)]
pub struct MasterSecrets {
    pub vault_key: [u8; KEY_LEN],
    pub verifier: [u8; KEY_LEN],
}

pub struct Crypto;

impl Crypto {
    pub fn random_salt() -> [u8; SALT_LEN] {
        let mut salt = [0u8; SALT_LEN];
        OsRng.fill_bytes(&mut salt);
        salt
    }

    pub fn derive_secrets(
        password: &str,
        salt: &[u8],
        params: &KdfParams,
    ) -> Result<MasterSecrets> {
        if salt.len() < 8 {
            return Err(VaultError::Crypto("salt too short".into()));
        }

        let argon_params = Params::new(params.m_cost, params.t_cost, params.p_cost, Some(KEY_LEN))
            .map_err(|e| VaultError::Crypto(format!("argon2 params: {e}")))?;
        let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, argon_params);

        let mut master_key = [0u8; KEY_LEN];
        argon
            .hash_password_into(password.as_bytes(), salt, &mut master_key)
            .map_err(|e| VaultError::Crypto(format!("argon2 derive: {e}")))?;

        let hk = Hkdf::<Sha256>::new(Some(salt), &master_key);
        let mut vault_key = [0u8; KEY_LEN];
        let mut auth_key = [0u8; KEY_LEN];
        hk.expand(b"daa/vault-key/v1", &mut vault_key)
            .map_err(|e| VaultError::Crypto(format!("hkdf vault: {e}")))?;
        hk.expand(b"daa/auth-key/v1", &mut auth_key)
            .map_err(|e| VaultError::Crypto(format!("hkdf auth: {e}")))?;

        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(&auth_key)
            .map_err(|e| VaultError::Crypto(format!("hmac init: {e}")))?;
        mac.update(VERIFIER_CONTEXT);
        let verifier_bytes = mac.finalize().into_bytes();
        let mut verifier = [0u8; KEY_LEN];
        verifier.copy_from_slice(&verifier_bytes);
        auth_key.zeroize();
        master_key.zeroize();

        Ok(MasterSecrets {
            vault_key,
            verifier,
        })
    }

    pub fn encrypt(key: &[u8; KEY_LEN], plaintext: &[u8]) -> Result<(Vec<u8>, [u8; NONCE_LEN])> {
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
        let mut nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| VaultError::Crypto(format!("encrypt: {e}")))?;
        Ok((ciphertext, nonce_bytes))
    }

    pub fn decrypt(
        key: &[u8; KEY_LEN],
        nonce: &[u8],
        ciphertext: &[u8],
    ) -> Result<Vec<u8>> {
        if nonce.len() != NONCE_LEN {
            return Err(VaultError::Crypto("bad nonce length".into()));
        }
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
        let nonce = Nonce::from_slice(nonce);
        cipher
            .decrypt(nonce, ciphertext)
            .map_err(|_| VaultError::Crypto("decrypt failed".into()))
    }

    pub fn verify(master: &MasterSecrets, stored_verifier: &[u8]) -> bool {
        if stored_verifier.len() != KEY_LEN {
            return false;
        }
        bool::from(master.verifier.ct_eq(stored_verifier))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derive_encrypt_decrypt_roundtrip() {
        let salt = Crypto::random_salt();
        let secrets = Crypto::derive_secrets("correct horse", &salt, &KdfParams::test()).unwrap();
        let (ct, nonce) = Crypto::encrypt(&secrets.vault_key, b"hello vault").unwrap();
        let pt = Crypto::decrypt(&secrets.vault_key, &nonce, &ct).unwrap();
        assert_eq!(pt, b"hello vault");
        assert!(Crypto::verify(&secrets, &secrets.verifier));
    }

    #[test]
    fn wrong_password_has_different_verifier() {
        let salt = Crypto::random_salt();
        let a = Crypto::derive_secrets("pw-a", &salt, &KdfParams::test()).unwrap();
        let b = Crypto::derive_secrets("pw-b", &salt, &KdfParams::test()).unwrap();
        assert!(!Crypto::verify(&b, &a.verifier));
    }

    #[test]
    fn wrong_key_cannot_decrypt() {
        let salt = Crypto::random_salt();
        let a = Crypto::derive_secrets("pw-a", &salt, &KdfParams::test()).unwrap();
        let b = Crypto::derive_secrets("pw-b", &salt, &KdfParams::test()).unwrap();
        let (ct, nonce) = Crypto::encrypt(&a.vault_key, b"secret").unwrap();
        assert!(Crypto::decrypt(&b.vault_key, &nonce, &ct).is_err());
    }

    #[test]
    fn verify_rejects_wrong_length_and_tampered_verifier() {
        let salt = Crypto::random_salt();
        let secrets = Crypto::derive_secrets("pw", &salt, &KdfParams::test()).unwrap();
        // short / long input must be rejected without panicking
        assert!(!Crypto::verify(&secrets, &[0u8; 4]));
        assert!(!Crypto::verify(&secrets, &[0u8; KEY_LEN + 4]));
        // same length but one byte flipped -> constant-time compare rejects
        let mut tampered = secrets.verifier;
        tampered[0] ^= 0x01;
        assert!(!Crypto::verify(&secrets, &tampered));
        // exact verifier still accepted
        assert!(Crypto::verify(&secrets, &secrets.verifier));
    }
}
