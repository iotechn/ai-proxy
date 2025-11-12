use std::{sync::Arc, time::Instant};

use axum::{body::Body, extract::State, http::{HeaderMap, HeaderValue}, response::Response, routing::post, Router};
use bytes::Bytes;
use futures::{StreamExt, TryStreamExt};
use async_stream::try_stream;
use axum::BoxError;
use parking_lot::Mutex;
use reqwest::Client;
use sea_orm::{ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, Statement, TransactionTrait, Set, ActiveModelTrait, ConnectionTrait};
use serde_json::{json, Value};
use tracing::{error, warn, debug};
use uuid::Uuid;

use crate::{error::{ApiError, ApiResult}, models, usage::{compute_cost_microcents, Usage, PriceCache}, util, db};

#[derive(Clone)]
pub struct ProxyState {
	pub db: DatabaseConnection,
	pub http: Client,
	pub openai_api_key: String,
	pub openai_base_url: String,
	pub price_cache: PriceCache,
}

pub fn router(db: DatabaseConnection, openai_api_key: String, openai_base_url: String, price_cache: PriceCache) -> Router {
	let client = Client::builder()
		.user_agent("ai-proxy/0.1")
		.build()
		.unwrap();
	let state = ProxyState { db, http: client, openai_api_key, openai_base_url, price_cache };
	Router::new().route("/chat/completions", post(chat_completions)).with_state(state)
}

async fn chat_completions(
	State(state): State<ProxyState>,
	headers: HeaderMap,
	body: Bytes,
) -> ApiResult<Response> {
	let start = Instant::now();
	let request_id = Uuid::new_v4().to_string();
	debug!("{}: incoming /v1/chat/completions", request_id);
	let our_key = parse_bearer(&headers).ok_or(ApiError::Unauthorized)?;
	debug!("{}: bearer key received (len={})", request_id, our_key.len());
	debug!("{}: querying api_key", request_id);
	let ak = match models::Entity::find()
		.filter(models::Column::ApiKey.eq(our_key))
		.one(&state.db).await {
		Ok(Some(ak)) => ak,
		Ok(None) => {
			warn!("{}: api key not found", request_id);
			return Err(ApiError::Unauthorized);
		}
		Err(e) => {
			error!("{}: db error fetching api key: {e:#}", request_id);
			return Err(ApiError::Internal(e.into()));
		}
	};
	if ak.disabled {
		warn!("{}: api key disabled id={}", request_id, ak.id);
		return Err(ApiError::Unauthorized);
	}
	if ak.balance_microcents <= 0 {
		warn!("{}: insufficient balance id={} balance_microcents={}", request_id, ak.id, ak.balance_microcents);
		return Err(ApiError::PaymentRequired);
	}

	// parse body and enforce stream options if streaming
	let mut v: Value = serde_json::from_slice(&body).map_err(|e| {
		error!("{}: invalid json: {e}", request_id);
		ApiError::BadRequest(format!("invalid json: {e}"))
	})?;
	let stream = v.get("stream").and_then(|b| b.as_bool()).unwrap_or(false);
	debug!("{}: parsed body bytes={} stream={}", request_id, body.len(), stream);
	if stream {
		let stream_options = v.get_mut("stream_options").and_then(|x| x.as_object_mut());
		match stream_options {
			Some(map) => { map.insert("include_usage".to_string(), Value::Bool(true)); }
			None => {
				v["stream_options"] = json!({"include_usage": true});
			}
		}
	}

	let model_name = v.get("model").and_then(|m| m.as_str()).unwrap_or("").to_string();
	debug!("{}: model='{}'", request_id, model_name);

	// forward to OpenAI
	let url = format!("{}/v1/chat/completions", state.openai_base_url.trim_end_matches('/'));
	debug!("{}: forwarding to {}", request_id, url);
	let req = state.http
		.post(url)
		.header("Authorization", format!("Bearer {}", state.openai_api_key))
		.header("Content-Type", "application/json")
		.body(serde_json::to_vec(&v).unwrap());

	if !stream {
		let resp = req.send().await.map_err(|e| {
			error!("{}: upstream request failed: {e:#}", request_id);
			ApiError::Internal(e.into())
		})?;
		let status = resp.status();
		let bytes = resp.bytes().await.map_err(|e| {
			error!("{}: read upstream body failed: {e:#}", request_id);
			ApiError::Internal(e.into())
		})?;
		debug!("{}: upstream status={} body_bytes={}", request_id, status, bytes.len());
		let mut prompt_tokens = 0;
		let mut completion_tokens = 0;
		let mut total_tokens = 0;
		if status.is_success() {
			if let Ok(resp_json) = serde_json::from_slice::<Value>(&bytes) {
				if let Some(usage) = resp_json.get("usage") {
					total_tokens = usage.get("total_tokens").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
					if total_tokens > 0 {
						debug!("{}: usage prompt={} completion={} total={}", request_id, prompt_tokens, completion_tokens, total_tokens);
						prompt_tokens = usage.get("prompt_tokens").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
						completion_tokens = usage.get("completion_tokens").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
					}
				} else {
					warn!("{}: no usage in non-stream response", request_id);
				}
			}
		}
		let latency_ms = start.elapsed().as_millis() as i32;
		let month = util::current_month();
		let table = db::ensure_monthly_usage_table(&state.db, &month).await.map_err(|e| ApiError::Internal(e.into()))?;
		let usage = Usage {
			request_id: request_id.clone(),
			api_key_id: ak.id,
			model: model_name.clone(),
			prompt_tokens,
			completion_tokens,
			total_tokens,
			cost_microcents: compute_cost_microcents(&state.price_cache, &model_name, prompt_tokens, completion_tokens),
			status: status.is_success(),
			latency_ms,
		};
		if status.is_success() {
			// log and deduct
			if let Err(e) = log_and_deduct(&state.db, &table, &usage).await {
				error!("{}: log_and_deduct failed: {e:#}", request_id);
			} else {
				debug!("{}: log_and_deduct success cost_microcents={}", request_id, usage.cost_microcents);
			}
		} else {
			warn!("{}: upstream error status={} body={}", request_id, status, String::from_utf8_lossy(&bytes));
		}
		let mut out = Response::builder().status(status);
		let headers_mut = out.headers_mut().unwrap();
		headers_mut.insert("Content-Type", HeaderValue::from_static("application/json"));
		return Ok(out.body(Body::from(bytes)).unwrap());
	}

	// streaming path
	let resp = req.send().await.map_err(|e| {
		error!("{}: upstream request failed: {e:#}", request_id);
		ApiError::Internal(e.into())
	})?;
	let status = resp.status();
	if !status.is_success() {
		// Return upstream error body directly
		let body = resp.bytes().await.map_err(|e| {
			error!("{}: read upstream error body failed: {e:#}", request_id);
			ApiError::Internal(e.into())
		})?;
		warn!("{}: upstream error status={} body={}", request_id, status, String::from_utf8_lossy(&body));
		let mut out = Response::builder().status(status);
		let headers_mut = out.headers_mut().unwrap();
		headers_mut.insert("Content-Type", HeaderValue::from_static("application/json"));
		return Ok(out.body(Body::from(body)).unwrap());
	}
	let stream = resp.bytes_stream();
	let usage_cell = Arc::new(Mutex::new(None::<Usage>));
	let month = util::current_month();
	let table = db::ensure_monthly_usage_table(&state.db, &month).await.map_err(|e| ApiError::Internal(e.into()))?;
	let api_key_id = ak.id;
	let model_for_cost = model_name.clone();
	let request_id_for_stream = request_id.clone();
	let db_clone = state.db.clone();
	let table_clone = table.clone();
	let usage_cell_clone = usage_cell.clone();
	let start_clone = start.clone();
	let price_cache_clone = state.price_cache.clone();
	let body_stream = try_stream! {
		let mut s = stream;
		while let Some(chunk_res) = s.next().await {
			match chunk_res {
				Ok(chunk) => {
					// Try to parse usage from SSE line "data: { ... }"
					if let Ok(text) = std::str::from_utf8(&chunk) {
						for line in text.lines() {
							if let Some(json_str) = line.strip_prefix("data: ") {
								if json_str.trim() == "[DONE]" {
									debug!("{}: stream DONE", request_id_for_stream);
								} else {
									debug!("{}: stream json_str={}", request_id_for_stream, json_str);
									if let Ok(v) = serde_json::from_str::<Value>(json_str) {
										let mut prompt_tokens = 0;
										let mut completion_tokens = 0;
										let mut total_tokens = 0;
										let mut got = false;
										if let Some(usage) = v.get("usage") {
											total_tokens = usage.get("total_tokens").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
											if total_tokens > 0 {
												prompt_tokens = usage.get("prompt_tokens").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
												completion_tokens = usage.get("completion_tokens").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
												got = true;
											}
										}
										if got {
											debug!("{}: stream usage prompt={} completion={} total={}", request_id_for_stream, prompt_tokens, completion_tokens, total_tokens);
											let mut guard = usage_cell_clone.lock();
											*guard = Some(Usage {
												request_id: request_id_for_stream.clone(),
												api_key_id,
												model: model_for_cost.clone(),
												prompt_tokens,
												completion_tokens,
												total_tokens,
												cost_microcents: compute_cost_microcents(&price_cache_clone, &model_for_cost, prompt_tokens, completion_tokens),
												status: true,
												latency_ms: 0,
											});
										}
									}
								}
							}
						}
					}
					yield chunk;
				}
				Err(e) => {
					error!("{}: stream err: {e:#}", request_id_for_stream);
					Err(e)?;
				}
			}
		}
		// finalize after upstream stream completes
		let latency_ms = start_clone.elapsed().as_millis() as i32;
		let usage_opt = {
			let mut guard = usage_cell_clone.lock();
			guard.take()
		};
		if let Some(mut usage) = usage_opt {
			usage.latency_ms = latency_ms;
			if let Err(e) = log_and_deduct(&db_clone, &table_clone, &usage).await {
				error!("{}: log_and_deduct(stream) failed: {e:#}", usage.request_id);
			} else {
				debug!("{}: log_and_deduct(stream) success cost_microcents={}", usage.request_id, usage.cost_microcents);
			}
		} else {
			warn!("{}: stream finished without usage info; skipping billing", request_id_for_stream);
		}
	} ;
	let body_stream = body_stream.map_err(|e: reqwest::Error| -> BoxError { Box::new(e) });

	let mut out = Response::builder().status(status);
	let headers_mut = out.headers_mut().unwrap();
	// Pass-through content type for SSE
	headers_mut.insert("Content-Type", HeaderValue::from_static("text/event-stream"));
	headers_mut.insert("Cache-Control", HeaderValue::from_static("no-cache"));
	headers_mut.insert("Connection", HeaderValue::from_static("keep-alive"));
	Ok(out.body(Body::from_stream(body_stream)).unwrap())
}

fn parse_bearer(headers: &HeaderMap) -> Option<String> {
	let v = headers.get("authorization").or_else(|| headers.get("Authorization"))?;
	let s = v.to_str().ok()?;
	let mut it = s.split_whitespace();
	match (it.next(), it.next()) {
		(Some(scheme), Some(token)) if scheme.eq_ignore_ascii_case("bearer") => Some(token.to_string()),
		_ => None,
	}
}

async fn log_and_deduct(
	db: &DatabaseConnection,
	table: &str,
	usage: &Usage,
) -> anyhow::Result<()> {
	let txn = db.begin().await?;
	// Deduct balance first
	if let Some(m) = models::Entity::find_by_id(usage.api_key_id).one(&txn).await? {
		let mut am: models::ActiveModel = m.clone().into();
		am.balance_microcents = Set(m.balance_microcents - usage.cost_microcents);
		am.update(&txn).await?;
	}
	// Insert usage record
	let sql = format!(
		"INSERT INTO {} (request_id, api_key_id, model, prompt_tokens, completion_tokens, total_tokens, cost_microcents, status, latency_ms) \
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
		table
	);
	txn.execute(Statement::from_sql_and_values(
		db.get_database_backend(),
		sql,
		vec![
			usage.request_id.clone().into(),
			usage.api_key_id.into(),
			usage.model.clone().into(),
			usage.prompt_tokens.into(),
			usage.completion_tokens.into(),
			usage.total_tokens.into(),
			usage.cost_microcents.into(),
			(if usage.status { 1 } else { 0 }).into(),
			usage.latency_ms.into(),
		],
	)).await?;
	txn.commit().await?;
	Ok(())
}


