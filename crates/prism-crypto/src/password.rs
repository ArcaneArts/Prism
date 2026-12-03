use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use prism_core::{PrismError, Result};
use rand::rngs::OsRng;

pub fn hash_password(password: &str) -> Result<String> {
    if password.len() < 6 {
        return Err(PrismError::BadRequest(
            "password must be at least 6 characters".into(),
        ));
    }
    hash_secret(password)
}

/// Argon2id PHC hash of any secret, without the account-password length policy (profile PINs
/// are validated as 4–8 digits by their own endpoint). Verify with [`verify_password`].
pub fn hash_secret(secret: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(secret.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| PrismError::Crypto(format!("password hashing failed: {e}")))
}

pub fn verify_password(password: &str, phc_hash: &str) -> Result<bool> {
    let parsed = PasswordHash::new(phc_hash)
        .map_err(|e| PrismError::Crypto(format!("invalid password hash format: {e}")))?;
    Ok(Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok())
}

#[cfg(test)]
mod tests {
    use super::{hash_password, verify_password};

    #[test]
    fn password_hash_and_verify() {
        let hash = hash_password("prism-secret-pw").unwrap();
        assert!(verify_password("prism-secret-pw", &hash).unwrap());
        assert!(!verify_password("wrong-password", &hash).unwrap());
        let pin = super::hash_secret("4321").unwrap();
        assert!(verify_password("4321", &pin).unwrap() && !verify_password("4322", &pin).unwrap());
        assert!(hash_password("4321").is_err());
    }
}
