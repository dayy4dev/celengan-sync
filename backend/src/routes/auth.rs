use axum::{extract::State, Json};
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
    Json(req): Json<DevLoginRequest>,
) -> Result<Json<AuthResponse>, AppError> {
    if !state.config.allow_dev_auth {
        return Err(AppError::Forbidden(
            "Dev authentication is disabled".to_string(),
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
