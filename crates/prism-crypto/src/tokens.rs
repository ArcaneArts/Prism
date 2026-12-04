use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use chrono::Utc;
use hmac::{Hmac, Mac};
use prism_core::{PrismError, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::identity::WorkerIdentity;

type HmacSha256 = Hmac<Sha256>;

const JWT_HEADER_JSON: &str = r#"{"alg":"EdDSA","typ":"JWT"}"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessTokenClaims {
    pub sub: Uuid,
    pub iss: String,
    pub sid: Uuid,
    pub is_admin: bool,
    pub is_owner: bool,
    pub iat: i64,
    pub exp: i64,
}

pub fn sign_access_jwt(
    identity: &WorkerIdentity,
    user_id: Uuid,
    session_id: Uuid,
    is_admin: bool,
    is_owner: bool,
    ttl_secs: i64,
) -> Result<String> {
    let now = Utc::now().timestamp();
    let claims = AccessTokenClaims {
        sub: user_id,
        iss: identity.worker_id().to_string(),
        sid: session_id,
        is_admin,
        is_owner,
        iat: now,
        exp: now + ttl_secs,
    };

    let header_b64 = URL_SAFE_NO_PAD.encode(JWT_HEADER_JSON.as_bytes());
    let claims_json = serde_json::to_vec(&claims)
        .map_err(|e| PrismError::Crypto(format!("failed to serialize JWT claims: {e}")))?;
    let claims_b64 = URL_SAFE_NO_PAD.encode(&claims_json);
    let signing_input = format!("{header_b64}.{claims_b64}");
    let sig = identity.sign(signing_input.as_bytes());
    let sig_b64 = URL_SAFE_NO_PAD.encode(sig);

    Ok(format!("{signing_input}.{sig_b64}"))
}

pub fn verify_access_jwt(identity: &WorkerIdentity, token: &str) -> Result<AccessTokenClaims> {
    let mut parts = token.split('.');
    let header_b64 = parts
        .next()
        .ok_or_else(|| PrismError::Unauthorized("malformed token".into()))?;
    let claims_b64 = parts
        .next()
        .ok_or_else(|| PrismError::Unauthorized("malformed token".into()))?;
    let sig_b64 = parts
        .next()
        .ok_or_else(|| PrismError::Unauthorized("malformed token".into()))?;
    if parts.next().is_some() {
        return Err(PrismError::Unauthorized("malformed token".into()));
    }

    let signing_input = format!("{header_b64}.{claims_b64}");
    let sig = URL_SAFE_NO_PAD
        .decode(sig_b64)
        .map_err(|_| PrismError::Unauthorized("invalid token signature encoding".into()))?;
    identity.verify(signing_input.as_bytes(), &sig)?;

    let claims_bytes = URL_SAFE_NO_PAD
        .decode(claims_b64)
        .map_err(|_| PrismError::Unauthorized("invalid token payload encoding".into()))?;
    let claims: AccessTokenClaims = serde_json::from_slice(&claims_bytes)
        .map_err(|_| PrismError::Unauthorized("invalid token payload".into()))?;

    if claims.iss != identity.worker_id() {
        return Err(PrismError::Unauthorized("token issuer mismatch".into()));
    }
    if claims.exp < Utc::now().timestamp() {
        return Err(PrismError::Unauthorized("token expired".into()));
    }
    Ok(claims)
}

/// Generates a 256-bit cryptographically random opaque token encoded as URL-safe base64.
pub fn generate_opaque_token() -> String {
    let mut raw = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut raw);
    URL_SAFE_NO_PAD.encode(raw)
}

/// Computes BLAKE3 digest of an opaque token for database storage.
pub fn hash_token(token: &str) -> Vec<u8> {
    blake3::hash(token.as_bytes()).as_bytes().to_vec()
}

#[derive(Debug, Clone)]
pub struct RelayLinkageMaterial {
    pub key_id: String,
    pub linkage_key: String,
    pub key_hash: Vec<u8>,
}

/// Generates a device-bound Relay Linkage Key whose `SHA-256` `key_hash` is published to `prism-relay`.
pub fn generate_relay_linkage_key() -> RelayLinkageMaterial {
    let mut id_bytes = [0u8; 8];
    rand::rngs::OsRng.fill_bytes(&mut id_bytes);
    let key_id = format!("rlk_{}", hex::encode(id_bytes));
    let linkage_key = generate_opaque_token();
    let key_hash = Sha256::digest(linkage_key.as_bytes()).to_vec();
    RelayLinkageMaterial {
        key_id,
        linkage_key,
        key_hash,
    }
}

/// Client-side proof: `HMAC-SHA256(SHA-256(linkage_key), challenge_nonce)`.
/// Using `SHA-256(linkage_key)` as the HMAC key allows `prism-relay` to verify the proof
/// holding only the synced `key_hash` without ever seeing the raw `linkage_key`, and stays
/// 100% natively compatible with browser WebCrypto (`crypto.subtle`)!
pub fn sign_relay_challenge(linkage_key: &str, challenge_nonce: &[u8]) -> [u8; 32] {
    let derived_key = Sha256::digest(linkage_key.as_bytes());
    let mut mac = HmacSha256::new_from_slice(&derived_key).expect("HMAC accepts 32-byte key");
    mac.update(challenge_nonce);
    mac.finalize().into_bytes().into()
}

pub fn verify_relay_challenge(
    stored_key_hash: &[u8],
    challenge_nonce: &[u8],
    proof: &[u8],
) -> bool {
    if proof.len() != 32 || stored_key_hash.len() != 32 {
        return false;
    }
    let Ok(mut mac) = HmacSha256::new_from_slice(stored_key_hash) else {
        return false;
    };
    mac.update(challenge_nonce);
    let expected = mac.finalize().into_bytes();
    expected.as_slice().ct_eq(proof).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::WorkerIdentity;

    #[test]
    fn jwt_sign_and_verify_roundtrip() {
        let id = WorkerIdentity::generate();
        let uid = prism_core::new_id();
        let sid = prism_core::new_id();
        let jwt = sign_access_jwt(&id, uid, sid, true, true, 900).unwrap();
        let claims = verify_access_jwt(&id, &jwt).unwrap();
        assert_eq!(claims.sub, uid);
        assert_eq!(claims.sid, sid);
        assert!(claims.is_admin);

        let expired = sign_access_jwt(&id, uid, sid, false, false, -10).unwrap();
        assert!(verify_access_jwt(&id, &expired).is_err());
    }

    #[test]
    fn relay_linkage_challenge_verification() {
        let mat = generate_relay_linkage_key();
        let nonce = b"random-relay-nonce-1234";
        let proof = sign_relay_challenge(&mat.linkage_key, nonce);
        assert!(verify_relay_challenge(&mat.key_hash, nonce, &proof));
        assert!(!verify_relay_challenge(
            &mat.key_hash,
            b"wrong-nonce",
            &proof
        ));
    }
}
