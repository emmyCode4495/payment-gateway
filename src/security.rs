//! All cryptography lives here so it can be reviewed in one place.

use aes_gcm::{aead::Aead, Aes256Gcm, KeyInit, Nonce};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use chrono::{Duration, Utc};
use hmac::{Hmac, Mac};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use rand::{rngs::OsRng, Rng, RngCore};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::{AppError, AppResult};

pub const ACCESS_TTL_SECS: i64 = 15 * 60;

fn internal<E: std::fmt::Display>(e: E) -> AppError {
    AppError::Internal(e.to_string())
}

/// Slow hash for low-entropy secrets (passwords, PINs). Runs off the async threads.
pub async fn hash_secret(secret: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(secret.as_bytes(), &SaltString::generate(&mut OsRng))
            .map(|h| h.to_string())
            .map_err(internal)
    })
    .await
    .map_err(internal)?
}

pub async fn verify_secret(secret: String, hash: String) -> AppResult<bool> {
    tokio::task::spawn_blocking(move || {
        let parsed = PasswordHash::new(&hash).map_err(internal)?;
        Ok(Argon2::default().verify_password(secret.as_bytes(), &parsed).is_ok())
    })
    .await
    .map_err(internal)?
}

/// Fast hash, only for high-entropy random tokens.
pub fn sha256_hex(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// Keyed hash for guessable values (6-digit codes, ID numbers).
pub fn keyed_hash(key: &str, input: &str) -> String {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key.as_bytes()).expect("any key length");
    mac.update(input.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

pub fn random_otp() -> String {
    format!("{:06}", OsRng.gen_range(0..1_000_000))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub sub: Uuid,
    pub sid: Uuid,
    /// "access" or "2fa": a half-finished login must never work as a full one.
    pub typ: String,
    pub exp: i64,
}

pub fn sign_jwt(secret: &str, sub: Uuid, sid: Uuid, typ: &str, ttl_secs: i64) -> AppResult<String> {
    let claims = Claims {
        sub,
        sid,
        typ: typ.into(),
        exp: (Utc::now() + Duration::seconds(ttl_secs)).timestamp(),
    };
    encode(&Header::default(), &claims, &EncodingKey::from_secret(secret.as_bytes())).map_err(internal)
}

pub fn read_jwt(secret: &str, token: &str, typ: &str) -> AppResult<Claims> {
    let data = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &Validation::default(),
    )
    .map_err(|_| AppError::Unauthorized)?;
    if data.claims.typ != typ {
        return Err(AppError::Unauthorized);
    }
    Ok(data.claims)
}

fn cipher(key: &str) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(&Sha256::digest(key.as_bytes())).expect("32 bytes")
}

pub fn encrypt(key: &str, plain: &[u8]) -> AppResult<String> {
    let mut nonce = [0u8; 12];
    OsRng.fill_bytes(&mut nonce);
    let sealed = cipher(key)
        .encrypt(Nonce::from_slice(&nonce), plain)
        .map_err(internal)?;
    Ok(hex::encode([nonce.as_slice(), &sealed].concat()))
}

pub fn decrypt(key: &str, stored: &str) -> AppResult<Vec<u8>> {
    let raw = hex::decode(stored).map_err(internal)?;
    if raw.len() < 12 {
        return Err(AppError::Internal("Bad ciphertext".into()));
    }
    let (nonce, sealed) = raw.split_at(12);
    cipher(key)
        .decrypt(Nonce::from_slice(nonce), sealed)
        .map_err(internal)
}

/// RFC 6238 code for one 30-second step (what Google Authenticator shows).
fn totp_at(secret: &[u8], step: i64) -> String {
    let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(secret).expect("any key length");
    mac.update(&(step as u64).to_be_bytes());
    let h = mac.finalize().into_bytes();
    let o = (h[19] & 0x0f) as usize;
    let n = u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff;
    format!("{:06}", n % 1_000_000)
}

/// Returns the matching step, allowing one step of clock drift either way.
pub fn totp_match(secret: &[u8], code: &str) -> Option<i64> {
    let now = Utc::now().timestamp() / 30;
    (now - 1..=now + 1).find(|s| totp_at(secret, *s) == code)
}

pub fn validate_password(p: &str) -> AppResult<()> {
    let ok = (8..=128).contains(&p.chars().count())
        && p.chars().any(|c| c.is_alphabetic())
        && p.chars().any(|c| c.is_numeric());
    if ok {
        Ok(())
    } else {
        Err(AppError::Validation(
            "Password must be 8-128 characters with at least one letter and one number".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_matches_rfc_6238_vector() {
        // Time 59s is step 1; the RFC's 8-digit answer is 94287082.
        assert_eq!(totp_at(b"12345678901234567890", 1), "287082");
    }
}
