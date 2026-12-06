use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use sqlx::PgPool;
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{auth::JwksVerifier, config::AppConfig};

const USER_CHANNEL_CAPACITY: usize = 64;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub config: AppConfig,
    pub jwks_verifier: Option<Arc<JwksVerifier>>,
    // Per-user broadcast channels wake connected devices for <10s sync without polling.
    sync_channels: Arc<RwLock<HashMap<Uuid, broadcast::Sender<i64>>>>,
}

impl AppState {
    pub fn new(pool: PgPool, config: AppConfig) -> Self {
        let jwks_verifier = config.neon_auth_jwks_url.as_ref().map(|jwks_url| {
            let issuer = config
                .neon_auth_base_url
                .as_deref()
                .and_then(extract_origin);
            Arc::new(JwksVerifier::new(jwks_url.clone(), issuer))
        });

        Self {
            pool,
            config,
            jwks_verifier,
            sync_channels: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn subscribe_user(&self, user_id: Uuid) -> broadcast::Receiver<i64> {
        {
            let guard = self.sync_channels.read().expect("sync_channels poisoned");
            if let Some(tx) = guard.get(&user_id) {
                return tx.subscribe();
            }
        }

        let mut guard = self.sync_channels.write().expect("sync_channels poisoned");
        let tx = guard
            .entry(user_id)
            .or_insert_with(|| broadcast::channel(USER_CHANNEL_CAPACITY).0);
        tx.subscribe()
    }

    pub fn notify_user(&self, user_id: Uuid, latest_seq: i64) {
        let guard = self.sync_channels.read().expect("sync_channels poisoned");
        if let Some(tx) = guard.get(&user_id) {
            let _ = tx.send(latest_seq);
        }
    }
}

fn extract_origin(raw_url: &str) -> Option<String> {
    let parsed = reqwest::Url::parse(raw_url).ok()?;
    let host = parsed.host_str()?;
    match parsed.port() {
        Some(port) => Some(format!("{}://{host}:{port}", parsed.scheme())),
        None => Some(format!("{}://{host}", parsed.scheme())),
    }
}
