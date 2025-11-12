use dashmap::DashMap;
use rust_decimal::Decimal;
use num_traits::ToPrimitive;
use std::sync::Arc;

#[derive(Clone)]
pub struct Usage {
	pub request_id: String,
	pub api_key_id: u64,
	pub model: String,
	pub prompt_tokens: i32,
	pub completion_tokens: i32,
	pub total_tokens: i32,
	pub cost_microcents: i64,
	pub status: bool, // true = success, false = error
	pub latency_ms: i32,
}

#[derive(Clone, Debug)]
pub struct ModelPrice {
	// Price per 1M tokens in USD
	pub input_price_per_1m: Decimal,
	pub output_price_per_1m: Decimal,
}

pub type PriceCache = Arc<DashMap<String, ModelPrice>>;

/// Compute cost in microcents (1 cent = 10000 microcents)
/// Prices are stored per 1M tokens in USD
/// Formula: (tokens / 1_000_000) * price_usd * 10000 * 100 = microcents
/// Simplified: (tokens * price_usd * 1000000) / 1000000 = tokens * price_usd
/// But we need microcents: tokens * price_usd * 10000 * 100 = tokens * price_usd * 1_000_000
pub fn compute_cost_microcents(
	cache: &PriceCache,
	model: &str,
	prompt_tokens: i32,
	completion_tokens: i32,
) -> i64 {
	// Try exact match first, then try prefix matching
	let price = cache.get(model)
		.map(|entry| entry.value().clone())
		.or_else(|| {
			// Try to find a model that matches as prefix (e.g., "gpt-4o" matches "gpt-4o-mini")
			cache.iter()
				.find(|entry| model.to_lowercase().contains(&entry.key().to_lowercase()))
				.map(|entry| entry.value().clone())
		})
		.or_else(|| {
			// Try reverse: check if any cache key is contained in model name
			cache.iter()
				.find(|entry| entry.key().to_lowercase().contains(&model.to_lowercase()))
				.map(|entry| entry.value().clone())
		})
		.unwrap_or_else(|| {
			tracing::warn!("No price found for model '{}', using default", model);
			// Default: $0.01 per 1M tokens (very cheap fallback)
			ModelPrice {
				input_price_per_1m: Decimal::new(1, 2),  // 0.01
				output_price_per_1m: Decimal::new(1, 2), // 0.01
			}
		});

	// Calculate cost in microcents:
	// Price is per 1M tokens in USD (e.g., 1.250 means $1.250 per 1M tokens)
	// 1 USD = 1,000,000 microcents
	// Formula: (tokens / 1_000_000) * price_per_1m_usd * 1_000_000 microcents
	// Simplified: tokens * price_per_1m_usd (in microcents after conversion)
	
	let one_million = Decimal::from(1_000_000);
	let microcents_per_dollar = Decimal::from(1_000_000); // 1 USD = 1,000,000 microcents
	
	let prompt_cost = Decimal::from(prompt_tokens as i64)
		* price.input_price_per_1m
		* microcents_per_dollar
		/ one_million;
	
	let completion_cost = Decimal::from(completion_tokens as i64)
		* price.output_price_per_1m
		* microcents_per_dollar
		/ one_million;
	
	let total = prompt_cost + completion_cost;
	
	// Round to nearest microcent and convert to i64
	let rounded = total.round();
	rounded.to_i64().unwrap_or(0)
}
