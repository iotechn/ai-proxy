use axum::{http::StatusCode, response::IntoResponse, Json};
use serde::Serialize;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum ApiError {
	#[error("bad request: {0}")]
	BadRequest(String),
	#[error("unauthorized")]
	Unauthorized,
	#[error("payment required")]
	PaymentRequired,
	#[error("not found")]
	NotFound,
	#[error("internal server error")]
	Internal(#[from] anyhow::Error),
}

#[derive(Serialize)]
struct ErrorBody {
	error: String,
}

impl IntoResponse for ApiError {
	fn into_response(self) -> axum::response::Response {
		let (status, msg) = match &self {
			ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m.clone()),
			ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized".to_string()),
			ApiError::PaymentRequired => (StatusCode::PAYMENT_REQUIRED, "payment required".to_string()),
			ApiError::NotFound => (StatusCode::NOT_FOUND, "not found".to_string()),
			ApiError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal server error".to_string()),
		};
		(status, Json(ErrorBody { error: msg })).into_response()
	}
}

pub type ApiResult<T> = Result<T, ApiError>;


