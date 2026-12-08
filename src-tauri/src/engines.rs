//! 通用后端引擎发现 / 探测 / CLI 内省 / 能力校验。
//!
//! 本模块不含任何硬编码的用户路径或引擎版本号：
//! 所有路径均从 `resolve_gateway_paths(&settings)` 推导出的工作区根目录
//! （包含 `runtime/` 的祖先目录）动态拼装，版本号一律从磁盘目录名 /
//! `--version` 输出 / `VERSION` 文件中读取。

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::State;

use crate::settings::{AppSettings, BackendEngine, EngineCapability};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
const CLI_TIMEOUT: Duration = Duration::from_millis(6000);

// ===========================================================================
// 基础数据结构
// ===========================================================================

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
            checked_at: now_iso8601_utc(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

impl Default for EngineProbeReport {
    fn default() -> Self {
        Self {
            engine_id: String::new(),
            online: false,
            latency_ms: 0,
            health_status: 0,
            detected_version: String::new(),
            discovered_models: Vec::new(),
            snippet: String::new(),
            error: None,
            capability_results: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliFlagSpec {
    pub flag: String,
    pub short_flag: Option<String>,
    pub value_hint: Option<String>,
    pub choices: Vec<String>,
    pub is_boolean: bool,
    pub default_value: Option<String>,
    pub section: String,
    pub description: String,
}

impl Default for CliFlagSpec {
    fn default() -> Self {
        Self {
            flag: String::new(),
            short_flag: None,
            value_hint: None,
            choices: Vec::new(),
            is_boolean: false,
            default_value: None,
            section: String::new(),
            description: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineIntrospectionResult {
    pub ok: bool,
    pub version_text: String,
    pub raw_help: String,
    pub flags: Vec<CliFlagSpec>,
    pub error: Option<String>,
}

impl Default for EngineIntrospectionResult {
    fn default() -> Self {
        Self {
            ok: false,
            version_text: String::new(),
            raw_help: String::new(),
            flags: Vec::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

impl Default for CapabilityVerificationResult {
    fn default() -> Self {
        Self {
            ok: false,
            protocol: String::new(),
            status: 0,
            latency_ms: 0,
            content_type: String::new(),
            text_output: String::new(),
            raw_json: None,
            audio_base64: None,
            audio_mime: None,
            error: None,
        }
    }
}

// ===========================================================================
// 小工具：时间 / 版本比较
// ===========================================================================

fn now_iso8601_utc() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 从 `0.1.70-windows-x86_64-cuda-cuda13` 之类的目录名中提取纯版本号。
fn version_from_dir_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_digit() {
            out.push(ch);
        } else if ch == '.' && !out.is_empty() {
            out.push('.');
        } else {
            break;
        }
    }
    out.trim_end_matches('.').to_string()
}

fn version_key(v: &str) -> Vec<u32> {
    v.split('.')
        .map(|p| p.trim().parse::<u32>().unwrap_or(0))
        .collect()
}

fn compare_version(a: &str, b: &str) -> std::cmp::Ordering {
    let (ka, kb) = (version_key(a), version_key(b));
    let n = ka.len().max(kb.len());
    for i in 0..n {
        let (x, y) = (
            ka.get(i).copied().unwrap_or(0),
            kb.get(i).copied().unwrap_or(0),
        );
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

/// 读取目录下所有「版本目录」，按版本升序返回。
fn version_dirs(base: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let Ok(entries) = std::fs::read_dir(base) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let ver = version_from_dir_name(&name);
        if ver.is_empty() {
            continue;
        }
        out.push((ver, path));
    }
    out.sort_by(|a, b| compare_version(&a.0, &b.0));
    out
}

fn s(p: &Path) -> String {
    crate::settings::clean_win_verbatim(p.to_path_buf())
}

/// 在目录内浅层查找指定文件名（不递归，避免扫描模型目录）。
fn find_file(dir: &Path, names: &[&str]) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let lowered: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if lowered.iter().any(|n| n == &name) {
            return Some(path);
        }
    }
    None
}

fn subdirs(base: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(base) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.push(path);
        }
    }
    out.sort();
    out
}

// ===========================================================================
// 外部命令执行（带超时 / 无窗口）
// ===========================================================================

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
struct CmdOutput {
    success: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

fn build_command(program: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// 执行外部命令并在超时后强制结束整个进程树。
fn run_command_capture(program: &Path, args: &[String], timeout: Duration) -> Result<CmdOutput, String> {
    let mut cmd = build_command(program, args);
    let child = cmd
        .spawn()
        .map_err(|e| format!("启动进程失败（{}）：{e}", program.display()))?;
    let pid = child.id();

    let (tx, rx) = std::sync::mpsc::channel::<(bool, Option<i32>, Vec<u8>, Vec<u8>)>();
    std::thread::spawn(move || {
        match child.wait_with_output() {
            Ok(out) => {
                let _ = tx.send((
                    out.status.success(),
                    out.status.code(),
                    out.stdout,
                    out.stderr,
                ));
            }
            Err(_) => {
                let _ = tx.send((false, None, Vec::new(), Vec::new()));
            }
        }
    });

    match rx.recv_timeout(timeout) {
        Ok((success, code, stdout, stderr)) => Ok(CmdOutput {
            success,
            code,
            stdout: String::from_utf8_lossy(&stdout).to_string(),
            stderr: String::from_utf8_lossy(&stderr).to_string(),
            timed_out: false,
        }),
        Err(_) => {
            let _ = kill_process_tree(pid);
            Ok(CmdOutput {
                success: false,
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: true,
            })
        }
    }
}

fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/f", "/t", "/pid", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
    }
}

fn first_meaningful_line(text: &str) -> String {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        return trimmed.chars().take(160).collect();
    }
    String::new()
}

fn version_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn help_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 快速探测可执行文件版本（进程内缓存，避免状态轮询反复启动子进程）。
fn quick_exe_version(exe: &Path) -> String {
    if !exe.exists() {
        return String::new();
    }
    let key = s(exe).to_lowercase();
    if let Ok(guard) = version_cache().lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let mut found = String::new();
    for flag in ["--version", "-version", "-v"] {
        let args = vec![flag.to_string()];
        if let Ok(out) = run_command_capture(exe, &args, Duration::from_millis(1800)) {
            if out.timed_out {
                break;
            }
            let line = first_meaningful_line(&format!("{}\n{}", out.stdout, out.stderr));
            if !line.is_empty() && out.success {
                found = line;
                break;
            }
            if found.is_empty() && !line.is_empty() {
                found = line;
            }
        }
    }
    if let Ok(mut guard) = version_cache().lock() {
        guard.insert(key, found.clone());
    }
    found
}

fn cached_help_text(exe: &Path, help_flag: &str) -> Option<String> {
    if !exe.exists() {
        return None;
    }
    let key = format!("{}::{}", s(exe).to_lowercase(), help_flag);
    if let Ok(guard) = help_cache().lock() {
        if let Some(hit) = guard.get(&key) {
            return Some(hit.clone());
        }
    }
    let args = vec![help_flag.to_string()];
    let out = run_command_capture(exe, &args, CLI_TIMEOUT).ok()?;
    let mut text = String::new();
    if !out.timed_out {
        text.push_str(&out.stdout);
        if text.trim().is_empty() {
            text.push_str(&out.stderr);
        }
    }
    if text.trim().is_empty() {
        return None;
    }
    if let Ok(mut guard) = help_cache().lock() {
        guard.insert(key, text.clone());
    }
    Some(text)
}

// ===========================================================================
// 本地引擎动态发现
// ===========================================================================

fn cap(
    id: &str,
    name: &str,
    category: &str,
    endpoint_path: &str,
    probe_method: &str,
    probe_payload: &str,
) -> EngineCapability {
    EngineCapability {
        id: id.to_string(),
        name: name.to_string(),
        category: category.to_string(),
        endpoint_path: endpoint_path.to_string(),
        probe_method: probe_method.to_string(),
        probe_payload: probe_payload.to_string(),
        confirmed: false,
        status: "unknown".to_string(),
        evidence: String::new(),
        last_checked_at: String::new(),
    }
}

/// 依据当前设置动态扫描 `runtime/` 下的本地引擎。
/// 任何目录缺失都只会跳过对应引擎，绝不 panic、绝不报错。
pub fn discover_local_engines_with_settings(settings: &AppSettings) -> Vec<BackendEngine> {
    let mut engines: Vec<BackendEngine> = Vec::new();
    let Some(root) = crate::settings::resolve_workspace_root(settings) else {
        return engines;
    };
    let runtime = root.join("runtime");
    if !runtime.is_dir() {
        return engines;
    }
    let gateway_base = crate::gateway::listen_to_base_url(&settings.gateway.listen_addr);

    // ---------------- NInfer ----------------
    let ninfer_dir = runtime.join("ninfer");
    let ninfer_exe = find_file(&ninfer_dir, &["ninfer-serve.exe", "ninfer.exe", "ninfer-serve"])
        .or_else(|| {
            subdirs(&runtime)
                .into_iter()
                .find_map(|d| find_file(&d, &["ninfer-serve.exe"]))
        });
    if let Some(exe) = ninfer_exe {
        let version = quick_exe_version(&exe);
        engines.push(BackendEngine {
            id: "ninfer".to_string(),
            name: "NInfer 推理引擎".to_string(),
            engine_family: "NInfer".to_string(),
            version,
            integration_mode: "managed-process".to_string(),
            config_style: "cli-args".to_string(),
            executable_path: s(&exe),
            wrapper_script_path: String::new(),
            working_dir: s(&ninfer_dir),
            config_dir: String::new(),
            base_url: gateway_base.clone(),
            health_path: "/health".to_string(),
            models_path: "/v1/models".to_string(),
            help_flag: "--help".to_string(),
            version_flag: "--version".to_string(),
            default_check_endpoint: "/v1/models".to_string(),
            cmd_template: "\"{exe}\" --host {host} --port {port} --model {model}".to_string(),
            env_defaults: HashMap::new(),
            capabilities: vec![
                cap(
                    "ninfer-text",
                    "文本对话",
                    "text",
                    "/v1/chat/completions",
                    "POST",
                    "",
                ),
                cap(
                    "ninfer-translate",
                    "多语翻译",
                    "translate",
                    "/v1/chat/completions",
                    "POST",
                    "",
                ),
                cap("ninfer-vision", "视觉理解", "vision", "--vision", "CLI", "vision"),
            ],
            enabled: true,
            notes: "由 TensorPortal 原生网关托管启动；文本/翻译走 OpenAI 与 Anthropic 兼容路由，视觉能力由 CLI 参数开关确认。"
                .to_string(),
        });
    }

    // ---------------- Strata / strata-inkling ----------------
    let strata_root = runtime.join("strata");
    if strata_root.is_dir() {
        let control_dirs = version_dirs(&strata_root.join("components").join("control"));
        let engine_dirs = version_dirs(&strata_root.join("components").join("engine"));
        let inkling_dirs = version_dirs(
            &strata_root
                .join("components")
                .join("shapes")
                .join("inkling2")
                .join("engine"),
        );

        let control = control_dirs.last().cloned();
        let engine_dir = engine_dirs.last().cloned();
        let inkling = inkling_dirs.last().cloned();

        let _python = control
            .as_ref()
            .map(|(_, p)| p.join("python").join("python.exe"))
            .filter(|p| p.exists());
        let server = control
            .as_ref()
            .map(|(_, p)| p.join("serve").join("server.py"))
            .filter(|p| p.exists());
        let config_dir = strata_root.join("config");

        let strata_exe = engine_dir
            .as_ref()
            .and_then(|(_, p)| find_file(p, &["strata.exe"]))
            .or_else(|| find_file(&strata_root, &["strata-desktop.exe"]));

        let strata_version = engine_dir
            .as_ref()
            .map(|(v, _)| v.clone())
            .or_else(|| control.as_ref().map(|(v, _)| v.clone()))
            .unwrap_or_default();

        if strata_exe.is_some() || server.is_some() {
            let exe_path = strata_exe.as_ref().map(|p| s(p)).unwrap_or_default();
            let wrapper = server.as_ref().map(|p| s(p)).unwrap_or_default();
            engines.push(BackendEngine {
                id: "strata".to_string(),
                name: "Strata 引擎".to_string(),
                engine_family: "Strata".to_string(),
                version: strata_version,
                integration_mode: "managed-process".to_string(),
                config_style: "json-config".to_string(),
                executable_path: exe_path,
                wrapper_script_path: wrapper,
                working_dir: engine_dir
                    .as_ref()
                    .map(|(_, p)| s(p))
                    .unwrap_or_else(|| s(&strata_root)),
                config_dir: s(&config_dir),
                base_url: gateway_base.clone(),
                health_path: "/health".to_string(),
                models_path: "/v1/models".to_string(),
                help_flag: "--help".to_string(),
                version_flag: "--version".to_string(),
                default_check_endpoint: "/v1/models".to_string(),
                cmd_template:
                    "\"{python}\" \"{server}\" --config {config} --port {port}".to_string(),
                env_defaults: HashMap::new(),
                capabilities: vec![
                    cap(
                        "strata-text",
                        "文本对话",
                        "text",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                    cap(
                        "strata-translate",
                        "多语翻译",
                        "translate",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                    cap(
                        "strata-vision",
                        "视觉理解",
                        "vision",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                ],
                enabled: true,
                notes: "Python 服务托管 + JSON 运行配置；模型清单来自 /v1/models。".to_string(),
            });
        }

        let inkling_exe = inkling
            .as_ref()
            .and_then(|(_, p)| find_file(p, &["strata-inkling.exe"]));
        if let Some(exe) = inkling_exe {
            engines.push(BackendEngine {
                id: "strata-inkling".to_string(),
                name: "Strata Inkling 引擎".to_string(),
                engine_family: "strata-inkling".to_string(),
                version: inkling
                    .as_ref()
                    .map(|(v, _)| v.clone())
                    .unwrap_or_default(),
                integration_mode: "managed-process".to_string(),
                config_style: "json-config".to_string(),
                executable_path: s(&exe),
                wrapper_script_path: server.as_ref().map(|p| s(p)).unwrap_or_default(),
                working_dir: inkling
                    .as_ref()
                    .map(|(_, p)| s(p))
                    .unwrap_or_else(|| s(&strata_root)),
                config_dir: s(&config_dir),
                base_url: gateway_base.clone(),
                health_path: "/health".to_string(),
                models_path: "/v1/models".to_string(),
                help_flag: "--help".to_string(),
                version_flag: "--version".to_string(),
                default_check_endpoint: "/v1/models".to_string(),
                cmd_template: "\"{exe}\" --config {config} --port {port}".to_string(),
                env_defaults: HashMap::new(),
                capabilities: vec![
                    cap(
                        "inkling-text",
                        "文本对话",
                        "text",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                    cap(
                        "inkling-vision",
                        "视觉理解",
                        "vision",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                ],
                enabled: true,
                notes: "Inkling 形态专用引擎，复用 Strata 控制面配置目录。".to_string(),
            });
        }
    }

    // ---------------- PolyStrata ----------------
    let poly_root = runtime.join("polystrata");
    if poly_root.is_dir() {
        let worker = find_file(
            &poly_root.join("workers").join("polystrata"),
            &["strata-poly.exe"],
        );
        let python = poly_root.join("runtime").join("python").join("python.exe");
        let server = poly_root
            .join("backends")
            .join("polystrata")
            .join("serve")
            .join("server.py");
        let config_dir = poly_root.join("config");

        let version = std::fs::read_to_string(poly_root.join("VERSION"))
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_default();

        if worker.is_some() || server.exists() {
            engines.push(BackendEngine {
                id: "polystrata".to_string(),
                name: "PolyStrata 多后端引擎".to_string(),
                engine_family: "PolyStrata".to_string(),
                version,
                integration_mode: "managed-process".to_string(),
                config_style: "json-config".to_string(),
                executable_path: worker.as_ref().map(|p| s(p)).unwrap_or_default(),
                wrapper_script_path: if server.exists() { s(&server) } else { String::new() },
                working_dir: if python.exists() {
                    s(python.parent().unwrap_or(&poly_root))
                } else {
                    s(&poly_root)
                },
                config_dir: s(&config_dir),
                base_url: gateway_base.clone(),
                health_path: "/health".to_string(),
                models_path: "/v1/models".to_string(),
                help_flag: "--help".to_string(),
                version_flag: "--version".to_string(),
                default_check_endpoint: "/v1/models".to_string(),
                cmd_template:
                    "\"{python}\" \"{server}\" --config {config} --port {port}".to_string(),
                env_defaults: HashMap::new(),
                capabilities: vec![
                    cap(
                        "poly-text",
                        "文本对话",
                        "text",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                    cap(
                        "poly-translate",
                        "多语翻译",
                        "translate",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                    cap(
                        "poly-vision",
                        "视觉理解",
                        "vision",
                        "/v1/chat/completions",
                        "POST",
                        "",
                    ),
                ],
                enabled: true,
                notes: "多后端调度（NInfer / PolyStrata 工作进程），配置为 JSON。".to_string(),
            });
        }
    }

    // ---------------- llama.cpp（llama-bXXXXX-*） ----------------
    for dir in subdirs(&runtime) {
        let dir_name = dir
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !dir_name.starts_with("llama-b") && !dir_name.starts_with("llama.cpp") {
            continue;
        }
        let Some(server_exe) = find_file(&dir, &["llama-server.exe"]) else {
            continue;
        };
        let version = dir_name
            .trim_start_matches("llama-b")
            .split('-')
            .next()
            .unwrap_or("")
            .to_string();
        engines.push(BackendEngine {
            id: format!("llama-cpp-{}", dir_name.replace(['.', ' '], "-")),
            name: "llama.cpp 服务".to_string(),
            engine_family: "llama.cpp".to_string(),
            version,
            integration_mode: "managed-process".to_string(),
            config_style: "cli-args".to_string(),
            executable_path: s(&server_exe),
            wrapper_script_path: String::new(),
            working_dir: s(&dir),
            config_dir: String::new(),
            base_url: gateway_base.clone(),
            health_path: "/health".to_string(),
            models_path: "/v1/models".to_string(),
            help_flag: "--help".to_string(),
            version_flag: "--version".to_string(),
            default_check_endpoint: "/v1/models".to_string(),
            cmd_template: "\"{exe}\" --host {host} --port {port} --model {model}".to_string(),
            env_defaults: HashMap::new(),
            capabilities: vec![
                cap(
                    "llama-text",
                    "文本对话",
                    "text",
                    "/v1/chat/completions",
                    "POST",
                    "",
                ),
                cap(
                    "llama-embedding",
                    "向量嵌入",
                    "embedding",
                    "/v1/embeddings",
                    "POST",
                    "",
                ),
            ],
            enabled: true,
            notes: "llama.cpp server，可通过 --help 内省全部 CLI 参数。".to_string(),
        });
        break;
    }

    // ---------------- audio.cpp ----------------
    let audio_root = runtime.join("audiocpp");
    if audio_root.is_dir() {
        if let Some(server_exe) = find_file(&audio_root, &["audiocpp_server.exe"]) {
            engines.push(BackendEngine {
                id: "audiocpp".to_string(),
                name: "audio.cpp 音频引擎".to_string(),
                engine_family: "audio.cpp".to_string(),
                version: String::new(),
                integration_mode: "external-port".to_string(),
                config_style: "json-config".to_string(),
                executable_path: s(&server_exe),
                wrapper_script_path: String::new(),
                working_dir: s(&audio_root),
                config_dir: s(&audio_root.join("model_specs")),
                base_url: String::new(),
                health_path: "/health".to_string(),
                models_path: "/v1/models".to_string(),
                help_flag: "--help".to_string(),
                version_flag: "--version".to_string(),
                default_check_endpoint: "/v1/models".to_string(),
                cmd_template: "\"{exe}\" --model {model} --port {port}".to_string(),
                env_defaults: HashMap::new(),
                capabilities: vec![
                    cap("audiocpp-asr", "语音识别", "asr", "/inference", "POST", ""),
                    cap(
                        "audiocpp-asr-http",
                        "语音识别（OpenAI 兼容）",
                        "asr",
                        "/v1/audio/transcriptions",
                        "POST",
                        "",
                    ),
                    cap(
                        "audiocpp-asr-stream",
                        "流式语音识别",
                        "asr-stream",
                        "/ws",
                        "WS",
                        "",
                    ),
                    cap(
                        "audiocpp-tts",
                        "语音合成",
                        "tts",
                        "/v1/audio/speech",
                        "POST",
                        "",
                    ),
                ],
                enabled: true,
                notes: "外部端口模式：请填写实际服务地址后再探测（模型清单见 model_specs/）。"
                    .to_string(),
            });
        }
    }

    // ---------------- 本地 STT 脚本 ----------------
    let stt_root = runtime.join("stt");
    if let Some(script) = find_file(&stt_root, &["qwen3_asr.ps1"]) {
        engines.push(BackendEngine {
            id: "stt-qwen3".to_string(),
            name: "本地语音识别（Qwen3-ASR 脚本）".to_string(),
            engine_family: "Custom".to_string(),
            version: String::new(),
            integration_mode: "managed-process".to_string(),
            config_style: "cli-args".to_string(),
            executable_path: s(&script),
            wrapper_script_path: s(&script),
            working_dir: s(&stt_root),
            config_dir: String::new(),
            base_url: String::new(),
            health_path: String::new(),
            models_path: String::new(),
            help_flag: "--help".to_string(),
            version_flag: "--version".to_string(),
            default_check_endpoint: String::new(),
            cmd_template:
                "powershell.exe -NoProfile -ExecutionPolicy Bypass -File \"{exe}\" -InputPath {input}"
                    .to_string(),
            env_defaults: HashMap::new(),
            capabilities: vec![cap("stt-script", "脚本语音识别", "asr", "", "CLI", "")],
            enabled: true,
            notes: "脚本模式：通过 PowerShell -InputPath 直接转写本地音视频文件。".to_string(),
        });
    }

    engines
}

#[tauri::command]
pub async fn discover_local_engines() -> Result<Vec<BackendEngine>, String> {
    let settings = tokio::task::spawn_blocking(crate::settings::load_settings_sync)
        .await
        .map_err(|e| format!("读取本地设置失败: {e}"))?;
    Ok(discover_local_engines_with_settings(&settings))
}

// ===========================================================================
// CLI 内省
// ===========================================================================

fn strip_ansi(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if ch == '\r' {
            continue;
        }
        out.push(ch);
    }
    out
}

fn is_section_heading(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.starts_with('-') {
        return false;
    }
    let chars = t.chars().count();
    if chars > 64 {
        return false;
    }
    if t.ends_with(':') {
        let words = t.split_whitespace().count();
        return words <= 8;
    }
    // 全大写标题（如 "GENERATION FLAGS"）
    let letters: Vec<char> = t.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 3 {
        return false;
    }
    letters.iter().all(|c| c.is_uppercase())
}

fn looks_like_value_hint(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() {
        return false;
    }
    if t.starts_with('<') {
        return true;
    }
    if t.contains('|') {
        return t
            .split('|')
            .all(|part| !part.trim().is_empty() && !part.trim().contains(' '));
    }
    // 单令牌大写占位符 / 数字
    if t.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let has_alpha = t.chars().any(|c| c.is_alphabetic());
    let ok_chars = t
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '-' | '/' | '.'));
    has_alpha && ok_chars
}

fn normalize_value_hint(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('<')
        .trim_end_matches('>')
        .trim()
        .to_string()
}

fn choices_from_hint(hint: &str) -> Vec<String> {
    if !hint.contains('|') {
        return Vec::new();
    }
    hint.split('|')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// 把 `--help` 文本解析为结构化 CLI 参数表。
pub fn parse_help_flags(raw_help: &str) -> Vec<CliFlagSpec> {
    let mut specs: Vec<CliFlagSpec> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut section = String::new();
    let mut last: Option<usize> = None;

    for raw_line in strip_ansi(raw_help).lines() {
        let line = raw_line.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if lower.starts_with("usage:") || lower.starts_with("usage :") {
            last = None;
            continue;
        }
        if !trimmed.starts_with('-') {
            if is_section_heading(trimmed) {
                section = trimmed.trim_end_matches(':').trim().to_string();
                last = None;
                continue;
            }
            // 多行描述续行：合并到上一个参数
            if let Some(idx) = last {
                let prev = &mut specs[idx];
                if prev.description.is_empty() {
                    prev.description = trimmed.to_string();
                } else {
                    prev.description.push(' ');
                    prev.description.push_str(trimmed);
                }
            }
            continue;
        }

        // 解析参数行
        let mut tokens = trimmed.split_whitespace().peekable();
        let mut flag: Option<String> = None;
        let mut short_flag: Option<String> = None;
        let mut hint: Option<String> = None;
        let mut description_parts: Vec<String> = Vec::new();

        while let Some(tok) = tokens.next() {
            let is_flag = tok.starts_with('-') && tok.chars().count() > 1;
            if is_flag {
                let mut part = tok.trim_end_matches(',').trim().to_string();
                if let Some(eq) = part.find('=') {
                    let (name, value) = part.split_at(eq);
                    if hint.is_none() {
                        hint = Some(normalize_value_hint(value.trim_start_matches('=')));
                    }
                    part = name.to_string();
                }
                if part.starts_with("--") {
                    if flag.is_none() {
                        flag = Some(part);
                    }
                } else if short_flag.is_none() {
                    short_flag = Some(part);
                }
                continue;
            }
            if hint.is_none() && looks_like_value_hint(tok) && description_parts.is_empty() {
                hint = Some(normalize_value_hint(tok));
                continue;
            }
            description_parts.push(tok.to_string());
            for rest in tokens.by_ref() {
                description_parts.push(rest.to_string());
            }
            break;
        }

        let Some(flag_name) = flag.or_else(|| short_flag.clone()) else {
            continue;
        };
        let mut description = description_parts.join(" ").trim().to_string();
        let default_value = extract_default_value(&description);
        if let Some(head) = strip_default_marker(&description) {
            description = head;
        }
        let choices = hint
            .as_deref()
            .map(choices_from_hint)
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| extract_choices_from_description(&description));

        let spec = CliFlagSpec {
            flag: flag_name.clone(),
            short_flag: short_flag.filter(|s| *s != flag_name),
            value_hint: hint.clone(),
            choices,
            is_boolean: hint.is_none(),
            default_value,
            section: section.clone(),
            description,
        };

        match index.get(&flag_name).copied() {
            Some(idx) => {
                // 去重：保留描述更完整的一条
                if spec.description.chars().count() > specs[idx].description.chars().count() {
                    specs[idx] = spec;
                }
                last = Some(idx);
            }
            None => {
                index.insert(flag_name, specs.len());
                specs.push(spec);
                last = Some(specs.len() - 1);
            }
        }
    }

    specs
}

/// 去掉描述尾部的 “(default: xxx)” 片段，保留正文说明。
fn strip_default_marker(description: &str) -> Option<String> {
    let lower = description.to_lowercase();
    let pos = lower.find("default")?;
    let head = description[..pos]
        .trim_end_matches(['(', '[', ' ', ',', ';'])
        .trim_end()
        .to_string();
    if head.is_empty() {
        None
    } else {
        Some(head)
    }
}

fn extract_default_value(description: &str) -> Option<String> {
    let lower = description.to_lowercase();
    let pos = lower.find("default")?;
    let tail = &description[pos..];
    let after = tail
        .split_once('=')
        .or_else(|| tail.split_once(':'))
        .map(|(_, v)| v)
        .unwrap_or("");
    let value: String = after
        .trim()
        .chars()
        .take_while(|c| !matches!(c, ',' | ')' | ';'))
        .collect();
    let value = value.replace('`', "").replace('\'', "").trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn extract_choices_from_description(description: &str) -> Vec<String> {
    // "one of: a, b, c" / "choices: a|b|c"
    let lower = description.to_lowercase();
    for marker in ["one of:", "choices:", "values:", "可选值：", "可选:"] {
        if let Some(pos) = lower.find(marker) {
            let tail = &description[pos + marker.len()..];
            let cleaned = tail
                .split(['.', '。', ';'])
                .next()
                .unwrap_or(tail)
                .trim()
                .to_string();
            let parts: Vec<String> = cleaned
                .split([',', '|', '/'])
                .map(|p| p.trim().trim_matches(['`', '\'']).to_string())
                .filter(|p| !p.is_empty() && p.chars().count() <= 24)
                .collect();
            if parts.len() >= 2 {
                return parts;
            }
        }
    }
    Vec::new()
}

fn run_introspection(
    executable_path: String,
    wrapper_script_path: Option<String>,
    help_flag: Option<String>,
    version_flag: Option<String>,
) -> EngineIntrospectionResult {
    let exe = PathBuf::from(executable_path.trim());
    let mut result = EngineIntrospectionResult::default();
    if executable_path.trim().is_empty() || !exe.exists() {
        result.error = Some(format!("未找到可执行的引擎文件: {}", exe.display()));
        return result;
    }

    let vflag = version_flag
        .as_deref()
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "--version".to_string());
    let hflag = help_flag
        .as_deref()
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "--help".to_string());

    let mut version_args = vec![vflag.clone()];
    if vflag != "--version" {
        version_args.push("--version".to_string());
    }
    for arg in version_args {
        let args = vec![arg.clone()];
        if let Ok(out) = run_command_capture(&exe, &args, CLI_TIMEOUT) {
            if out.timed_out {
                continue;
            }
            let text = first_meaningful_line(&format!("{}\n{}", out.stdout, out.stderr));
            if !text.is_empty() {
                result.version_text = text;
                break;
            }
        }
    }

    let mut help_attempts: Vec<(PathBuf, Vec<String>)> = vec![(exe.clone(), vec![hflag.clone()])];
    if let Some(wrapper) = wrapper_script_path
        .as_deref()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
    {
        let wrapper_path = PathBuf::from(&wrapper);
        let lower = wrapper.to_lowercase();
        if wrapper_path.exists() && (lower.ends_with(".py") || lower.ends_with(".exe")) {
            if lower.ends_with(".py") {
                if let Some(python) = find_local_python(&wrapper_path) {
                    help_attempts.push((python, vec![wrapper.clone(), hflag.clone()]));
                }
            } else {
                help_attempts.push((wrapper_path, vec![hflag.clone()]));
            }
        }
        if lower.ends_with(".py") {
            // `<exe> -B <wrapper> --help`：兼容以 python 可执行文件 + 脚本的形式
            help_attempts.push((
                exe.clone(),
                vec!["-B".to_string(), wrapper.clone(), hflag.clone()],
            ));
        }
    }

    let mut raw_help = String::new();
    for (program, args) in help_attempts {
        if let Ok(out) = run_command_capture(&program, &args, CLI_TIMEOUT) {
            if out.timed_out {
                continue;
            }
            let mut text = out.stdout.clone();
            if text.trim().is_empty() {
                text = out.stderr.clone();
            }
            if !text.trim().is_empty() {
                raw_help = text;
                break;
            }
        }
    }

    result.flags = parse_help_flags(&raw_help);
    result.raw_help = raw_help.chars().take(200_000).collect();
    result.ok = !result.flags.is_empty() || !result.raw_help.is_empty();
    if !result.ok {
        result.error = Some("未能获取 --help 输出，请检查可执行文件是否支持该参数".to_string());
    }
    result
}

/// 在脚本同级及祖先目录中寻找可用的便携版 python（不硬编码路径）。
fn find_local_python(script: &Path) -> Option<PathBuf> {
    let mut cur = script.parent().map(|p| p.to_path_buf());
    for _ in 0..8 {
        let dir = cur.clone()?;
        for candidate in [
            dir.join("python").join("python.exe"),
            dir.join("runtime").join("python").join("python.exe"),
        ] {
            if candidate.exists() {
                return Some(candidate);
            }
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    None
}

#[tauri::command]
pub async fn introspect_engine_cli(
    executable_path: String,
    wrapper_script_path: Option<String>,
    help_flag: Option<String>,
    version_flag: Option<String>,
) -> Result<EngineIntrospectionResult, String> {
    tokio::task::spawn_blocking(move || {
        run_introspection(executable_path, wrapper_script_path, help_flag, version_flag)
    })
    .await
    .map_err(|e| format!("CLI 内省任务异常: {e}"))
}

// ===========================================================================
// 探测：健康 / 模型 / 能力
// ===========================================================================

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
        req = req.header("content-type", "application/json").body(body.to_string());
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
    if let Some(arr) = value.get("data").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                out.push(id.to_string());
            } else if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                out.push(name.to_string());
            } else if let Some(raw) = item.as_str() {
                out.push(raw.to_string());
            }
        }
    }
    if let Some(arr) = value.get("models").and_then(|v| v.as_array()) {
        for item in arr {
            if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                out.push(name.to_string());
            } else if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                out.push(id.to_string());
            } else if let Some(raw) = item.as_str() {
                out.push(raw.to_string());
            }
        }
    }
    if out.is_empty() {
        if let Some(obj) = value.as_object() {
            // ComfyUI /object_info 之类：键名即可用模型节点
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

// ---- WebSocket（原生 TCP Upgrade 握手，无额外依赖） ----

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
    let (secure, rest) = if let Some(rest) = trimmed.strip_prefix("wss://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("ws://") {
        (false, rest)
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix("http://") {
        (false, rest)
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
    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("TCP 连接失败: {e}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));

    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        target.path, target.host, target.port
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("发送 WebSocket 握手失败: {e}"))?;
    stream.flush().ok();

    let mut buf = [0u8; 4096];
    let mut received = Vec::new();
    let mut status_code: Option<u16> = None;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                received.extend_from_slice(&buf[..n]);
                if status_code.is_none() {
                    if let Some(pos) = find_subsequence(&received, b"\r\n") {
                        let head = String::from_utf8_lossy(&received[..pos]).to_string();
                        let mut parts = head.split_whitespace();
                        let _proto = parts.next();
                        status_code = parts.next().and_then(|c| c.parse::<u16>().ok());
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

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

async fn ws_probe(url: String) -> (u16, String, bool, Option<String>) {
    tokio::task::spawn_blocking(move || -> (u16, String, bool, Option<String>) {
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

// ---- 单条能力检查 ----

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
        confirmed: false,
        latency_ms: 0,
        http_status: 0,
        evidence: String::new(),
        error: None,
        checked_at: now_iso8601_utc(),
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
                result.status = "unknown".to_string();
                result.evidence = "尚未配置服务地址".to_string();
                return result;
            }
            let url = join_url(ctx.base_url, &endpoint);
            let t0 = Instant::now();
            let (status, text, ok, err) = ws_probe(url).await;
            result.latency_ms = t0.elapsed().as_millis() as u64;
            result.http_status = status;
            if ok {
                result.status = "confirmed".to_string();
                result.confirmed = true;
                result.evidence = format!(
                    "WebSocket 握手成功 HTTP {} · {}ms",
                    status, result.latency_ms
                );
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
                let _ = text;
            }
        }
        "GET" | "OPTIONS" => {
            if !is_http_url(ctx.base_url) {
                result.status = "unknown".to_string();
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
            } else if probe.status == 404 || probe.status == 405 && method == "GET" {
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
                result.status = "unknown".to_string();
                result.evidence = "尚未配置服务地址".to_string();
                return result;
            }
            let url = join_url(ctx.base_url, &endpoint);
            let payload_text = capability.probe_payload.trim();
            let json_body = serde_json::from_str::<serde_json::Value>(payload_text).ok();
            let t0 = Instant::now();

            let probe = if json_body.is_some() {
                http_probe(ctx.client, &url, "POST", json_body).await
            } else {
                let opt = http_probe(ctx.client, &url, "OPTIONS", None).await;
                if opt.error.is_none() && (opt.status < 400 || opt.status == 405) {
                    opt
                } else {
                    http_probe(
                        ctx.client,
                        &url,
                        "POST",
                        Some(serde_json::json!({})),
                    )
                    .await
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
                    if (200..300).contains(&st) {
                        result.status = "confirmed".to_string();
                        result.confirmed = true;
                        result.evidence = format!("路由已确认 HTTP {st} · {}ms", result.latency_ms);
                    } else if st == 400 || st == 415 || st == 422 {
                        // 路由存在，仅拒绝了空测试体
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
            } else if ctx
                .models
                .iter()
                .any(|m| m.to_lowercase().contains(&keyword))
            {
                result.status = "confirmed".to_string();
                result.confirmed = true;
                result.evidence = format!("模型清单匹配关键字「{}」", capability.probe_payload.trim());
            } else {
                result.status = "failed".to_string();
                result.evidence = format!(
                    "模型清单未匹配关键字「{}」",
                    capability.probe_payload.trim()
                );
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
                    if keywords
                        .iter()
                        .all(|k| lower.contains(&k.to_lowercase()))
                    {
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
        ..Default::default()
    };
    report.detected_version = engine.version.clone();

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
        snippet = health
            .body
            .chars()
            .take(240)
            .collect::<String>()
            .trim()
            .to_string();
        if snippet.is_empty() {
            snippet = models
                .body
                .chars()
                .take(240)
                .collect::<String>()
                .trim()
                .to_string();
        }
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&health.body) {
            let v = extract_version_field(&value);
            if !v.is_empty() {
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
        // 托管进程但没有可探测的 HTTP 地址：用可执行文件是否存在来判断
        let exe = Path::new(engine.executable_path.trim());
        let exe_ok = !engine.executable_path.trim().is_empty() && exe.exists();
        report.online = exe_ok || models_ok;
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
        tokio::task::spawn_blocking(move || {
            cached_help_text(&exe, &help_flag)
        })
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

    for capability in engine.capabilities.iter() {
        report
            .capability_results
            .push(check_capability(&ctx, capability).await);
    }

    Ok(report)
}

// ===========================================================================
// 能力实测（真实请求）
// ===========================================================================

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
                out.stderr.clone()
            } else {
                out.stdout.clone()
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
            client
                .post(&target)
                .json(&body)
                .timeout(timeout)
                .send()
                .await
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
                    if key.trim().is_empty() {
                        continue;
                    }
                    form = form.text(key, value);
                }
            }
            client
                .post(&target)
                .multipart(form)
                .timeout(timeout)
                .send()
                .await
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

// ===========================================================================
// 保留的通用命令
// ===========================================================================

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
    match client
        .get(&target)
        .timeout(Duration::from_millis(2800))
        .send()
        .await
    {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let ok = resp.status().is_success();
            let text = resp.text().await.unwrap_or_default();
            let snippet: String = text.chars().take(160).collect();
            Ok(ProbeResult {
                ok,
                status,
                latency_ms: t0.elapsed().as_millis() as u64,
                snippet,
                error: if ok {
                    None
                } else {
                    Some(format!("HTTP {status}"))
                },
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
