## ai-proxy (Axum + SeaORM)

High-performance multi-tenant OpenAI proxy with per-key balance and monthly usage logs.

### Features
- Forward `/v1/chat/completions` with streaming support (SSE passthrough)
- Local API Key management (create, recharge) and per-request usage logging (monthly tables)
- MySQL as primary DB
- Manage APIs require no auth (per requirement). Proxy uses `Authorization: Bearer <local-api-key>`

### Run
1. Prepare MySQL and set envs (see `.env.example`)
2. Build and run:
```bash
cargo run --release
```

### Environment
- `LISTEN_ADDR` default `0.0.0.0:8081`
- `DATABASE_URL` MySQL connection string
- `OPENAI_API_KEY` upstream OpenAI key
- `OPENAI_BASE_URL` default `https://api.openai.com`

### Manage API
- `POST /manage/api-keys` body: `{ "initial_balance_microcents": 100_000_000 }`
- `GET /manage/api-keys` list all keys with balance, status, and timestamps
- `GET /manage/api-keys/:key` fetch details for a single key
- `POST /manage/api-keys/:key/recharge` body: `{ "amount_microcents": 50_000_000, "note": "optional memo" }`
- `GET /manage/api-keys/:key/logs?month=YYYYMM&page=1&page_size=50` paged usage logs (page defaults to 1, `page_size` max 200)

### Proxy
- `POST /v1/chat/completions`
  - Provide header: `Authorization: Bearer <local-api-key>`
  - Body is forwarded to OpenAI. If `stream=true`, the proxy enforces `stream_options.include_usage=true` to capture final usage for billing.

### Notes
- On streaming, billing relies on OpenAI including usage in the final streamed event via `stream_options.include_usage=true`.
- Balance can go negative if usage exceeds current balance; pre-check denies if non-positive before request.


