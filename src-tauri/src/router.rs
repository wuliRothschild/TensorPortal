use crate::gateway_config::GatewayConfig;
use crate::log_hub::{LogHub, LogSource};
use crate::process_supervisor::{ActiveRequestGuard, ProcessSupervisor};
use crate::telemetry::{ActivityInput, TelemetryStore};
use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path as AxumPath, RawQuery, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use futures_util::stream::{self, Stream};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::convert::Infallible;
use std::sync::{Arc, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tower_http::cors::CorsLayer;

#[derive(Clone)]
pub struct GatewayState {
    pub config_path: String,
    pub config: Arc<RwLock<GatewayConfig>>,
    pub supervisor: ProcessSupervisor,
    pub telemetry: TelemetryStore,
    pub logs: LogHub,
    pub http: reqwest::Client,
}

pub fn build_router(state: GatewayState, max_body_mb: usize) -> Router {
    let limit = max_body_mb.max(32) * 1024 * 1024;
    Router::new()
        .route("/health", get(handle_health))
        .route("/api/version", get(handle_version))
        .route("/running", get(handle_running))
        .route("/v1/models", get(handle_models))
        .route("/api/engines", get(handle_engines))
        .route("/api/hardware", get(handle_hardware))
        .route("/api/performance", get(handle_performance))
        .route("/api/metrics/stats", get(handle_stats))
        .route("/api/metrics/activity", get(handle_activity))
        .route("/api/events/logs", get(handle_logs_sse))
        .route("/api/models/unload", post(handle_unload_body))
        .route("/api/models/unload/{model}", post(handle_unload_path))
        .route("/api/config/reload", post(handle_reload))
        .route("/upstream/{model}", any(handle_upstream_root))
        .route("/upstream/{model}/", any(handle_upstream_root))
        .route("/upstream/{model}/{*rest}", any(handle_upstream_sub))
        .route("/v1/chat/completions", post(handle_inference))
        .route("/v1/completions", post(handle_inference))
        .route("/v1/embeddings", post(handle_inference))
        .route("/v1/responses", post(handle_inference))
        .route("/v1/messages", post(handle_inference))
        .route("/v1/messages/count_tokens", post(handle_inference))
        .route("/v1/audio/transcriptions", post(handle_inference))
        .route("/v1/audio/translations", post(handle_inference))
        .route("/v1/audio/speech", post(handle_inference))
        .route("/v1/images/generations", post(handle_inference))
        .route("/v1/videos/generations", post(handle_inference))
        .layer(DefaultBodyLimit::max(limit))
        .layer(CorsLayer::permissive())
        .with_state(state)
}

async fn handle_health() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(json!({ "status": "ok", "engine": "tensorportal-native", "version": env!("CARGO_PKG_VERSION") })),
    )
}

async fn handle_version() -> impl IntoResponse {
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "engine": "tensorportal-native"
    }))
}

async fn handle_running(State(st): State<GatewayState>) -> impl IntoResponse {
    Json(json!({ "running": st.supervisor.running_list() }))
}

async fn handle_hardware(State(st): State<GatewayState>) -> impl IntoResponse {
    Json(st.telemetry.hardware_json())
}

async fn handle_performance(State(st): State<GatewayState>) -> impl IntoResponse {
    Json(st.telemetry.performance_json())
}

async fn handle_stats(State(st): State<GatewayState>) -> impl IntoResponse {
    Json(st.telemetry.stats_json())
}

async fn handle_activity(State(st): State<GatewayState>) -> impl IntoResponse {
    Json(st.telemetry.activity_json())
}

async fn handle_reload(State(st): State<GatewayState>) -> impl IntoResponse {
    let path = std::path::Path::new(&st.config_path);
    match GatewayConfig::load_from_file(path) {
        Ok(parsed) => {
            if let Ok(mut w) = st.config.write() {
                *w = parsed;
            }
            st.logs.push_proxy(format!(
                "[config] HTTP /api/config/reload 热重载 {} 成功",
                st.config_path
            ));
            (
                StatusCode::OK,
                Json(json!({ "ok": true, "configPath": st.config_path })),
            )
                .into_response()
        }
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "error": e })),
        )
            .into_response(),
    }
}

async fn handle_engines(State(st): State<GatewayState>) -> impl IntoResponse {
    let cfg = st.config.read().map(|c| c.clone()).ok();
    let list = tokio::task::spawn_blocking(move || {
        let settings = crate::settings::load_settings_sync();
        crate::engines::resolve_unified_engines(&settings, cfg.as_ref())
    })
    .await
    .unwrap_or_default();
    Json(json!({ "data": list }))
}

async fn handle_models(State(st): State<GatewayState>) -> impl IntoResponse {
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let cfg = st.config.read().map(|c| c.clone()).unwrap_or_default();
    let cfg_for_reg = cfg.clone();
    let registry = tokio::task::spawn_blocking(move || {
        let settings = crate::settings::load_settings_sync();
        crate::engines::resolve_unified_engines(&settings, Some(&cfg_for_reg))
    })
    .await
    .unwrap_or_default();
    let running: HashSet<String> = st
        .supervisor
        .running_list()
        .into_iter()
        .map(|r| r.model)
        .collect();

    let mut data = Vec::new();
    for (id, m) in &cfg.models {
        let is_up = running.contains(id);
        let binding = crate::engines::validate_model_binding(m, &registry);
        let ctx = m
            .capabilities
            .get("context")
            .and_then(|v| v.as_u64())
            .or_else(|| m.metadata.get("context_window").and_then(|v| v.as_u64()))
            .unwrap_or(0);
        let in_mods = m
            .capabilities
            .get("in")
            .cloned()
            .unwrap_or_else(|| json!(["text"]));
        let out_mods = m
            .capabilities
            .get("out")
            .cloned()
            .unwrap_or_else(|| json!(["text"]));
        let has_tools = m
            .capabilities
            .get("tools")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let has_vision = in_mods
            .as_array()
            .map(|a| a.iter().any(|x| x.as_str() == Some("image")))
            .unwrap_or(false);

        let entry = json!({
            "id": m.id,
            "object": "model",
            "created": created,
            "owned_by": "tensorportal",
            "name": m.name,
            "description": m.description,
            "context_length": ctx,
            "context_window": ctx,
            "architecture": {
                "input_modalities": in_mods,
                "output_modalities": out_mods,
                "modality": if has_vision { "text+image->text" } else { "text->text" }
            },
            "capabilities": {
                "function_calling": has_tools,
                "vision": has_vision
            },
            "supported_parameters": if has_tools { json!(["tools", "tool_choice"]) } else { json!([]) },
            "meta": {
                "tensorportal": m.metadata,
                "metadata": m.metadata,
                "n_ctx": ctx
            },
            "engine_binding": binding,
            "status": {
                "value": if is_up { "ready" } else { "unloaded" }
            }
        });
        data.push(entry.clone());

        if cfg.include_aliases_in_list {
            for alias in &m.aliases {
                let mut aliased = entry.clone();
                if let Some(obj) = aliased.as_object_mut() {
                    obj.insert("id".to_string(), Value::String(alias.clone()));
                }
                data.push(aliased);
            }
        }
    }

    Json(json!({
        "object": "list",
        "data": data
    }))
}

async fn handle_logs_sse(
    State(st): State<GatewayState>,
    RawQuery(query): RawQuery,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let mut streams = Vec::new();
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "stream" {
                    if let Some(src) = LogSource::from_str(v) {
                        if !streams.contains(&src) {
                            streams.push(src);
                        }
                    }
                }
            }
        }
    }
    Sse::new(st.logs.subscribe_sse(streams))
        .keep_alive(KeepAlive::default())
}

async fn handle_unload_body(State(st): State<GatewayState>, body: Bytes) -> impl IntoResponse {
    if let Ok(val) = serde_json::from_slice::<Value>(&body) {
        if let Some(model) = val.get("model").and_then(|v| v.as_str()) {
            return match st.supervisor.unload_model(model).await {
                Ok(()) => (StatusCode::OK, Json(json!({ "ok": true, "model": model }))).into_response(),
                Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
            };
        }
    }
    st.supervisor.unload_all().await;
    (StatusCode::OK, Json(json!({ "ok": true, "unloaded": "all" }))).into_response()
}

async fn handle_unload_path(
    State(st): State<GatewayState>,
    AxumPath(model): AxumPath<String>,
) -> impl IntoResponse {
    match st.supervisor.unload_model(&model).await {
        Ok(()) => (StatusCode::OK, Json(json!({ "ok": true, "model": model }))).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn handle_upstream_root(
    State(st): State<GatewayState>,
    AxumPath(model): AxumPath<String>,
) -> impl IntoResponse {
    match st.supervisor.ensure_ready(&model).await {
        Ok(ready) => (
            StatusCode::OK,
            Json(json!({
                "status": "ready",
                "model": ready.model.id,
                "upstream": ready.base_url
            })),
        )
            .into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": { "message": e } }))).into_response(),
    }
}

async fn handle_upstream_sub(
    State(st): State<GatewayState>,
    AxumPath((model, rest)): AxumPath<(String, String)>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let sub_path = if rest.starts_with('/') {
        rest
    } else {
        format!("/{rest}")
    };
    let pq = match uri.query() {
        Some(q) => format!("{sub_path}?{q}"),
        None => sub_path,
    };
    let ready = match st.supervisor.ensure_ready(&model).await {
        Ok(r) => r,
        Err(e) => {
            return (StatusCode::BAD_GATEWAY, Json(json!({ "error": { "message": e } }))).into_response()
        }
    };
    proxy_to_upstream(st, method, &pq, headers, body, ready.model.id.clone(), ready.base_url, ready._guard).await
}

fn extract_multipart_model(bytes: &[u8]) -> Option<String> {
    let needle = b"name=\"model\"";
    let pos = bytes.windows(needle.len()).position(|w| w == needle)?;
    let tail = &bytes[pos + needle.len()..];
    let header_end = tail.windows(4).position(|w| w == b"\r\n\r\n")?;
    let val_start = &tail[header_end + 4..];
    let val_end = val_start
        .windows(2)
        .position(|w| w == b"\r\n")
        .unwrap_or_else(|| val_start.len().min(200));
    let model = String::from_utf8_lossy(&val_start[..val_end]).trim().to_string();
    if model.is_empty() { None } else { Some(model) }
}

async fn handle_inference(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ct = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let (requested_model, out_body) = if ct.contains("multipart/form-data") {
        let m = extract_multipart_model(&body).unwrap_or_default();
        (m, body)
    } else {
        let mut val: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": { "message": format!("请求 JSON 解析失败: {e}") } })),
                )
                    .into_response();
            }
        };
        let requested = val
            .get("model")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if requested.is_empty() {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": { "message": "请求体缺少 `model` 字段" } })),
            )
                .into_response();
        }

        // Apply model filters / useModelName rewrites before forwarding
        if let Ok(cfg) = st.config.read() {
            if let Some(mcfg) = cfg.resolve_model(&requested) {
                if let Some(obj) = val.as_object_mut() {
                    if !mcfg.use_model_name.is_empty() {
                        obj.insert("model".to_string(), Value::String(mcfg.use_model_name.clone()));
                    } else if requested != mcfg.id {
                        obj.insert("model".to_string(), Value::String(mcfg.id.clone()));
                    }
                    for key in &mcfg.strip_params {
                        obj.remove(key);
                    }
                    for (k, v) in &mcfg.set_params {
                        obj.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        if let Some(obj) = val.as_object_mut() {
            ensure_openai_stream_usage(uri.path(), obj);
        }
        let rewritten = serde_json::to_vec(&val).map(Bytes::from).unwrap_or(body);
        (requested, rewritten)
    };

    if requested_model.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": { "message": "未识别目标模型名称" } })),
        )
            .into_response();
    }

    let ready = match st.supervisor.ensure_ready(&requested_model).await {
        Ok(r) => r,
        Err(e) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": { "message": e } })),
            )
                .into_response();
        }
    };

    let pq = uri
        .path_and_query()
        .map(|p| p.as_str().to_string())
        .unwrap_or_else(|| uri.path().to_string());

    proxy_to_upstream(
        st,
        method,
        &pq,
        headers,
        out_body,
        ready.model.id,
        ready.base_url,
        ready._guard,
    )
    .await
}

fn ensure_openai_stream_usage(path: &str, obj: &mut serde_json::Map<String, Value>) {
    if !path.ends_with("/chat/completions") {
        return;
    }
    if obj.get("stream").and_then(|v| v.as_bool()) != Some(true) {
        return;
    }
    match obj.get_mut("stream_options") {
        Some(Value::Object(so)) => {
            if !so.contains_key("include_usage") {
                so.insert("include_usage".to_string(), Value::Bool(true));
            }
        }
        None | Some(Value::Null) => {
            obj.insert(
                "stream_options".to_string(),
                json!({ "include_usage": true }),
            );
        }
        _ => {}
    }
}

#[derive(Default)]
struct ParsedMetrics {
    input_tokens: u64,
    output_tokens: u64,
    cache_tokens: u64,
    cache_creation_tokens: u64,
    prompt_ms: f64,
    first_token_ms: Option<u64>,
    prompt_tps: f64,
    decode_tps: f64,
    delta_chunks: u64,
}

fn has_non_empty_str(obj: &Value, key: &str) -> bool {
    obj.get(key)
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty())
}

impl ParsedMetrics {
    fn absorb_usage_obj(&mut self, u: &Value) {
        if let Some(n) = u
            .get("prompt_tokens")
            .or_else(|| u.get("input_tokens"))
            .and_then(|x| x.as_u64())
        {
            self.input_tokens = self.input_tokens.max(n);
        }
        if let Some(n) = u
            .get("completion_tokens")
            .or_else(|| u.get("output_tokens"))
            .and_then(|x| x.as_u64())
        {
            self.output_tokens = self.output_tokens.max(n);
        }
        if let Some(n) = u
            .get("cache_creation_input_tokens")
            .and_then(|x| x.as_u64())
        {
            self.cache_creation_tokens = self.cache_creation_tokens.max(n);
        }
        if let Some(n) = u
            .get("cache_read_input_tokens")
            .or_else(|| u.get("prompt_tokens_details").and_then(|d| d.get("cached_tokens")))
            .or_else(|| u.get("input_tokens_details").and_then(|d| d.get("cached_tokens")))
            .and_then(|x| x.as_u64())
        {
            self.cache_tokens = self.cache_tokens.max(n);
        }
    }

    fn ingest_json(&mut self, v: &Value, elapsed_ms: Option<u64>) {
        if let Some(u) = v.get("usage").filter(|x| x.is_object()) {
            self.absorb_usage_obj(u);
        }
        if let Some(msg_u) = v.get("message").and_then(|m| m.get("usage")).filter(|x| x.is_object())
        {
            self.absorb_usage_obj(msg_u);
        }
        if let Some(resp_u) = v
            .get("response")
            .and_then(|r| r.get("usage"))
            .filter(|x| x.is_object())
        {
            self.absorb_usage_obj(resp_u);
        }
        if let Some(t) = v.get("timings").filter(|x| x.is_object()) {
            if let Some(n) = t.get("prompt_n").and_then(|x| x.as_u64()) {
                self.input_tokens = self.input_tokens.max(n);
            }
            if let Some(n) = t.get("predicted_n").and_then(|x| x.as_u64()) {
                self.output_tokens = self.output_tokens.max(n);
            }
            if let Some(n) = t.get("cache_n").and_then(|x| x.as_u64()) {
                self.cache_tokens = self.cache_tokens.max(n);
            }
            if let Some(f) = t.get("prompt_ms").and_then(|x| x.as_f64()) {
                if f > 0.0 {
                    self.prompt_ms = f;
                }
            }
            if let Some(f) = t.get("prompt_per_second").and_then(|x| x.as_f64()) {
                if f > 0.0 {
                    self.prompt_tps = f;
                }
            }
            if let Some(f) = t.get("predicted_per_second").and_then(|x| x.as_f64()) {
                if f > 0.0 {
                    self.decode_tps = f;
                }
            }
        }

        let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
        let mut produced_token = false;
        if typ == "content_block_delta" {
            self.delta_chunks += 1;
            if let Some(d) = v.get("delta").filter(|x| x.is_object()) {
                produced_token = has_non_empty_str(d, "text")
                    || has_non_empty_str(d, "thinking")
                    || has_non_empty_str(d, "partial_json");
            }
        } else if matches!(
            typ,
            "response.output_text.delta"
                | "response.reasoning_summary_text.delta"
                | "response.function_call_arguments.delta"
        ) {
            self.delta_chunks += 1;
            produced_token = has_non_empty_str(v, "delta");
        } else if let Some(choices) = v.get("choices").and_then(|c| c.as_array()) {
            self.delta_chunks += 1;
            if let Some(delta) = choices.first().and_then(|c| c.get("delta")) {
                produced_token = has_non_empty_str(delta, "content")
                    || has_non_empty_str(delta, "reasoning_content")
                    || has_non_empty_str(delta, "reasoning")
                    || delta
                        .get("tool_calls")
                        .and_then(|t| t.as_array())
                        .is_some_and(|a| !a.is_empty());
            }
        }

        if produced_token && self.first_token_ms.is_none() {
            if let Some(ms) = elapsed_ms {
                self.first_token_ms = Some(ms.max(1));
            }
        }
    }

    fn finalize_tps(&mut self, duration_ms: u64) {
        let out_toks = if self.output_tokens > 0 {
            self.output_tokens
        } else {
            self.delta_chunks
        };
        self.output_tokens = out_toks;

        // Strata Anthropic `/v1/messages` reports cache misses via `cache_creation_input_tokens`
        // + 1 trailing `input_tokens` without emitting `timings`. Fall back to TTFT / total time.
        let eval_prompt_tokens = if self.cache_creation_tokens > 0 {
            self.cache_creation_tokens.saturating_add(1)
        } else if self.input_tokens > self.cache_tokens {
            self.input_tokens - self.cache_tokens
        } else {
            self.input_tokens
        };

        if self.prompt_tps <= 0.0 && eval_prompt_tokens > 0 {
            if self.prompt_ms > 0.0 {
                self.prompt_tps = (eval_prompt_tokens as f64) * 1000.0 / self.prompt_ms;
            } else if let Some(ttft_ms) = self.first_token_ms {
                self.prompt_tps = (eval_prompt_tokens as f64) * 1000.0 / (ttft_ms.max(1) as f64);
            } else if duration_ms > 0 {
                self.prompt_tps = (eval_prompt_tokens as f64) * 1000.0 / (duration_ms as f64);
            }
        }

        if self.decode_tps <= 0.0 && out_toks > 0 && duration_ms > 0 {
            let decode_ms = self
                .first_token_ms
                .map(|t| duration_ms.saturating_sub(t).max(1))
                .unwrap_or_else(|| duration_ms.max(1));
            self.decode_tps = (out_toks as f64) * 1000.0 / (decode_ms as f64);
        }
    }
}

async fn proxy_to_upstream(
    st: GatewayState,
    method: Method,
    path_query: &str,
    headers: HeaderMap,
    body: Bytes,
    model_id: String,
    base_url: String,
    guard: Option<ActiveRequestGuard>,
) -> Response {
    let t0 = Instant::now();
    let target_url = format!("{}{}", base_url.trim_end_matches('/'), path_query);

    let req_method = reqwest::Method::from_bytes(method.as_str().as_bytes())
        .unwrap_or(reqwest::Method::POST);
    let mut builder = st.http.request(req_method, &target_url);

    for (name, val) in &headers {
        let lower = name.as_str().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "connection" | "transfer-encoding"
        ) {
            continue;
        }
        builder = builder.header(name.as_str(), val.as_bytes());
    }

    let resp = match builder.body(body).send().await {
        Ok(r) => r,
        Err(e) => {
            let ms = t0.elapsed().as_millis() as u64;
            st.logs.push_http(format!(
                "[http] {method} {path_query} model={model_id} -> 502 ({ms}ms): {e}"
            ));
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": { "message": format!("上游连接失败: {e}") } })),
            )
                .into_response();
        }
    };

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::OK);
    let resp_ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();

    let mut out_headers = HeaderMap::new();
    for (name, val) in resp.headers() {
        let lower = name.as_str().to_ascii_lowercase();
        if matches!(lower.as_str(), "content-length" | "transfer-encoding" | "connection") {
            continue;
        }
        if let (Ok(hn), Ok(hv)) = (
            axum::http::HeaderName::from_bytes(name.as_str().as_bytes()),
            axum::http::HeaderValue::from_bytes(val.as_bytes()),
        ) {
            out_headers.insert(hn, hv);
        }
    }

    let is_sse = resp_ct.to_ascii_lowercase().contains("text/event-stream");
    if is_sse {
        struct StreamTap {
            inner: std::pin::Pin<Box<dyn Stream<Item = Result<Bytes, reqwest::Error>> + Send>>,
            line_buf: Vec<u8>,
            metrics: ParsedMetrics,
            t0: Instant,
            telemetry: TelemetryStore,
            logs: LogHub,
            model_id: String,
            path_query: String,
            resp_ct: String,
            status_code: u16,
            _guard: Option<ActiveRequestGuard>,
            recorded: bool,
        }

        impl StreamTap {
            fn flush_complete_lines(&mut self) {
                let elapsed_ms = self.t0.elapsed().as_millis() as u64;
                while let Some(pos) = self.line_buf.iter().position(|&b| b == b'\n') {
                    let line_bytes: Vec<u8> = self.line_buf.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&line_bytes);
                    self.ingest_sse_line(&line, elapsed_ms);
                }
            }

            fn ingest_sse_line(&mut self, line: &str, elapsed_ms: u64) {
                let trimmed = line.trim();
                if let Some(payload) = trimmed.strip_prefix("data:") {
                    let data = payload.trim();
                    if !data.is_empty() && data != "[DONE]" {
                        if let Ok(v) = serde_json::from_str::<Value>(data) {
                            self.metrics.ingest_json(&v, Some(elapsed_ms));
                        }
                    }
                }
            }

            fn record_once(&mut self) {
                if self.recorded {
                    return;
                }
                self.recorded = true;
                self.flush_complete_lines();
                if !self.line_buf.is_empty() {
                    let elapsed_ms = self.t0.elapsed().as_millis() as u64;
                    let rem = std::mem::take(&mut self.line_buf);
                    let line = String::from_utf8_lossy(&rem);
                    self.ingest_sse_line(&line, elapsed_ms);
                }
                let duration_ms = self.t0.elapsed().as_millis() as u64;
                self.metrics.finalize_tps(duration_ms);
                self.logs.push_http(format!(
                    "[http] POST {} model={} {} SSE in={} out={} pp={:.1} tps={:.1} ({duration_ms}ms)",
                    self.path_query,
                    self.model_id,
                    self.status_code,
                    self.metrics.input_tokens,
                    self.metrics.output_tokens,
                    self.metrics.prompt_tps,
                    self.metrics.decode_tps
                ));
                self.telemetry.record_activity(ActivityInput {
                    model: self.model_id.clone(),
                    req_path: self.path_query.clone(),
                    resp_content_type: self.resp_ct.clone(),
                    resp_status_code: self.status_code,
                    input_tokens: self.metrics.input_tokens,
                    output_tokens: self.metrics.output_tokens,
                    cache_tokens: self.metrics.cache_tokens,
                    prompt_tokens_per_second: self.metrics.prompt_tps,
                    tokens_per_second: self.metrics.decode_tps,
                    duration_ms,
                });
            }
        }

        impl Drop for StreamTap {
            fn drop(&mut self) {
                self.record_once();
            }
        }

        let tap = StreamTap {
            inner: Box::pin(resp.bytes_stream()),
            line_buf: Vec::with_capacity(2048),
            metrics: ParsedMetrics::default(),
            t0,
            telemetry: st.telemetry.clone(),
            logs: st.logs.clone(),
            model_id,
            path_query: path_query.to_string(),
            resp_ct,
            status_code: status.as_u16(),
            _guard: guard,
            recorded: false,
        };

        let body_stream = stream::unfold(tap, |mut s| async move {
            match s.inner.next().await {
                Some(Ok(chunk)) => {
                    if s.line_buf.len() < 256 * 1024 {
                        s.line_buf.extend_from_slice(&chunk);
                    }
                    s.flush_complete_lines();
                    Some((Ok::<Bytes, Infallible>(chunk), s))
                }
                Some(Err(e)) => {
                    s.logs.push_proxy(format!("[proxy] SSE 上游读取中断: {e}"));
                    s.record_once();
                    None
                }
                None => {
                    s.record_once();
                    None
                }
            }
        });

        let mut response = Response::new(Body::from_stream(body_stream));
        *response.status_mut() = status;
        *response.headers_mut() = out_headers;
        return response;
    }

    let resp_bytes = match resp.bytes().await {
        Ok(b) => b,
        Err(e) => {
            let ms = t0.elapsed().as_millis() as u64;
            st.logs.push_http(format!(
                "[http] {method} {path_query} model={model_id} read err ({ms}ms): {e}"
            ));
            return (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": { "message": format!("读取上游响应失败: {e}") } })),
            )
                .into_response();
        }
    };
    drop(guard);

    let duration_ms = t0.elapsed().as_millis() as u64;
    let mut metrics = ParsedMetrics::default();
    if resp_ct.to_ascii_lowercase().contains("json") {
        if let Ok(v) = serde_json::from_slice::<Value>(&resp_bytes) {
            metrics.ingest_json(&v, None);
        }
    }
    metrics.finalize_tps(duration_ms);

    st.logs.push_http(format!(
        "[http] {method} {path_query} model={model_id} {} in={} out={} pp={:.1} tps={:.1} ({duration_ms}ms)",
        status.as_u16(),
        metrics.input_tokens,
        metrics.output_tokens,
        metrics.prompt_tps,
        metrics.decode_tps
    ));

    if path_query.starts_with("/v1/") {
        st.telemetry.record_activity(ActivityInput {
            model: model_id,
            req_path: path_query.to_string(),
            resp_content_type: resp_ct,
            resp_status_code: status.as_u16(),
            input_tokens: metrics.input_tokens,
            output_tokens: metrics.output_tokens,
            cache_tokens: metrics.cache_tokens,
            prompt_tokens_per_second: metrics.prompt_tps,
            tokens_per_second: metrics.decode_tps,
            duration_ms,
        });
    }

    let mut response = Response::new(Body::from(resp_bytes));
    *response.status_mut() = status;
    *response.headers_mut() = out_headers;
    response
}

#[cfg(test)]
mod tests {
    use super::{ensure_openai_stream_usage, ParsedMetrics};
    use serde_json::json;

    #[test]
    fn strata_anthropic_sse_computes_prefill_and_decode_rates() {
        let mut metrics = ParsedMetrics::default();
        metrics.ingest_json(
            &json!({
                "type": "message_start",
                "message": { "usage": { "input_tokens": 646728, "output_tokens": 0 } }
            }),
            Some(12),
        );
        metrics.ingest_json(
            &json!({
                "type": "content_block_delta",
                "index": 0,
                "delta": { "type": "thinking_delta", "thinking": "Step 1" }
            }),
            Some(400),
        );
        metrics.ingest_json(
            &json!({
                "type": "message_delta",
                "delta": { "stop_reason": "end_turn" },
                "usage": {
                    "input_tokens": 1,
                    "cache_creation_input_tokens": 800,
                    "cache_read_input_tokens": 645927,
                    "output_tokens": 1482
                }
            }),
            Some(30550),
        );
        metrics.finalize_tps(30550);

        assert_eq!(metrics.input_tokens, 646728);
        assert_eq!(metrics.output_tokens, 1482);
        assert_eq!(metrics.cache_tokens, 645927);
        assert!(
            metrics.prompt_tps > 1900.0 && metrics.prompt_tps < 2100.0,
            "unexpected prompt_tps: {}",
            metrics.prompt_tps
        );
        assert!(
            metrics.decode_tps > 45.0 && metrics.decode_tps < 55.0,
            "unexpected decode_tps: {}",
            metrics.decode_tps
        );
    }

    #[test]
    fn openai_sse_preserves_native_timings_prompt_per_second() {
        let mut metrics = ParsedMetrics::default();
        metrics.ingest_json(
            &json!({
                "choices": [{ "delta": { "content": "ok" } }]
            }),
            Some(250),
        );
        metrics.ingest_json(
            &json!({
                "usage": { "prompt_tokens": 1200, "completion_tokens": 20 },
                "timings": { "prompt_per_second": 1234.5, "predicted_per_second": 98.7 }
            }),
            Some(450),
        );
        metrics.finalize_tps(450);

        assert!((metrics.prompt_tps - 1234.5).abs() < 1e-6);
        assert!((metrics.decode_tps - 98.7).abs() < 1e-6);
    }

    #[test]
    fn openai_stream_injects_include_usage_only_for_chat_streams() {
        let mut req = json!({ "model": "demo-model", "stream": true });
        ensure_openai_stream_usage("/v1/chat/completions", req.as_object_mut().unwrap());
        assert_eq!(req["stream_options"]["include_usage"], json!(true));

        let mut ant = json!({ "model": "demo-model", "stream": true });
        ensure_openai_stream_usage("/v1/messages", ant.as_object_mut().unwrap());
        assert!(ant.get("stream_options").is_none());

        let mut non_stream = json!({ "model": "demo-model", "stream": false });
        ensure_openai_stream_usage("/v1/chat/completions", non_stream.as_object_mut().unwrap());
        assert!(non_stream.get("stream_options").is_none());
    }

    #[test]
    fn speculative_multi_token_sse_uses_usage_over_chunk_count() {
        let mut metrics = ParsedMetrics::default();
        for i in 0..10 {
            metrics.ingest_json(
                &json!({ "choices": [{ "delta": { "reasoning_content": "三个字" } }] }),
                Some(755 + i * 100),
            );
        }
        metrics.ingest_json(
            &json!({ "choices": [], "usage": { "prompt_tokens": 93, "completion_tokens": 11454 } }),
            Some(64763),
        );
        metrics.finalize_tps(64763);
        assert_eq!(metrics.input_tokens, 93);
        assert_eq!(metrics.output_tokens, 11454);
        assert!(metrics.prompt_tps > 120.0 && metrics.prompt_tps < 126.0);
        assert!(metrics.decode_tps > 178.0 && metrics.decode_tps < 180.0);
    }
}
