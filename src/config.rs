use anyhow::Context;

#[derive(Clone)]
pub struct AppConfig {
	pub listen_addr: String,
	pub database_url: String,
	pub openai_api_key: String,
	pub openai_base_url: String,
}

impl AppConfig {
	pub fn from_env() -> anyhow::Result<Self> {
		let listen_addr = std::env::var("LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());
		let database_url = std::env::var("DATABASE_URL").context("DATABASE_URL is required")?;
		let openai_api_key = std::env::var("OPENAI_API_KEY").context("OPENAI_API_KEY is required")?;
		let openai_base_url = std::env::var("OPENAI_BASE_URL").unwrap_or_else(|_| "https://api.openai.com".to_string());
		Ok(Self {
			listen_addr,
			database_url,
			openai_api_key,
			openai_base_url,
		})
	}
}


