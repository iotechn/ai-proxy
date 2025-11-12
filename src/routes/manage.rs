use axum::{extract::{Path, Query, State}, routing::{get, post}, Json, Router};
use serde::{Deserialize, Serialize};
use sea_orm::{DatabaseConnection, EntityTrait, QueryOrder, ColumnTrait, QueryFilter, ActiveModelTrait, Set, TransactionTrait, Statement, ConnectionTrait};
use tracing::error;
use crate::{error::{ApiError, ApiResult}, models, db, util};

#[derive(Clone)]
pub struct ManageState {
	pub db: DatabaseConnection,
}

pub fn router(db: DatabaseConnection) -> Router {
	let state = ManageState { db };
	Router::new()
		.route("/api-keys", post(create_api_key).get(list_api_keys))
		.route("/api-keys/:key", get(get_api_key))
		.route("/api-keys/:key/recharge", post(recharge_key))
		.route("/api-keys/:key/logs", get(get_logs))
		.with_state(state)
}

#[derive(Deserialize)]
struct CreateKeyBody {
	initial_balance_microcents: Option<i64>,
}

#[derive(Serialize)]
struct CreateKeyResp {
	api_key: String,
}

async fn create_api_key(
	State(state): State<ManageState>,
	Json(body): Json<CreateKeyBody>,
) -> ApiResult<Json<CreateKeyResp>> {
	let key = util::generate_api_key();
	let model = models::ActiveModel {
		api_key: Set(key.clone()),
		balance_microcents: Set(body.initial_balance_microcents.unwrap_or(0)),
		..Default::default()
	};
	// Use exec to avoid deserializing returned row (which could fail if timestamp mapping differs)
	let _ = models::Entity::insert(model).exec(&state.db).await.map_err(|e| {
		error!("create_api_key insert failed: {e:?}");
		ApiError::Internal(e.into())
	})?;
	Ok(Json(CreateKeyResp { api_key: key }))
}

#[derive(Serialize)]
struct ApiKeyView {
	api_key: String,
	balance_microcents: i64,
	disabled: bool,
	created_at: String,
}

async fn list_api_keys(State(state): State<ManageState>) -> ApiResult<Json<Vec<ApiKeyView>>> {
	let list = models::Entity::find().order_by_desc(models::Column::Id).all(&state.db).await
		.map_err(|e| ApiError::Internal(e.into()))?;
	let res = list.into_iter().map(|m| ApiKeyView {
		api_key: m.api_key,
		balance_microcents: m.balance_microcents,
		disabled: m.disabled,
		created_at: m.created_at.to_string(),
	}).collect();
	Ok(Json(res))
}

async fn get_api_key(
	State(state): State<ManageState>,
	Path(key): Path<String>,
) -> ApiResult<Json<ApiKeyView>> {
	let m = models::Entity::find()
		.filter(models::Column::ApiKey.eq(key))
		.one(&state.db).await
		.map_err(|e| ApiError::Internal(e.into()))?
		.ok_or(ApiError::NotFound)?;
	Ok(Json(ApiKeyView {
		api_key: m.api_key,
		balance_microcents: m.balance_microcents,
		disabled: m.disabled,
		created_at: m.created_at.to_string(),
	}))
}

#[derive(Deserialize)]
struct RechargeBody {
	amount_microcents: i64,
	note: Option<String>,
}

#[derive(Serialize)]
struct RechargeResp {
	new_balance_microcents: i64,
}

async fn recharge_key(
	State(state): State<ManageState>,
	Path(key): Path<String>,
	Json(body): Json<RechargeBody>,
) -> ApiResult<Json<RechargeResp>> {
	let txn = state.db.begin().await.map_err(|e| ApiError::Internal(e.into()))?;
	let maybe = models::Entity::find()
		.filter(models::Column::ApiKey.eq(key))
		.one(&txn).await
		.map_err(|e| ApiError::Internal(e.into()))?;
	let m = maybe.ok_or(ApiError::NotFound)?;
	let mut am: models::ActiveModel = m.clone().into();
	am.balance_microcents = Set(m.balance_microcents + body.amount_microcents);
	am.update(&txn).await.map_err(|e| ApiError::Internal(e.into()))?;
	let recharge = models::recharge::ActiveModel {
		api_key_id: Set(m.id),
		amount_microcents: Set(body.amount_microcents),
		note: Set(body.note.clone()),
		..Default::default()
	};
	let _ = models::recharge::Entity::insert(recharge).exec(&txn).await.map_err(|e| {
		error!("recharge insert failed: {e:?}");
		ApiError::Internal(e.into())
	})?;
	txn.commit().await.map_err(|e| ApiError::Internal(e.into()))?;
	Ok(Json(RechargeResp { new_balance_microcents: m.balance_microcents + body.amount_microcents }))
}

#[derive(Deserialize)]
struct LogsQuery {
	month: String, // YYYYMM
	page: Option<i64>,
	page_size: Option<i64>,
}

#[derive(Serialize)]
struct LogRow {
	request_id: String,
	model: String,
	prompt_tokens: i32,
	completion_tokens: i32,
	total_tokens: i32,
	cost_microcents: i64,
	status: bool, // true = success, false = error
	latency_ms: i32,
	created_at: String,
}

async fn get_logs(
	State(state): State<ManageState>,
	Path(key): Path<String>,
	Query(q): Query<LogsQuery>,
) -> ApiResult<Json<Vec<LogRow>>> {
	let ak = models::Entity::find()
		.filter(models::Column::ApiKey.eq(key))
		.one(&state.db).await
		.map_err(|e| ApiError::Internal(e.into()))?
		.ok_or(ApiError::NotFound)?;
	let month = q.month;
	let table = db::ensure_monthly_usage_table(&state.db, &month).await
		.map_err(|e| ApiError::Internal(e.into()))?;
	let page = q.page.unwrap_or(1).max(1);
	let size = q.page_size.unwrap_or(50).clamp(1, 200);
	let offset = (page - 1) * size;
	let sql = format!(
		"SELECT request_id, model, prompt_tokens, completion_tokens, total_tokens, cost_microcents, status, latency_ms, created_at \
		FROM {} WHERE api_key_id = ? ORDER BY id DESC LIMIT ? OFFSET ?",
		table
	);
	let rows = state.db.query_all(Statement::from_sql_and_values(
		state.db.get_database_backend(),
		sql,
		vec![ak.id.into(), size.into(), offset.into()],
	)).await.map_err(|e| ApiError::Internal(e.into()))?;
	let mut res = Vec::with_capacity(rows.len());
	for r in rows {
		let status_int: i8 = r.try_get("", "status").map_err(|e| ApiError::Internal(e.into()))?;
		res.push(LogRow {
			request_id: r.try_get("", "request_id").map_err(|e| ApiError::Internal(e.into()))?,
			model: r.try_get("", "model").map_err(|e| ApiError::Internal(e.into()))?,
			prompt_tokens: r.try_get("", "prompt_tokens").map_err(|e| ApiError::Internal(e.into()))?,
			completion_tokens: r.try_get("", "completion_tokens").map_err(|e| ApiError::Internal(e.into()))?,
			total_tokens: r.try_get("", "total_tokens").map_err(|e| ApiError::Internal(e.into()))?,
			cost_microcents: r.try_get("", "cost_microcents").map_err(|e| ApiError::Internal(e.into()))?,
			status: status_int != 0,
			latency_ms: r.try_get("", "latency_ms").map_err(|e| ApiError::Internal(e.into()))?,
			created_at: r.try_get::<String>("", "created_at").map_err(|e| ApiError::Internal(e.into()))?,
		});
	}
	Ok(Json(res))
}


