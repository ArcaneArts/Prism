use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use prism_core::{PrismError, Result};
use rand::rngs::OsRng;

/// Persistent Ed25519 cryptographic identity for a Prism Worker.
#[derive(Clone)]
pub struct WorkerIdentity {
    signing_key: SigningKey,
    worker_id: String,
}

impl WorkerIdentity {
    pub fn generate() -> Self {
        let signing_key = SigningKey::generate(&mut OsRng);
        let worker_id = Self::derive_worker_id(signing_key.verifying_key().as_bytes());
        Self {
            signing_key,
            worker_id,
        }
    }

    pub fn from_secret_bytes(bytes: &[u8]) -> Result<Self> {
        let arr: [u8; 32] = bytes
            .try_into()
            .map_err(|_| PrismError::Crypto("invalid Ed25519 secret key length".into()))?;
        let signing_key = SigningKey::from_bytes(&arr);
        let worker_id = Self::derive_worker_id(signing_key.verifying_key().as_bytes());
        Ok(Self {
            signing_key,
            worker_id,
        })
    }

    pub fn derive_worker_id(public_key: &[u8; 32]) -> String {
        let hash = blake3::hash(public_key);
        format!("wk_{}", hex::encode(&hash.as_bytes()[..16]))
    }

    pub fn worker_id(&self) -> &str {
        &self.worker_id
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn secret_key_bytes(&self) -> [u8; 32] {
        self.signing_key.to_bytes()
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing_key.sign(message).to_bytes()
    }

    pub fn verify(&self, message: &[u8], signature_bytes: &[u8]) -> Result<()> {
        verify_with_public_key(&self.public_key_bytes(), message, signature_bytes)
    }
}

pub fn verify_with_public_key(
    public_key: &[u8; 32],
    message: &[u8],
    signature_bytes: &[u8],
) -> Result<()> {
    let vk = VerifyingKey::from_bytes(public_key)
        .map_err(|e| PrismError::Crypto(format!("invalid public key: {e}")))?;
    let sig_arr: [u8; 64] = signature_bytes
        .try_into()
        .map_err(|_| PrismError::Crypto("invalid signature length".into()))?;
    let sig = Signature::from_bytes(&sig_arr);
    vk.verify(message, &sig)
        .map_err(|_| PrismError::Unauthorized("invalid Ed25519 signature".into()))
}

#[cfg(test)]
mod tests {
    use super::WorkerIdentity;

    #[test]
    fn identity_roundtrip_and_signature() {
        let id = WorkerIdentity::generate();
        assert!(id.worker_id().starts_with("wk_"));
        let sig = id.sign(b"hello prism");
        id.verify(b"hello prism", &sig).unwrap();
        assert!(id.verify(b"tampered", &sig).is_err());

        let restored = WorkerIdentity::from_secret_bytes(&id.secret_key_bytes()).unwrap();
        assert_eq!(id.worker_id(), restored.worker_id());
    }
}
