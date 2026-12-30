//! CLI process execution, file-stat-keyed version/help caching, and `--help` flag parsing.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const CLI_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineIntrospectionResult {
    pub ok: bool,
    pub version_text: String,
    pub raw_help: String,
    pub flags: Vec<CliFlagSpec>,
    pub error: Option<String>,
}

pub struct CmdOutput {
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub success: bool,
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

pub fn run_command_capture(
    program: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<CmdOutput, String> {
    let mut child = build_command(program, args)
        .spawn()
        .map_err(|e| format!("无法启动 {}: {e}", program.display()))?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    let t_out = std::thread::spawn(move || -> String {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stdout_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).to_string()
    });
    let t_err = std::thread::spawn(move || -> String {
        let mut buf = Vec::new();
        if let Some(ref mut p) = stderr_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).to_string()
    });

    let start = Instant::now();
    let mut timed_out = false;
    let mut success = false;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                success = status.success();
                break;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    timed_out = true;
                    kill_process_tree(child.id());
                    let _ = child.wait();
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => break,
        }
    }

    let stdout = t_out.join().unwrap_or_default();
    let stderr = t_err.join().unwrap_or_default();
    Ok(CmdOutput {
        stdout,
        stderr,
        timed_out,
        success,
    })
}

fn kill_process_tree(pid: u32) {
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/F", "/T", "/PID", &pid.to_string()])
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
        let t = line.trim();
        if !t.is_empty() && !t.starts_with("warning:") {
            return t.chars().take(120).collect();
        }
    }
    String::new()
}

/// Cache key includes `(path, mtime_secs, byte_len)` so in-place binary upgrades auto-invalidate.
fn file_fingerprint(path: &Path, extra: &str) -> String {
    let meta = std::fs::metadata(path).ok();
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    format!("{}|{}|{}|{}", path.to_string_lossy(), mtime, len, extra)
}

fn version_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn help_cache() -> &'static Mutex<HashMap<String, String>> {
    static CACHE: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn quick_exe_version(exe: &Path) -> String {
    let key = file_fingerprint(exe, "ver");
    if let Ok(cache) = version_cache().lock() {
        if let Some(v) = cache.get(&key) {
            return v.clone();
        }
    }
    let mut detected = String::new();
    for flag in ["--version", "-V"] {
        let args = vec![flag.to_string()];
        if let Ok(out) = run_command_capture(exe, &args, Duration::from_millis(1800)) {
            if out.timed_out {
                continue;
            }
            let combined = format!("{}\n{}", out.stdout, out.stderr);
            let line = first_meaningful_line(&combined);
            if !line.is_empty()
                && !line.to_lowercase().contains("unknown")
                && !line.to_lowercase().contains("unrecognized")
            {
                detected = line;
                break;
            }
        }
    }
    if let Ok(mut cache) = version_cache().lock() {
        cache.insert(key, detected.clone());
    }
    detected
}

fn split_flag_args(raw: &str) -> Vec<String> {
    let parts: Vec<String> = raw
        .split_whitespace()
        .map(|s| s.to_string())
        .collect();
    if parts.is_empty() {
        vec!["--help".to_string()]
    } else {
        parts
    }
}

pub fn cached_help_text(exe: &Path, help_flag: &str) -> Option<String> {
    if !exe.exists() {
        return None;
    }
    let flag = if help_flag.trim().is_empty() {
        "--help"
    } else {
        help_flag.trim()
    };
    let key = file_fingerprint(exe, flag);
    if let Ok(cache) = help_cache().lock() {
        if let Some(text) = cache.get(&key) {
            return Some(text.clone());
        }
    }
    let args = split_flag_args(flag);
    let out = run_command_capture(exe, &args, CLI_TIMEOUT).ok()?;
    if out.timed_out {
        return None;
    }
    let text = if out.stdout.trim().is_empty() {
        out.stderr
    } else {
        out.stdout
    };
    if text.trim().is_empty() {
        return None;
    }
    if let Ok(mut cache) = help_cache().lock() {
        cache.insert(key, text.clone());
    }
    Some(text)
}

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
    if t.is_empty() || t.starts_with('-') || t.chars().count() > 64 {
        return false;
    }
    if t.ends_with(':') {
        return t.split_whitespace().count() <= 8;
    }
    let letters: Vec<char> = t.chars().filter(|c| c.is_alphabetic()).collect();
    letters.len() >= 3 && letters.iter().all(|c| c.is_uppercase())
}

fn looks_like_value_hint(token: &str) -> bool {
    let t = token.trim();
    if t.is_empty() {
        return false;
    }
    if t.starts_with('<') || t.starts_with('[') || t.starts_with('{') {
        return true;
    }
    if t.contains('|') {
        return t
            .split('|')
            .all(|part| !part.trim().is_empty() && !part.trim().contains(' '));
    }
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
        .trim_start_matches(['<', '[', '{'])
        .trim_end_matches(['>', ']', '}'])
        .trim()
        .to_string()
}

fn choices_from_hint(hint: &str) -> Vec<String> {
    let sep = if hint.contains('|') {
        '|'
    } else if hint.contains(',') && !hint.contains(' ') {
        ','
    } else {
        return Vec::new();
    };
    hint.split(sep)
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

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
    let lower = description.to_lowercase();
    for marker in ["one of:", "choices:", "values:", "可选值：", "可选:"] {
        if let Some(pos) = lower.find(marker) {
            let tail = &description[pos + marker.len()..];
            let cleaned = tail
                .split(['.', '。', ';'])
                .next()
                .unwrap_or(tail)
                .trim();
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

pub fn parse_help_flags(raw_help: &str) -> Vec<CliFlagSpec> {
    let mut specs: Vec<CliFlagSpec> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut section = String::new();
    let mut last: Option<usize> = None;

    for raw_line in strip_ansi(raw_help).lines() {
        let trimmed = raw_line.trim();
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
        if let Ok(out) = run_command_capture(&exe, &[arg], CLI_TIMEOUT) {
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

    let h_tokens = split_flag_args(&hflag);
    let mut help_attempts: Vec<(PathBuf, Vec<String>)> = vec![(exe.clone(), h_tokens.clone())];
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
                    let mut args = vec![wrapper.clone()];
                    args.extend(h_tokens.clone());
                    help_attempts.push((python, args));
                }
            } else {
                help_attempts.push((wrapper_path, h_tokens.clone()));
            }
        }
        if lower.ends_with(".py") {
            let mut args = vec!["-B".to_string(), wrapper.clone()];
            args.extend(h_tokens);
            help_attempts.push((exe.clone(), args));
        }
    }

    let mut raw_help = String::new();
    for (program, args) in help_attempts {
        if let Ok(out) = run_command_capture(&program, &args, CLI_TIMEOUT) {
            if out.timed_out {
                continue;
            }
            let text = if out.stdout.trim().is_empty() {
                out.stderr
            } else {
                out.stdout
            };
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
