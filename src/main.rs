use std::net::SocketAddr;

use axum::{
	routing::get,
	Router,
};
use tower_http::trace::TraceLayer;
use tracing::{info, Level};
use tracing_subscriber::EnvFilter;

mod config;
mod db;
mod error;
mod models;
mod routes;
mod usage;
mod util;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
	dotenvy::dotenv().ok();
	// Set default filter if RUST_LOG not provided
	let filter = std::env::var("RUST_LOG")
		.map(|_| EnvFilter::from_default_env())
		.unwrap_or_else(|_| EnvFilter::new("ai_proxy=info"));
	tracing_subscriber::fmt()
		.with_env_filter(filter)
		.with_max_level(Level::INFO)
		.init();

	let cfg = config::AppConfig::from_env()?;
	let db = db::init_pool(&cfg.database_url).await?;
	db::bootstrap_schema(&db).await?;
	let price_cache = db::load_price_cache(&db).await?;

	let app = Router::new()
		// Health
		.route("/healthz", get(|| async { "ok" }))
		// Manage APIs (no auth as per requirement)
		.nest("/manage", routes::manage::router(db.clone()))
		// Proxy API (/v1/chat/completions)
		.nest("/v1", routes::proxy::router(db.clone(), cfg.openai_api_key.clone(), cfg.openai_base_url.clone(), price_cache.clone()))
		.layer(TraceLayer::new_for_http());

	let addr: SocketAddr = cfg.listen_addr.parse()?;
	info!("listening on {}", addr);
	axum::serve(tokio::net::TcpListener::bind(addr).await?, app).await?;
	Ok(())
}


