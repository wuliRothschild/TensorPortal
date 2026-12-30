//! Multi-protocol HTTP / WebSocket / CLI probing and live capability verification.

use super::introspect::{cached_help_text, run_command_capture};
use crate::settings::{BackendEngine, EngineCapability};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::State;

const PROBE_TIMEOUT: Duration = Duration::from_millis(2800);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeResult {
    pub ok: bool,
    pub status: u16,
    pub latency_ms: u64,
    pub snippet: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpJsonResult {
    pub status: u16,
    pub body: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CapabilityCheckResult {
    pub capability_id: String,
    pub status: String,
    pub confirmed: bool,
    pub latency_ms: u64,
    pub http_status: u16,
    pub evidence: String,
    pub error: Option<String>,
    pub checked_at: String,
}

impl Default for CapabilityCheckResult {
    fn default() -> Self {
        Self {
            capability_id: String::new(),
            status: "unknown".to_string(),
            confirmed: false,
            latency_ms: 0,
            http_status: 0,
            evidence: String::new(),
            error: None,
            checked_at: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineProbeReport {
    pub engine_id: String,
    pub online: bool,
    pub latency_ms: u64,
    pub health_status: u16,
    pub detected_version: String,
    pub discovered_models: Vec<String>,
    pub snippet: String,
    pub error: Option<String>,
    pub capability_results: Vec<CapabilityCheckResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CapabilityVerificationResult {
    pub ok: bool,
    pub protocol: String,
    pub status: u16,
    pub latency_ms: u64,
    pub content_type: String,
    pub text_output: String,
    pub raw_json: Option<serde_json::Value>,
    pub audio_base64: Option<String>,
    pub audio_mime: Option<String>,
    pub error: Option<String>,
}

fn now_iso8601_utc() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let h = sod / 3600;
    let m = (sod % 3600) / 60;
    let s = sod % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = y + i64::from(mo <= 2);
    format!("{yr:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}Z")
}

#[derive(Debug, Clone, Default)]
struct HttpProbe {
    status: u16,
    body: String,
    latency_ms: u64,
    error: Option<String>,
}

async fn http_probe(
    client: &reqwest::Client,
    url: &str,
    method: &str,
    json_body: Option<serde_json::Value>,
) -> HttpProbe {
    let t0 = Instant::now();
    let mut req = match method {
        "OPTIONS" => client.request(reqwest::Method::OPTIONS, url),
        "POST" => client.post(url),
        _ => client.get(url),
    };
    req = req.timeout(PROBE_TIMEOUT);
    if let Some(body) = json_body {
        req = req
            .header("content-type", "application/json")
            .body(body.to_string());
    }
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            HttpProbe {
                status,
                body,
                latency_ms: t0.elapsed().as_millis() as u64,
                error: None,
            }
        }
        Err(err) => HttpProbe {
            status: 0,
            body: String::new(),
            latency_ms: t0.elapsed().as_millis() as u64,
            error: Some(err.to_string()),
        },
    }
}

fn join_url(base: &str, path: &str) -> String {
    let base = base.trim().trim_end_matches('/');
    let path = path.trim();
    if path.is_empty() {
        return base.to_string();
    }
    if path.starts_with("http://") || path.starts_with("https://") {
        return path.to_string();
    }
    if path.starts_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    }
}

fn is_http_url(raw: &str) -> bool {
    let t = raw.trim().to_lowercase();
    t.starts_with("http://") || t.starts_with("https://")
}

fn extract_models(value: &serde_json::Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for key in ["data", "models"] {
        if let Some(arr) = value.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(id) = item
                    .get("id")
                    .or_else(|| item.get("name"))
                    .and_then(|v| v.as_str())
                    .or_else(|| item.as_str())
                {
                    out.push(id.to_string());
                }
            }
        }
    }
    if out.is_empty() {
        if let Some(obj) = value.as_object() {
            out.extend(obj.keys().cloned());
        }
    }
    out.sort();
    out.dedup();
    out
}

fn extract_version_field(value: &serde_json::Value) -> String {
    for key in ["version", "engine", "engineVersion", "build"] {
        if let Some(text) = value.get(key).and_then(|v| v.as_str()) {
            if !text.trim().is_empty() {
                return text.trim().to_string();
            }
        }
    }
    String::new()
}

struct WsTarget {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_ws_target(raw: &str) -> Result<WsTarget, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("地址为空".to_string());
    }
    let (secure, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        (false, r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        (false, trimmed)
    };
    let (authority, path) = match rest.find('/') {
        Some(pos) => (&rest[..pos], rest[pos..].to_string()),
        None => (rest, "/".to_string()),
    };
    let authority = authority.trim();
    if authority.is_empty() {
        return Err("无法解析主机地址".to_string());
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (
            h.trim_matches(['[', ']']).to_string(),
            p.parse::<u16>().unwrap_or(if secure { 443 } else { 80 }),
        ),
        _ => (
            authority.trim_matches(['[', ']']).to_string(),
            if secure { 443 } else { 80 },
        ),
    };
    Ok(WsTarget {
        secure,
        host,
        port,
        path: if path.is_empty() { "/".to_string() } else { path },
    })
}

fn ws_handshake(target: &WsTarget, timeout: Duration) -> Result<(u16, String), String> {
    if target.secure {
        return Err("wss:// 需要 TLS 握手，当前离线探测仅支持 ws://".to_string());
    }
    let addrs: Vec<SocketAddr> = (target.host.as_str(), target.port)
        .to_socket_addrs()
        .map_err(|e| format!("解析主机失败: {e}"))?
        .collect();
    let addr = addrs
        .into_iter()
        .next()
        .ok_or_else(|| "无法解析目标主机地址".to_string())?;
    let mut stream =
        TcpStream::connect_timeout(&addr, timeout).map_err(|e| format!("TCP 连接失败: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        target.path, target.host, target.port
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("发送 WebSocket 握手失败: {e}"))?;
    let _ = stream.flush();

    let mut buf = [0u8; 4096];
    let mut received = Vec::new();
    let mut status_code: Option<u16> = None;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                received.extend_from_slice(&buf[..n]);
                if status_code.is_none() {
                    if let Some(pos) = received.windows(2).position(|w| w == b"\r\n") {
                        let head = String::from_utf8_lossy(&received[..pos]);
                        status_code = head
                            .split_whitespace()
                            .nth(1)
                            .and_then(|c| c.parse::<u16>().ok());
                    }
                }
                if received.len() >= 8 * 1024 {
                    break;
                }
            }
            Err(err) => {
                if status_code.is_none() {
                    return Err(format!("读取握手响应失败: {err}"));
                }
                break;
            }
        }
    }
    let text = String::from_utf8_lossy(&received).to_string();
    match status_code {
        Some(code) => Ok((code, text)),
        None => Err(if text.trim().is_empty() {
            "服务端未返回 HTTP 响应".to_string()
        } else {
            format!("无法解析握手响应: {}", text.chars().take(120).collect::<String>())
        }),
    }
}

async fn ws_probe(url: String) -> (u16, String, bool, Option<String>) {
    tokio::task::spawn_blocking(move || {
        let target = match parse_ws_target(&url) {
            Ok(t) => t,
            Err(err) => return (0, String::new(), false, Some(err)),
        };
        match ws_handshake(&target, PROBE_TIMEOUT) {
            Ok((code, text)) => {
                let ok = code == 101 || text.to_lowercase().contains("sec-websocket-accept");
                (code, text, ok, None)
            }
            Err(err) => (0, String::new(), false, Some(err)),
        }
    })
    .await
    .unwrap_or((0, String::new(), false, Some("WebSocket 探测任务异常".to_string())))
}

struct CapCtx<'a> {
    client: &'a reqwest::Client,
    base_url: &'a str,
    models_ok: bool,
    models_status: u16,
    models: &'a [String],
    exe_path: &'a str,
    help_flag: &'a str,
    help_text: Option<&'a str>,
}

async fn check_capability(ctx: &CapCtx<'_>, capability: &EngineCapability) -> CapabilityCheckResult {
    let method = capability.probe_method.trim().to_uppercase();
    let endpoint = capability.endpoint_path.trim().to_string();
    let mut result = CapabilityCheckResult {
        capability_id: capability.id.clone(),
        status: "unknown".to_string(),
        checked_at: now_iso8601_utc(),
        ..Default::default()
    };

    match method.as_str() {
        "MANUAL" => {
            result.status = "manual".to_string();
            result.evidence = if capability.evidence.trim().is_empty() {
                "手动确认项：请在填写地址后自行验证".to_string()
            } else {
                capability.evidence.clone()
            };
        }
        "WS" => {
            if !is_http_url(ctx.base_url) {
                result.evidence = "尚未配置服务地址".to_string();
                return result;
            }
            let url = join_url(ctx.base_url, &endpoint);
            let t0 = Instant::now();
            let (status, _text, ok, err) = ws_probe(url).await;
            result.latency_ms = t0.elapsed().as_millis() as u64;
            result.http_status = status;
            if ok {
                result.status = "confirmed".to_string();
                result.confirmed = true;
                result.evidence = format!("WebSocket 握手成功 HTTP {status} · {}ms", result.latency_ms);
            } else {
                result.status = "failed".to_string();
                result.evidence = if status == 404 {
                    "WS 路由不存在（HTTP 404）".to_string()
                } else if status == 0 {
                    "无法建立 WebSocket 连接".to_string()
                } else {
                    format!("WebSocket 握手失败 HTTP {status}")
                };
                result.error = err;
            }
        }
        "GET" | "OPTIONS" => {
            if !is_http_url(ctx.base_url) {
                result.evidence = "尚未配置服务地址".to_string();
                return result;
            }
            let url = join_url(ctx.base_url, &endpoint);
            let probe = http_probe(ctx.client, &url, &method, None).await;
            result.latency_ms = probe.latency_ms;
            result.http_status = probe.status;
            if probe.error.is_some() {
                result.status = "failed".to_string();
                result.evidence = "连接失败".to_string();
                result.error = probe.error;
            } else if probe.status == 404 || (probe.status == 405 && method == "GET") {
                result.status = "failed".to_string();
                result.evidence = format!("路由不存在 HTTP {}", probe.status);
            } else if probe.status < 400 {
                result.status = "confirmed".to_string();
                result.confirmed = true;
                result.evidence = format!("HTTP {} · {}ms", probe.status, probe.latency_ms);
            } else {
                result.status = "failed".to_string();
                result.evidence = format!("HTTP {}", probe.status);
            }
        }
        "POST" => {
            if !is_http_url(ctx.base_url) {
                result.evidence = "尚未配置服务地址".to_string();
                return result;
            }
            let url = join_url(ctx.base_url, &endpoint);
            let json_body = serde_json::from_str::<serde_json::Value>(capability.probe_payload.trim()).ok();
            let t0 = Instant::now();
            let probe = if json_body.is_some() {
                http_probe(ctx.client, &url, "POST", json_body).await
            } else {
                let opt = http_probe(ctx.client, &url, "OPTIONS", None).await;
                if opt.error.is_none() && (opt.status < 400 || opt.status == 405) {
                    opt
                } else {
                    http_probe(ctx.client, &url, "POST", Some(serde_json::json!({}))).await
                }
            };
            result.latency_ms = t0.elapsed().as_millis() as u64;
            result.http_status = probe.status;
            match probe.error {
                Some(err) => {
                    result.status = "failed".to_string();
                    result.evidence = "连接失败，路由不可达".to_string();
                    result.error = Some(err);
                }
                None => {
                    let st = probe.status;
                    if (200..300).contains(&st) || matches!(st, 400 | 415 | 422) {
                        result.status = "confirmed".to_string();
                        result.confirmed = true;
                        result.evidence = format!("路由已确认 HTTP {st} · {}ms", result.latency_ms);
                    } else if st == 404 || st == 405 {
                        result.status = "failed".to_string();
                        result.evidence = format!("路由不存在 HTTP {st}");
                    } else {
                        result.status = "failed".to_string();
                        result.evidence = format!("HTTP {st}");
                    }
                }
            }
        }
        "MODELS" => {
            let keyword = capability.probe_payload.trim().to_lowercase();
            if !ctx.models_ok {
                result.status = "failed".to_string();
                result.http_status = ctx.models_status;
                result.evidence = if ctx.models_status == 0 {
                    "模型接口不可达".to_string()
                } else {
                    format!("模型接口异常 HTTP {}", ctx.models_status)
                };
            } else if keyword.is_empty() {
                if ctx.models.is_empty() {
                    result.status = "failed".to_string();
                    result.evidence = "模型清单为空".to_string();
                } else {
                    result.status = "confirmed".to_string();
                    result.confirmed = true;
                    result.evidence = format!("发现 {} 个模型", ctx.models.len());
                }
            } else if ctx.models.iter().any(|m| m.to_lowercase().contains(&keyword)) {
                result.status = "confirmed".to_string();
                result.confirmed = true;
                result.evidence = format!("模型清单匹配关键字「{}」", capability.probe_payload.trim());
            } else {
                result.status = "failed".to_string();
                result.evidence = format!("模型清单未匹配关键字「{}」", capability.probe_payload.trim());
            }
        }
        "CLI" => {
            let exe = Path::new(ctx.exe_path);
            if ctx.exe_path.trim().is_empty() || !exe.exists() {
                result.status = "failed".to_string();
                result.evidence = "未找到可执行文件".to_string();
                result.error = Some(format!("未找到: {}", ctx.exe_path));
                return result;
            }
            let keywords: Vec<String> = [endpoint, capability.probe_payload.trim().to_string()]
                .into_iter()
                .filter(|k| !k.is_empty())
                .collect();
            if keywords.is_empty() {
                result.status = "confirmed".to_string();
                result.confirmed = true;
                result.evidence = "可执行文件存在".to_string();
                return result;
            }
            match ctx.help_text {
                Some(help) => {
                    let lower = help.to_lowercase();
                    if keywords.iter().all(|k| lower.contains(&k.to_lowercase())) {
                        result.status = "confirmed".to_string();
                        result.confirmed = true;
                        result.evidence = format!("--help 中包含 {}", keywords.join(" / "));
                    } else {
                        result.status = "failed".to_string();
                        result.evidence = format!("--help 中未找到 {}", keywords.join(" / "));
                    }
                }
                None => {
                    result.status = "manual".to_string();
                    result.evidence =
                        format!("可执行文件存在，但无法执行 {} 校验参数", ctx.help_flag);
                }
            }
        }
        _ => {
            result.status = "manual".to_string();
            result.evidence = format!("未知探测方式：{}", capability.probe_method);
        }
    }

    result
}

#[tauri::command]
pub async fn probe_engine_and_capabilities(
    client: State<'_, reqwest::Client>,
    engine: BackendEngine,
) -> Result<EngineProbeReport, String> {
    let client = client.inner().clone();
    let mut report = EngineProbeReport {
        engine_id: engine.id.clone(),
        detected_version: engine.version.clone(),
        ..Default::default()
    };

    let base_url = engine.base_url.trim().to_string();
    let mut models_ok = false;
    let mut models_status = 0u16;
    let mut discovered: Vec<String> = Vec::new();
    let mut snippet = String::new();
    let mut health_status = 0u16;
    let t0 = Instant::now();

    if is_http_url(&base_url) {
        let health_url = join_url(&base_url, &engine.health_path);
        let models_url = join_url(&base_url, &engine.models_path);
        let health = http_probe(&client, &health_url, "GET", None).await;
        let models = http_probe(&client, &models_url, "GET", None).await;

        health_status = health.status;
        snippet = health.body.chars().take(240).collect::<String>().trim().to_string();
        if snippet.is_empty() {
            snippet = models.body.chars().take(240).collect::<String>().trim().to_string();
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&health.body) {
            let v = extract_version_field(&value);
            if !v.is_empty() && engine.integration_mode == "external-port" {
                report.detected_version = v;
            }
        }

        models_status = models.status;
        if models.error.is_none() && (200..300).contains(&models.status) {
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&models.body) {
                discovered = extract_models(&value);
                let v = extract_version_field(&value);
                if report.detected_version.trim().is_empty() && !v.is_empty() {
                    report.detected_version = v;
                }
            }
            models_ok = true;
        }

        report.online = health.error.is_none() && (health.status < 500 || models_ok);
        if health.error.is_some() && !models_ok {
            report.error = health.error.clone();
            report.online = false;
        }
    } else {
        let exe = Path::new(engine.executable_path.trim());
        let exe_ok = !engine.executable_path.trim().is_empty() && exe.exists();
        report.online = exe_ok;
        report.error = if exe_ok {
            None
        } else if engine.base_url.trim().is_empty() {
            Some("尚未配置服务地址，且未找到本地可执行文件".to_string())
        } else {
            Some("服务地址必须以 http:// 或 https:// 开头".to_string())
        };
    }

    report.health_status = health_status;
    report.discovered_models = discovered.clone();
    report.snippet = snippet;
    report.latency_ms = t0.elapsed().as_millis() as u64;

    let help_text = if engine
        .capabilities
        .iter()
        .any(|c| c.probe_method.eq_ignore_ascii_case("CLI"))
    {
        let exe = PathBuf::from(engine.executable_path.trim());
        let help_flag = engine.help_flag.clone();
        tokio::task::spawn_blocking(move || cached_help_text(&exe, &help_flag))
            .await
            .ok()
            .flatten()
    } else {
        None
    };

    let ctx = CapCtx {
        client: &client,
        base_url: &base_url,
        models_ok,
        models_status,
        models: &discovered,
        exe_path: &engine.executable_path,
        help_flag: &engine.help_flag,
        help_text: help_text.as_deref(),
    };

    for capability in &engine.capabilities {
        report
            .capability_results
            .push(check_capability(&ctx, capability).await);
    }

    Ok(report)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn run_capability_verification(
    client: State<'_, reqwest::Client>,
    url: String,
    method: String,
    json_body: Option<serde_json::Value>,
    file_path: Option<String>,
    file_field: Option<String>,
    extra_form: Option<HashMap<String, String>>,
    script_path: Option<String>,
    timeout_secs: Option<u64>,
) -> Result<CapabilityVerificationResult, String> {
    let client = client.inner().clone();
    let target = url.trim().to_string();
    let verb = method.trim().to_uppercase();

    if verb == "WS" {
        if target.is_empty() {
            return Err("请提供 WebSocket 地址".to_string());
        }
        let t0 = Instant::now();
        let mut result = CapabilityVerificationResult {
            protocol: "WS".to_string(),
            ..Default::default()
        };
        match tokio::task::spawn_blocking(move || {
            let parsed = parse_ws_target(&target)?;
            ws_handshake(&parsed, Duration::from_millis(5000))
        })
        .await
        {
            Ok(Ok((status, text))) => {
                let upgraded = status == 101
                    || text.to_lowercase().contains("sec-websocket-accept")
                    || text.to_lowercase().contains("upgrade: websocket");
                result.ok = upgraded;
                result.status = status;
                result.latency_ms = t0.elapsed().as_millis() as u64;
                result.content_type = "websocket".to_string();
                result.text_output = text.chars().take(4000).collect();
                if !upgraded {
                    result.error = Some(format!("握手未升级（HTTP {status}）"));
                }
            }
            Ok(Err(err)) => {
                result.latency_ms = t0.elapsed().as_millis() as u64;
                result.error = Some(err);
            }
            Err(err) => {
                result.latency_ms = t0.elapsed().as_millis() as u64;
                result.error = Some(format!("WebSocket 校验任务异常: {err}"));
            }
        }
        return Ok(result);
    }

    if verb == "SCRIPT" {
        let script = script_path
            .as_deref()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .or_else(|| {
                file_path
                    .as_deref()
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
            })
            .ok_or_else(|| "请提供脚本路径".to_string())?;
        let input = file_path
            .as_deref()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty());
        let t0 = Instant::now();
        let out = tokio::task::spawn_blocking(move || {
            let script_path_buf = PathBuf::from(&script);
            if !script_path_buf.exists() {
                return Err(format!("未找到脚本文件: {script}"));
            }
            let mut args: Vec<String> = vec![
                "-NoProfile".to_string(),
                "-NonInteractive".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                script.clone(),
            ];
            if let Some(input) = input {
                args.push("-InputPath".to_string());
                args.push(input);
            }
            let out = run_command_capture(Path::new("powershell.exe"), &args, Duration::from_secs(300))?;
            if out.timed_out {
                return Err("脚本执行超时".to_string());
            }
            let text = if out.stdout.trim().is_empty() {
                out.stderr
            } else {
                out.stdout
            };
            Ok((out.success, text))
        })
        .await
        .map_err(|e| format!("脚本校验任务异常: {e}"))?;

        let mut result = CapabilityVerificationResult {
            protocol: "SCRIPT".to_string(),
            latency_ms: t0.elapsed().as_millis() as u64,
            ..Default::default()
        };
        match out {
            Ok((success, text)) => {
                result.ok = success;
                result.status = if success { 200 } else { 500 };
                result.text_output = text.chars().take(200_000).collect();
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&result.text_output) {
                    result.raw_json = Some(value);
                }
                if !success {
                    result.error = Some("脚本返回非零退出码".to_string());
                }
            }
            Err(err) => result.error = Some(err),
        }
        return Ok(result);
    }

    if target.is_empty() {
        return Err("请提供服务地址".to_string());
    }
    if !is_http_url(&target) {
        return Err("服务地址必须以 http:// 或 https:// 开头".to_string());
    }

    let timeout = Duration::from_secs(timeout_secs.unwrap_or(120).clamp(5, 900));
    let t0 = Instant::now();
    let mut result = CapabilityVerificationResult {
        protocol: verb.clone(),
        ..Default::default()
    };

    let response = match verb.as_str() {
        "GET" => client.get(&target).timeout(timeout).send().await,
        "POST_JSON" => {
            let body = json_body.unwrap_or_else(|| serde_json::json!({}));
            client.post(&target).json(&body).timeout(timeout).send().await
        }
        "POST_MULTIPART" => {
            let path = file_path
                .as_deref()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty())
                .ok_or_else(|| "请选择要上传的文件".to_string())?;
            let bytes = tokio::fs::read(&path)
                .await
                .map_err(|e| format!("读取文件失败: {e}"))?;
            let file_name = Path::new(&path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("upload.bin")
                .to_string();
            let field = file_field
                .as_deref()
                .map(|f| f.trim().to_string())
                .filter(|f| !f.is_empty())
                .unwrap_or_else(|| "file".to_string());
            let part = reqwest::multipart::Part::bytes(bytes).file_name(file_name);
            let mut form = reqwest::multipart::Form::new().part(field, part);
            if let Some(extra) = extra_form {
                for (key, value) in extra {
                    if !key.trim().is_empty() {
                        form = form.text(key, value);
                    }
                }
            }
            client.post(&target).multipart(form).timeout(timeout).send().await
        }
        other => {
            return Err(format!(
                "不支持的校验方式：{other}（可选 GET / POST_JSON / POST_MULTIPART / WS / SCRIPT）"
            ))
        }
    };

    let resp = match response {
        Ok(resp) => resp,
        Err(err) => {
            result.latency_ms = t0.elapsed().as_millis() as u64;
            result.error = Some(format!("请求失败: {err}"));
            return Ok(result);
        }
    };

    result.status = resp.status().as_u16();
    result.ok = resp.status().is_success();
    result.content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let content_type = result.content_type.to_lowercase();

    let is_binary = content_type.starts_with("audio/")
        || content_type.starts_with("application/octet-stream")
        || content_type.starts_with("video/");

    if is_binary {
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("读取二进制响应失败: {e}"))?;
        result.audio_base64 = Some(B64.encode(&bytes));
        result.audio_mime = Some(if result.content_type.trim().is_empty() {
            "audio/wav".to_string()
        } else {
            result.content_type.clone()
        });
        result.text_output = format!("<二进制音频 {} 字节>", bytes.len());
    } else {
        let text = resp.text().await.unwrap_or_default();
        result.text_output = text.chars().take(200_000).collect();
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&result.text_output) {
            result.raw_json = Some(value);
        }
    }

    result.latency_ms = t0.elapsed().as_millis() as u64;
    if !result.ok {
        result.error = Some(format!(
            "HTTP {}: {}",
            result.status,
            result.text_output.chars().take(200).collect::<String>()
        ));
    }
    Ok(result)
}

#[tauri::command]
pub async fn probe_endpoint(
    client: State<'_, reqwest::Client>,
    url: String,
) -> Result<ProbeResult, String> {
    let target = url.trim().to_string();
    if !is_http_url(&target) {
        return Ok(ProbeResult {
            ok: false,
            status: 0,
            latency_ms: 0,
            snippet: String::new(),
            error: Some("服务地址必须以 http:// 或 https:// 开头".to_string()),
        });
    }
    let t0 = Instant::now();
    match client.get(&target).timeout(PROBE_TIMEOUT).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let ok = resp.status().is_success();
            let text = resp.text().await.unwrap_or_default();
            Ok(ProbeResult {
                ok,
                status,
                latency_ms: t0.elapsed().as_millis() as u64,
                snippet: text.chars().take(160).collect(),
                error: if ok { None } else { Some(format!("HTTP {status}")) },
            })
        }
        Err(err) => Ok(ProbeResult {
            ok: false,
            status: 0,
            latency_ms: t0.elapsed().as_millis() as u64,
            snippet: String::new(),
            error: Some(err.to_string()),
        }),
    }
}

#[tauri::command]
pub async fn http_post_json(
    client: State<'_, reqwest::Client>,
    url: String,
    body: serde_json::Value,
    timeout_secs: Option<u64>,
) -> Result<HttpJsonResult, String> {
    let target = url.trim().to_string();
    let timeout = Duration::from_secs(timeout_secs.unwrap_or(180).clamp(5, 600));
    let resp = client
        .post(&target)
        .json(&body)
        .timeout(timeout)
        .send()
        .await
        .map_err(|e| format!("请求目标端口失败: {e}"))?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let json = serde_json::from_str::<serde_json::Value>(&text)
        .unwrap_or_else(|_| serde_json::json!({ "raw": text }));
    Ok(HttpJsonResult { status, body: json })
}
