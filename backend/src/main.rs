use std::net::SocketAddr;

use backend::{build_router, config::AppConfig, state::AppState};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() {
    dotenvy::from_filename(".env.local").ok();
    dotenvy::dotenv().ok();

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "backend=debug,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = AppConfig::from_env().expect("Invalid configuration");

    // Run schema migrations on Neon's direct (unpooled) URL to avoid PgBouncer prepared-statement conflicts.
    let migration_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect(&config.database_url_unpooled)
        .await
        .expect("Failed to connect to PostgreSQL for migrations");

    sqlx::migrate!("./migrations")
        .run(&migration_pool)
        .await
        .expect("Failed to run database migrations");
    migration_pool.close().await;

    let pool = PgPoolOptions::new()
        .max_connections(10)
        .connect(&config.database_url)
        .await
        .expect("Failed to connect to pooled PostgreSQL");

    let addr = SocketAddr::from(([0, 0, 0, 0], config.port));
    let state = AppState::new(pool, config);
    let app = build_router(state);

    tracing::info!(%addr, "listening");
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind TCP listener");
    axum::serve(listener, app).await.expect("Server error");
}
