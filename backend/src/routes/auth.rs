use axum::{
    extract::State,
    http::HeaderMap,
    Json,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    auth::{issue_jwt, AuthUser},
    error::AppError,
    state::AppState,
};

#[derive(Deserialize)]
pub struct DevLoginRequest {
    pub email: String,
}

#[derive(Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user_id: Uuid,
    pub email: String,
}

#[derive(Serialize)]
pub struct MeResponse {
    pub user_id: Uuid,
    pub email: Option<String>,
}

pub async fn dev_login(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(req): Json<DevLoginRequest>,
) -> Result<Json<AuthResponse>, AppError> {
    if !state.config.allow_dev_auth {
        return Err(AppError::Forbidden(
            "Dev authentication is disabled".to_string(),
        ));
    }

    // A public port must not mint tokens for anyone who knows an allowlisted email.
    let expected = state.config.dev_auth_secret.as_deref().unwrap_or_default();
    let provided = headers
        .get("x-dev-auth")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if expected.is_empty() || !constant_time_eq(expected.as_bytes(), provided.as_bytes()) {
        return Err(AppError::Forbidden(
            "Dev authentication requires a valid x-dev-auth header".to_string(),
        ));
    }

    let email = req.email.trim().to_lowercase();
    if email.is_empty() || !email.contains('@') {
        return Err(AppError::BadRequest("Valid email is required".to_string()));
    }

    if !state.config.dev_auth_emails.is_empty() && !state.config.dev_auth_emails.contains(&email) {
        return Err(AppError::Forbidden(
            "Dev authentication is not allowed for this email".to_string(),
        ));
    }

    let existing_id: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
            .bind(&email)
            .fetch_optional(&state.pool)
            .await?;

    let user_id = match existing_id {
        Some(id) => id,
        None => {
            let new_id = Uuid::now_v7();
            sqlx::query("INSERT INTO users (id, email) VALUES ($1, $2)")
                .bind(new_id)
                .bind(&email)
                .execute(&state.pool)
                .await?;
            new_id
        }
    };

    let secret = state
        .config
        .jwt_secret
        .as_deref()
        .ok_or_else(|| AppError::Forbidden("Dev authentication is disabled".to_string()))?;

    let token = issue_jwt(user_id, &email, secret, 24 * 7)?;
    Ok(Json(AuthResponse {
        token,
        user_id,
        email,
    }))
}

pub async fn me(user: AuthUser) -> Json<MeResponse> {
    Json(MeResponse {
        user_id: user.id,
        email: user.email,
    })
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
