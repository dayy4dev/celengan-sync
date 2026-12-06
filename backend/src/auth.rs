use axum::{
    extract::{FromRequestParts, Query},
    http::{header::AUTHORIZATION, request::Parts},
};
use chrono::{Duration, Utc};
use jsonwebtoken::{
    decode, decode_header, encode, jwk::JwkSet, Algorithm, DecodingKey, EncodingKey, Header,
    Validation,
};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;
use uuid::Uuid;

use crate::{error::AppError, state::AppState};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub email: Option<String>,
    pub exp: usize,
}

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: Uuid,
    pub email: Option<String>,
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

pub struct JwksVerifier {
    jwks_url: String,
    issuer: Option<String>,
    client: reqwest::Client,
    cache: RwLock<Option<JwkSet>>,
}

impl JwksVerifier {
    pub fn new(jwks_url: String, issuer: Option<String>) -> Self {
        Self {
            jwks_url,
            issuer,
            client: reqwest::Client::new(),
            cache: RwLock::new(None),
        }
    }

    pub async fn verify(&self, token: &str) -> Result<AuthUser, AppError> {
        let header = decode_header(token).map_err(|_| AppError::Unauthorized)?;
        let kid = header.kid.as_deref();

        if let Some(user) = self.try_verify_cached(token, header.alg, kid).await? {
            return Ok(user);
        }

        // Refresh JWKS once on cache miss or key rotation.
        self.refresh_jwks().await?;
        self.try_verify_cached(token, header.alg, kid)
            .await?
            .ok_or(AppError::Unauthorized)
    }

    async fn try_verify_cached(
        &self,
        token: &str,
        alg: Algorithm,
        kid: Option<&str>,
    ) -> Result<Option<AuthUser>, AppError> {
        let guard = self.cache.read().await;
        let Some(jwks) = guard.as_ref() else {
            return Ok(None);
        };

        let jwk = match kid {
            Some(k) => jwks.find(k),
            None => jwks.keys.first(),
        };

        let Some(jwk) = jwk else {
            return Ok(None);
        };

        let key = DecodingKey::from_jwk(jwk).map_err(|_| AppError::Unauthorized)?;
        let mut validation = Validation::new(alg);
        validation.validate_exp = true;
        validation.validate_aud = false;
        if let Some(iss) = &self.issuer {
            validation.set_issuer(&[iss]);
        }

        let decoded = decode::<Claims>(token, &key, &validation).map_err(|_| AppError::Unauthorized)?;
        let id = parse_or_derive_user_uuid(&decoded.claims.sub);

        Ok(Some(AuthUser {
            id,
            email: decoded.claims.email,
        }))
    }

    async fn refresh_jwks(&self) -> Result<(), AppError> {
        let jwks: JwkSet = self
            .client
            .get(&self.jwks_url)
            .send()
            .await
            .map_err(|err| AppError::Internal(format!("JWKS fetch failed: {err}")))?
            .error_for_status()
            .map_err(|err| AppError::Internal(format!("JWKS HTTP error: {err}")))?
            .json()
            .await
            .map_err(|err| AppError::Internal(format!("Invalid JWKS payload: {err}")))?;

        let mut guard = self.cache.write().await;
        *guard = Some(jwks);
        Ok(())
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let bearer = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);

        // Browser EventSource cannot set Authorization headers, so allow ?token= on SSE.
        let token = match bearer {
            Some(t) => t,
            None => Query::<TokenQuery>::from_request_parts(parts, state)
                .await
                .ok()
                .and_then(|q| q.token.clone())
                .filter(|s| !s.is_empty())
                .ok_or(AppError::Unauthorized)?,
        };

        let user = if let Some(jwks) = &state.jwks_verifier {
            match jwks.verify(&token).await {
                Ok(user) => Some(user),
                Err(_) => None,
            }
        } else {
            None
        };

        let user = match user {
            Some(user) => user,
            None => match &state.config.jwt_secret {
                Some(secret) => verify_jwt(&token, secret)?,
                None => return Err(AppError::Unauthorized),
            },
        };

        // Neon subjects and dev-login both map to one row per email, so a user keeps the same
        // data across sign-in methods instead of getting a second identity.
        if let Some(email) = user.email.as_deref() {
            let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = lower($1)")
                .bind(email)
                .fetch_optional(&state.pool)
                .await
                .unwrap_or(None);
            if let Some(id) = existing {
                return Ok(AuthUser {
                    id,
                    email: user.email,
                });
            }
        }

        Ok(user)
    }
}

pub fn parse_or_derive_user_uuid(sub: &str) -> Uuid {
    Uuid::parse_str(sub).unwrap_or_else(|_| Uuid::new_v5(&Uuid::NAMESPACE_URL, sub.as_bytes()))
}

pub fn verify_jwt(token: &str, secret: &str) -> Result<AuthUser, AppError> {
    let mut validation = Validation::new(Algorithm::HS256);
    validation.validate_exp = true;

    let decoded = decode::<Claims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )
    .map_err(|_| AppError::Unauthorized)?;

    Ok(AuthUser {
        id: parse_or_derive_user_uuid(&decoded.claims.sub),
        email: decoded.claims.email,
    })
}

pub fn issue_jwt(
    user_id: Uuid,
    email: &str,
    secret: &str,
    ttl_hours: i64,
) -> Result<String, AppError> {
    let exp = (Utc::now() + Duration::hours(ttl_hours)).timestamp() as usize;
    let claims = Claims {
        sub: user_id.to_string(),
        email: Some(email.to_string()),
        exp,
    };

    encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .map_err(|err| AppError::Internal(format!("Failed to sign JWT: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jwt_round_trip_validates_subject_and_email() {
        let secret = "super-secret-testing-key-12345";
        let uid = Uuid::new_v4();
        let token = issue_jwt(uid, "penabung@example.com", secret, 24).unwrap();
        let verified = verify_jwt(&token, secret).unwrap();

        assert_eq!(verified.id, uid);
        assert_eq!(verified.email.as_deref(), Some("penabung@example.com"));
    }

    #[test]
    fn jwt_with_wrong_secret_is_rejected() {
        let uid = Uuid::new_v4();
        let token = issue_jwt(uid, "penabung@example.com", "secret-a-1234567890", 24).unwrap();
        assert!(verify_jwt(&token, "secret-b-1234567890").is_err());
    }
}
