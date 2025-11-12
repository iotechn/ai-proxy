use rand::{distributions::Alphanumeric, Rng};
use sha2::{Digest, Sha256};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Local;

pub fn generate_api_key() -> String {
	// Generate readable key: apx_<base64url(sha256(random+time))> trimmed to 40
	let random: String = rand::thread_rng()
		.sample_iter(&Alphanumeric)
		.take(32)
		.map(char::from)
		.collect();
	let ts = Local::now().timestamp_nanos_opt().unwrap_or(0).to_string();
	let mut hasher = Sha256::new();
	hasher.update(random.as_bytes());
	hasher.update(ts.as_bytes());
	let digest = hasher.finalize();
	let b64 = URL_SAFE_NO_PAD.encode(digest);
	format!("apx_{}", &b64[..40])
}

pub fn current_month() -> String {
	let now = Local::now();
	format!("{:04}{:02}", now.year(), now.month())
}

// Bring needed traits into scope for current_month
use chrono::{Datelike};


