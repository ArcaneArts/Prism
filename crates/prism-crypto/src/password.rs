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
    let salt = SaltString::generate(&mut OsRng);
    let argon2 = Argon2::default();
    argon2
        .hash_password(password.as_bytes(), &salt)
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
    }
}
