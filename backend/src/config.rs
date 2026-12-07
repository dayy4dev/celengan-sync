use std::env;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub database_url: String,
    pub database_url_unpooled: String,
    pub jwt_secret: Option<String>,
    pub neon_auth_base_url: Option<String>,
    pub neon_auth_jwks_url: Option<String>,
    pub port: u16,
    pub cors_origin: String,
    pub allow_dev_auth: bool,
    /// Required header value for dev-login, so a public deployment cannot mint tokens.
    pub dev_auth_secret: Option<String>,
    // When non-empty, dev-login is limited to these emails so a public deployment cannot mint tokens for real accounts.
    pub dev_auth_emails: Vec<String>,
}

impl AppConfig {
    pub fn from_env() -> Result<Self, String> {
        let database_url = env::var("DATABASE_URL")
            .map_err(|_| "DATABASE_URL environment variable is required".to_string())?;
        // Neon best practice: use direct connection for migrations/LISTEN, pooled for app traffic.
        let database_url_unpooled = env::var("DATABASE_URL_UNPOOLED")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| database_url.clone());

        let neon_auth_base_url = env::var("NEON_AUTH_BASE_URL")
            .ok()
            .filter(|v| !v.trim().is_empty());
        let neon_auth_jwks_url = env::var("NEON_AUTH_JWKS_URL")
            .ok()
            .filter(|v| !v.trim().is_empty());

        let jwt_secret = env::var("JWT_SECRET")
            .ok()
            .filter(|v| !v.trim().is_empty());

        let allow_dev_auth = env::var("ALLOW_DEV_AUTH")
            .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
            .unwrap_or(false);

        let dev_auth_secret = env::var("DEV_AUTH_SECRET")
            .ok()
            .filter(|v| !v.trim().is_empty());

        if let Some(secret) = &jwt_secret {
            if secret.len() < 16 {
                return Err("JWT_SECRET must be at least 16 characters".to_string());
            }
        } else if neon_auth_jwks_url.is_none() {
            return Err(
                "Either NEON_AUTH_JWKS_URL or JWT_SECRET environment variable is required"
                    .to_string(),
            );
        }

        if allow_dev_auth && jwt_secret.is_none() {
            return Err("JWT_SECRET is required when ALLOW_DEV_AUTH is enabled".to_string());
        }
        if allow_dev_auth && dev_auth_secret.is_none() {
            return Err("DEV_AUTH_SECRET is required when ALLOW_DEV_AUTH is enabled".to_string());
        }

        let port = env::var("PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(8080);

        let cors_origin =
            env::var("CORS_ORIGIN").unwrap_or_else(|_| "http://localhost:5173".to_string());

        let dev_auth_emails = env::var("DEV_AUTH_EMAILS")
            .unwrap_or_default()
            .split(',')
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        Ok(Self {
            database_url,
            database_url_unpooled,
            jwt_secret,
            neon_auth_base_url,
            neon_auth_jwks_url,
            port,
            cors_origin,
            allow_dev_auth,
            dev_auth_secret,
            dev_auth_emails,
        })
    }
}
