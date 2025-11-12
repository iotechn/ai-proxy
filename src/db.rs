use sea_orm::{ConnectOptions, Database, DatabaseConnection, Statement, ConnectionTrait};
use std::time::Duration;
use tracing::info;

pub async fn init_pool(database_url: &str) -> anyhow::Result<DatabaseConnection> {
	let mut opt = ConnectOptions::new(database_url.to_owned());
	opt.max_connections(20)
		.min_connections(5)
		.connect_timeout(Duration::from_secs(8))
		.acquire_timeout(Duration::from_secs(8))
		.sqlx_logging(false);
	let db = Database::connect(opt).await?;
	Ok(db)
}

pub async fn bootstrap_schema(db: &DatabaseConnection) -> anyhow::Result<()> {
	// core tables (execute separately; MySQL driver disallows multi statements by default)
	let stmts = [
		r#"
CREATE TABLE IF NOT EXISTS api_keys (
	id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,
	api_key VARCHAR(64) NOT NULL UNIQUE,
	balance_microcents BIGINT NOT NULL DEFAULT 0,
	disabled TINYINT(1) NOT NULL DEFAULT 0,
	created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
"#,
		r#"
CREATE TABLE IF NOT EXISTS recharges (
	id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,
	api_key_id BIGINT UNSIGNED NOT NULL,
	amount_microcents BIGINT NOT NULL,
	note VARCHAR(255) NULL,
	created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
	INDEX (api_key_id),
	FOREIGN KEY (api_key_id) REFERENCES api_keys(id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
"#,
		r#"
CREATE TABLE IF NOT EXISTS model_prices (
	id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,
	model_name VARCHAR(128) NOT NULL UNIQUE,
	input_price_per_1m DECIMAL(10, 6) NOT NULL COMMENT 'Price per 1M input tokens in USD',
	output_price_per_1m DECIMAL(10, 6) NOT NULL COMMENT 'Price per 1M output tokens in USD',
	created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
	updated_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP,
	INDEX (model_name)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
"#,
		r#"
-- template table for monthly usage logs
CREATE TABLE IF NOT EXISTS completion_usage_template (
	id BIGINT UNSIGNED NOT NULL AUTO_INCREMENT PRIMARY KEY,
	request_id CHAR(36) NOT NULL,
	api_key_id BIGINT UNSIGNED NOT NULL,
	model VARCHAR(64) NOT NULL,
	prompt_tokens INT NOT NULL DEFAULT 0,
	completion_tokens INT NOT NULL DEFAULT 0,
	total_tokens INT NOT NULL DEFAULT 0,
	cost_microcents BIGINT NOT NULL DEFAULT 0,
	status TINYINT(1) NOT NULL DEFAULT 1 COMMENT '1=success, 0=error',
	latency_ms INT NOT NULL DEFAULT 0,
	created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
	INDEX (api_key_id),
	INDEX (created_at),
	FOREIGN KEY (api_key_id) REFERENCES api_keys(id)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
"#,
	];
	for sql in stmts {
		db.execute(Statement::from_string(db.get_database_backend(), sql.to_string()))
			.await?;
	}
	info!("database schema ensured");
	Ok(())
}

pub async fn ensure_monthly_usage_table(
	db: &DatabaseConnection,
	month: &str,
) -> anyhow::Result<String> {
	let table_name = format!("completion_usage_{}", month);
	let sql = format!(
		"CREATE TABLE IF NOT EXISTS {} LIKE completion_usage_template;",
		table_name
	);
	db.execute(Statement::from_string(db.get_database_backend(), sql))
		.await?;
	Ok(table_name)
}

pub async fn load_price_cache(db: &DatabaseConnection) -> anyhow::Result<crate::usage::PriceCache> {
	use crate::usage::ModelPrice;
	use crate::models::model_price;
	use dashmap::DashMap;
	use sea_orm::EntityTrait;
	use std::sync::Arc;
	
	let prices = model_price::Entity::find().all(db).await?;
	let cache = DashMap::new();
	
	for p in prices {
		cache.insert(p.model_name.clone(), ModelPrice {
			input_price_per_1m: p.input_price_per_1m,
			output_price_per_1m: p.output_price_per_1m,
		});
	}
	
	info!("Loaded {} model prices into cache", cache.len());
	Ok(Arc::new(cache))
}


