//! Generic data-driven engine resolver backed by `engines.yaml` + live `<workspace>/runtime/` scan.
//!
//! ZERO hardcoded engine lists or engine-specific branches live in Rust.
//! All managed and external engines are defined declaratively in `engines.yaml` (sibling of
//! `gateway.yaml`) with portable relative discovery rules, plus automatic read-only surfacing of
//! unregistered folders dropped into `<workspace>/runtime/`.

use super::introspect::quick_exe_version;
use crate::settings::{
    resolve_engines_yaml_path, resolve_workspace_root, strip_bom, AppSettings, BackendEngine,
    EngineCapability, EngineDiscoverySpec, LegacyEngineMigration, VersionPartSpec,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static REGISTRY_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

pub fn registry_lock() -> &'static Mutex<()> {
    REGISTRY_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineRegistryFile {
    pub version: u32,
    pub engines: Vec<BackendEngine>,
}

impl Default for EngineRegistryFile {
    fn default() -> Self {
        Self {
            version: 1,
            engines: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedEngineRecord {
    pub engine: BackendEngine,
    /// `"registry"` (defined in `engines.yaml`) or `"auto-scanned"` (unregistered `runtime/<dir>`).
    pub source: String,
    /// All `<workspace>/runtime/<dir>` directories matched by this engine's `dirGlob` (or custom exe parent).
    pub matched_roots: Vec<PathBuf>,
}

fn s(p: &Path) -> String {
    p.to_string_lossy().to_string()
}

/// Lexically collapses `.` and `..` segments, normalizes slashes to `\`, strips `\\?\`,
/// and lowercases for case-insensitive Windows directory boundary checks.
pub fn normalize_path_key(p: &Path) -> String {
    let raw = p.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let clean_path = Path::new(stripped);

    let mut prefix_str: Option<String> = None;
    let mut has_root = false;
    let mut parts: Vec<String> = Vec::new();

    for comp in clean_path.components() {
        match comp {
            Component::Prefix(pr) => {
                prefix_str = Some(pr.as_os_str().to_string_lossy().to_string());
            }
            Component::RootDir => {
                has_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if let Some(last) = parts.last() {
                    if last != ".." {
                        parts.pop();
                    } else if !has_root && prefix_str.is_none() {
                        parts.push("..".to_string());
                    }
                } else if !has_root && prefix_str.is_none() {
                    parts.push("..".to_string());
                }
            }
            Component::Normal(seg) => {
                let text = seg.to_string_lossy().to_string();
                if !text.is_empty() {
                    parts.push(text);
                }
            }
        }
    }

    let mut out = String::new();
    if let Some(pref) = prefix_str {
        out.push_str(&pref);
    }
    if has_root {
        out.push('\\');
    }
    out.push_str(&parts.join("\\"));
    out.trim_end_matches('\\').to_ascii_lowercase()
}

/// Validates a portable relative path/glob pattern against path-traversal or absolute escapes.
pub fn validate_rel_pattern(field: &str, raw: &str) -> Result<(), String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.contains('\0') || trimmed.chars().any(|c| c.is_control()) {
        return Err(format!("字段 {field} 包含非法控制字符"));
    }
    if trimmed.starts_with('/') || trimmed.starts_with('\\') || trimmed.contains(':') {
        return Err(format!(
            "字段 {field} 必须为相对路径（禁止绝对路径、盘符或 UNC）：{trimmed}"
        ));
    }
    for seg in trimmed.split(['/', '\\']) {
        if seg == ".." {
            return Err(format!("字段 {field} 禁止包含父级穿越 `..`：{trimmed}"));
        }
    }
    Ok(())
}

pub fn validate_discovery_spec(spec: &EngineDiscoverySpec) -> Result<(), String> {
    validate_rel_pattern("discovery.dirGlob", &spec.dir_glob)?;
    if spec.dir_glob.contains('/') || spec.dir_glob.contains('\\') {
        return Err(format!(
            "discovery.dirGlob 只能匹配 runtime/ 下的单层目录名：{}",
            spec.dir_glob
        ));
    }
    for c in &spec.exe_candidates {
        validate_rel_pattern("discovery.exeCandidates", c)?;
    }
    for w in &spec.wrapper_candidates {
        validate_rel_pattern("discovery.wrapperCandidates", w)?;
    }
    validate_rel_pattern("discovery.configDir", &spec.config_dir)?;
    for vp in &spec.version_parts {
        validate_rel_pattern("discovery.versionParts.path", &vp.path)?;
        match vp.kind.as_str() {
            "exe-cli" | "text-file" | "json-field" | "dir-semver" => {}
            other => {
                return Err(format!(
                    "不支持的 versionParts.kind「{other}」（允许: exe-cli, text-file, json-field, dir-semver）"
                ));
            }
        }
    }
    Ok(())
}

/// Single-segment `*` wildcard matcher (case-insensitive).
pub fn match_glob_segment(pattern: &str, text: &str) -> bool {
    let p = pattern.to_ascii_lowercase();
    let t = text.to_ascii_lowercase();
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return t == p;
    }
    let mut rest = t.as_str();
    for (idx, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if idx == 0 {
            if let Some(after) = rest.strip_prefix(part) {
                rest = after;
            } else {
                return false;
            }
        } else if idx == parts.len() - 1 {
            if !rest.ends_with(part) {
                return false;
            }
            return true;
        } else if let Some(pos) = rest.find(part) {
            rest = &rest[pos + part.len()..];
        } else {
            return false;
        }
    }
    true
}

/// Extracts a leading numeric/semver token right at the start of `s` (e.g. `"13614-bin..."` -> `"13614"`).
fn extract_leading_version_token(s: &str) -> String {
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() || (ch == '.' && !cur.is_empty()) {
            cur.push(ch);
        } else {
            break;
        }
    }
    cur.trim_matches('.').to_string()
}

/// Extracts a version token immediately following `prefix` at a token boundary (e.g. `prefix="b"` in `"llama-b13614-cuda-13.5"` -> `"13614"`).
fn extract_prefixed_version_token(name: &str, prefix: &str) -> String {
    let p = prefix.trim();
    if !p.is_empty() {
        let lower = name.to_ascii_lowercase();
        let plower = p.to_ascii_lowercase();
        let mut search_start = 0usize;
        while let Some(rel) = lower[search_start..].find(&plower) {
            let idx = search_start + rel;
            let boundary_ok = idx == 0
                || !lower.as_bytes()[idx - 1].is_ascii_alphanumeric();
            let after = idx + plower.len();
            if boundary_ok && after < name.len() {
                let tok = extract_leading_version_token(&name[after..]);
                if !tok.is_empty() {
                    return tok;
                }
            }
            search_start = idx + 1;
        }
    }
    extract_version_token(name)
}

fn extract_version_token(name: &str) -> String {
    let mut best = String::new();
    let mut cur = String::new();
    for ch in name.chars() {
        if ch.is_ascii_digit() || (ch == '.' && !cur.is_empty()) {
            cur.push(ch);
        } else if !cur.is_empty() {
            let trimmed = cur.trim_matches('.').to_string();
            if trimmed.len() > best.len() || (trimmed.contains('.') && !best.contains('.')) {
                best = trimmed;
            }
            cur.clear();
        }
    }
    if !cur.is_empty() {
        let trimmed = cur.trim_matches('.').to_string();
        if trimmed.len() > best.len() || (trimmed.contains('.') && !best.contains('.')) {
            best = trimmed;
        }
    }
    best
}

fn extract_glob_capture_version(pattern: &str, name: &str) -> String {
    if let Some(star) = pattern.find('*') {
        let lit_prefix = &pattern[..star];
        if !lit_prefix.is_empty()
            && name.len() >= lit_prefix.len()
            && name[..lit_prefix.len()].eq_ignore_ascii_case(lit_prefix)
        {
            let tok = extract_leading_version_token(&name[lit_prefix.len()..]);
            if !tok.is_empty() {
                return tok;
            }
        }
    }
    extract_version_token(name)
}

fn version_key(v: &str) -> Vec<u64> {
    v.split('.')
        .filter_map(|p| p.parse::<u64>().ok())
        .collect()
}

fn compare_version_names_with_glob(pattern: &str, a: &str, b: &str) -> std::cmp::Ordering {
    let ka = version_key(&extract_glob_capture_version(pattern, a));
    let kb = version_key(&extract_glob_capture_version(pattern, b));
    let len = ka.len().max(kb.len());
    for i in 0..len {
        let va = ka.get(i).copied().unwrap_or(0);
        let vb = kb.get(i).copied().unwrap_or(0);
        match va.cmp(&vb) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase())
}

fn compare_version_names(a: &str, b: &str) -> std::cmp::Ordering {
    compare_version_names_with_glob("", a, b)
}

fn subdirs(base: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(base) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort_by(|a, b| {
        let na = a.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let nb = b.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        compare_version_names(&na, &nb)
    });
    dirs
}

/// Returns all directories in `runtime_root` matching `dir_glob`, sorted ascending by version (highest last).
pub fn resolve_matching_runtime_dirs(runtime_root: &Path, dir_glob: &str) -> Vec<PathBuf> {
    let pat = dir_glob.trim();
    if pat.is_empty() || !runtime_root.is_dir() || validate_rel_pattern("dirGlob", pat).is_err() {
        return Vec::new();
    }
    if !pat.contains('*') {
        let direct = runtime_root.join(pat);
        return if direct.is_dir() { vec![direct] } else { Vec::new() };
    }
    let mut matched: Vec<PathBuf> = subdirs(runtime_root)
        .into_iter()
        .filter(|p| {
            p.file_name()
                .map(|n| match_glob_segment(pat, &n.to_string_lossy()))
                .unwrap_or(false)
        })
        .collect();
    matched.sort_by(|a, b| {
        let na = a.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let nb = b.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        compare_version_names_with_glob(pat, &na, &nb)
    });
    matched
}

/// Resolves a relative candidate path supporting single-segment `*` wildcards (highest version match wins).
pub fn resolve_rel_glob_path(root: &Path, rel_pattern: &str, expect_dir: bool) -> Option<PathBuf> {
    let trimmed = rel_pattern.trim();
    if trimmed.is_empty() || validate_rel_pattern("relPath", trimmed).is_err() {
        return None;
    }
    let segs: Vec<&str> = trimmed
        .split(['/', '\\'])
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if segs.is_empty() {
        return None;
    }

    fn walk(cur: &Path, segs: &[&str], expect_dir: bool) -> Option<PathBuf> {
        let seg = segs[0];
        let is_last = segs.len() == 1;
        if !seg.contains('*') {
            let next = cur.join(seg);
            if is_last {
                let ok = if expect_dir { next.is_dir() } else { next.is_file() };
                return if ok { Some(next) } else { None };
            }
            return if next.is_dir() {
                walk(&next, &segs[1..], expect_dir)
            } else {
                None
            };
        }

        let Ok(rd) = fs::read_dir(cur) else {
            return None;
        };
        let mut matches: Vec<(String, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let name = e.file_name().to_string_lossy().to_string();
                if !match_glob_segment(seg, &name) {
                    return None;
                }
                if is_last {
                    let ok = if expect_dir { p.is_dir() } else { p.is_file() };
                    if !ok {
                        return None;
                    }
                } else if !p.is_dir() {
                    return None;
                }
                Some((name, p))
            })
            .collect();
        matches.sort_by(|a, b| compare_version_names_with_glob(seg, &a.0, &b.0));
        // Try highest-versioned candidate first
        for (_, candidate) in matches.into_iter().rev() {
            if is_last {
                return Some(candidate);
            }
            if let Some(found) = walk(&candidate, &segs[1..], expect_dir) {
                return Some(found);
            }
        }
        None
    }

    walk(root, &segs, expect_dir)
}

fn evaluate_version_part(
    engine_root: &Path,
    exe_path: Option<&Path>,
    part: &VersionPartSpec,
) -> Option<String> {
    let raw_val = match part.kind.as_str() {
        "exe-cli" => {
            let exe = exe_path?;
            let v = quick_exe_version(exe);
            if v.trim().is_empty() {
                return None;
            }
            v
        }
        "text-file" => {
            let p = resolve_rel_glob_path(engine_root, &part.path, false)?;
            let raw = fs::read_to_string(p).ok()?;
            raw.lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|s| s.to_string())?
        }
        "json-field" => {
            let p = resolve_rel_glob_path(engine_root, &part.path, false)?;
            let raw = fs::read_to_string(p).ok()?;
            let val: serde_json::Value = serde_json::from_str(&strip_bom(&raw)).ok()?;
            let ptr = if part.pointer.starts_with('/') {
                part.pointer.clone()
            } else {
                format!("/{}", part.pointer.trim())
            };
            let found = val.pointer(&ptr)?.as_str()?.trim().to_string();
            if found.is_empty() {
                return None;
            }
            found
        }
        "dir-semver" => {
            let target = if part.path.trim().is_empty() {
                engine_root.to_path_buf()
            } else {
                resolve_rel_glob_path(engine_root, &part.path, true)?
            };
            let name = target.file_name()?.to_string_lossy().to_string();
            let tok = extract_prefixed_version_token(&name, &part.prefix);
            if tok.is_empty() {
                return None;
            }
            tok
        }
        _ => return None,
    };

    let core = if part.semver {
        let tok = extract_version_token(&raw_val);
        if tok.is_empty() {
            raw_val
        } else {
            tok
        }
    } else {
        raw_val
    };
    let prefixed = if part.prefix.is_empty() || core.starts_with(&part.prefix) {
        core
    } else {
        format!("{}{}", part.prefix, core)
    };
    if part.label.trim().is_empty() {
        Some(prefixed)
    } else {
        Some(format!("{} {}", part.label.trim(), prefixed))
    }
}

fn evaluate_version_parts(
    engine_root: &Path,
    exe_path: Option<&Path>,
    parts: &[VersionPartSpec],
) -> String {
    let mut rendered: Vec<String> = Vec::new();
    for p in parts {
        if let Some(val) = evaluate_version_part(engine_root, exe_path, p) {
            if !rendered.iter().any(|existing| existing == &val) {
                rendered.push(val);
            }
        }
    }
    rendered.join(" · ")
}

/// Strips live-resolved ephemeral disk fields from a registry entry before writing `engines.yaml`,
/// ensuring zero absolute paths or runtime snapshots are written for `dirGlob`-driven entries.
pub fn sanitize_engine_for_registry(mut eng: BackendEngine) -> BackendEngine {
    let uses_dir_glob = eng
        .discovery
        .as_ref()
        .map(|d| !d.dir_glob.trim().is_empty())
        .unwrap_or(false);
    if uses_dir_glob {
        eng.version.clear();
        eng.executable_path.clear();
        eng.wrapper_script_path.clear();
        eng.working_dir.clear();
        eng.config_dir.clear();
        if eng.integration_mode == "managed-process" {
            eng.base_url.clear();
        }
    }
    for cap in &mut eng.capabilities {
        cap.confirmed = false;
        cap.status = "unknown".to_string();
        cap.evidence.clear();
        cap.last_checked_at.clear();
    }
    if eng.discovery.as_ref().map(|d| d.is_empty()).unwrap_or(false) {
        eng.discovery = None;
    }
    eng
}

pub fn load_registry_file_from(path: &Path) -> Result<EngineRegistryFile, String> {
    if !path.is_file() {
        return Ok(EngineRegistryFile::default());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("读取 engines.yaml 失败: {e}"))?;
    let clean = strip_bom(&raw);
    serde_yaml::from_str::<EngineRegistryFile>(&clean)
        .map_err(|e| format!("解析 engines.yaml 失败: {e}"))
}

pub fn save_registry_file_to(path: &Path, reg: &EngineRegistryFile) -> Result<(), String> {
    let mut clean_reg = EngineRegistryFile {
        version: reg.version.max(1),
        engines: reg
            .engines
            .iter()
            .cloned()
            .map(sanitize_engine_for_registry)
            .collect(),
    };
    let mut seen = HashSet::new();
    for eng in &mut clean_reg.engines {
        eng.id = crate::engines::normalize_engine_id(&eng.id)?;
        if !seen.insert(eng.id.clone()) {
            return Err(format!("engines.yaml 中存在重复的引擎 ID「{}」", eng.id));
        }
        if let Some(ref d) = eng.discovery {
            validate_discovery_spec(d)?;
        }
    }
    let yaml = serde_yaml::to_string(&clean_reg)
        .map_err(|e| format!("序列化 engines.yaml 失败: {e}"))?;
    crate::settings::atomic_write_text(path, &yaml)
}

pub fn load_registry_checked(settings: &AppSettings) -> Result<EngineRegistryFile, String> {
    let path = resolve_engines_yaml_path(settings);
    load_registry_file_from(&path)
}

pub fn load_registry(settings: &AppSettings) -> EngineRegistryFile {
    load_registry_checked(settings).unwrap_or_default()
}

pub fn save_registry(settings: &AppSettings, reg: &EngineRegistryFile) -> Result<(), String> {
    let path = resolve_engines_yaml_path(settings);
    save_registry_file_to(&path, reg)
}

/// Applies legacy `settings.json` external engines / enabled / notes into `engines.yaml` one-way.
/// Refuses to overwrite if `engines.yaml` currently contains a YAML syntax error.
pub fn apply_legacy_migration_if_needed(settings: &AppSettings, mig: &LegacyEngineMigration) {
    let _guard = registry_lock().lock().unwrap_or_else(|e| e.into_inner());
    let path = resolve_engines_yaml_path(settings);
    let Ok(mut reg) = load_registry_file_from(&path) else {
        return;
    };
    let mut changed = false;

    for (id, enabled) in &mig.enabled_overrides {
        if let Some(target) = reg.engines.iter_mut().find(|e| e.id.eq_ignore_ascii_case(id)) {
            if target.enabled != *enabled {
                target.enabled = *enabled;
                changed = true;
            }
        }
    }
    for (id, notes) in &mig.notes_overrides {
        if let Some(target) = reg.engines.iter_mut().find(|e| e.id.eq_ignore_ascii_case(id)) {
            if !notes.trim().is_empty() && target.notes != *notes {
                target.notes = notes.clone();
                changed = true;
            }
        }
    }
    for ext in &mig.external_engines {
        if !reg.engines.iter().any(|e| e.id.eq_ignore_ascii_case(&ext.id)) {
            let mut clean = ext.clone();
            clean.integration_mode = "external-port".to_string();
            reg.engines.push(clean);
            changed = true;
        }
    }
    if changed {
        let _ = save_registry_file_to(&path, &reg);
    }
}

fn pick_auto_scan_exe(dir: &Path) -> Option<PathBuf> {
    for search_dir in [dir.join("bin"), dir.to_path_buf()] {
        let Ok(rd) = fs::read_dir(&search_dir) else {
            continue;
        };
        let mut exes: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("exe"))
                        .unwrap_or(false)
                    && !p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|n| n.to_ascii_lowercase().starts_with("uninstall"))
                        .unwrap_or(false)
            })
            .collect();
        exes.sort();
        if let Some(first) = exes.into_iter().next() {
            return Some(first);
        }
    }
    None
}

fn default_text_caps(prefix: &str) -> Vec<EngineCapability> {
    vec![EngineCapability {
        id: format!("{prefix}-text"),
        name: "文本对话".to_string(),
        category: "text".to_string(),
        endpoint_path: "/v1/chat/completions".to_string(),
        probe_method: "POST".to_string(),
        probe_payload: String::new(),
        ..Default::default()
    }]
}

/// Resolves all engines declared in `engines.yaml` live against `runtime/`, then surfaces any
/// unregistered `runtime/<dir>` containing an executable (skipping ALL dirs matched by any `dirGlob`).
pub fn resolve_all_engines(settings: &AppSettings) -> Vec<ResolvedEngineRecord> {
    let runtime = resolve_workspace_root(settings).map(|r| r.join("runtime"));
    let gateway_base = crate::gateway::listen_to_base_url(&settings.gateway.listen_addr);
    let reg = load_registry(settings);
    resolve_all_engines_from_parts(&reg, runtime.as_deref(), &gateway_base)
}

pub fn resolve_all_engines_from_parts(
    reg: &EngineRegistryFile,
    runtime_root: Option<&Path>,
    gateway_base: &str,
) -> Vec<ResolvedEngineRecord> {
    let mut out: Vec<ResolvedEngineRecord> = Vec::new();
    let mut claimed_runtime_dirs: HashSet<String> = HashSet::new();

    for spec in &reg.engines {
        let mut eng = spec.clone();
        let mut matched_roots: Vec<PathBuf> = Vec::new();

        if let Some(ref disc) = spec.discovery {
            if validate_discovery_spec(disc).is_ok() && !disc.dir_glob.trim().is_empty() {
                if let Some(rt) = runtime_root {
                    let dirs = resolve_matching_runtime_dirs(rt, &disc.dir_glob);
                    for d in &dirs {
                        claimed_runtime_dirs.insert(normalize_path_key(d));
                    }
                    matched_roots = dirs.clone();

                    if let Some(primary_root) = dirs.last() {
                        let exe_found = disc
                            .exe_candidates
                            .iter()
                            .find_map(|c| resolve_rel_glob_path(primary_root, c, false));
                        let wrapper_found = disc
                            .wrapper_candidates
                            .iter()
                            .find_map(|c| resolve_rel_glob_path(primary_root, c, false));
                        let cfg_found = if !disc.config_dir.trim().is_empty() {
                            resolve_rel_glob_path(primary_root, &disc.config_dir, true)
                        } else {
                            None
                        };

                        if let Some(ref exe) = exe_found {
                            eng.executable_path = s(exe);
                        }
                        if let Some(ref w) = wrapper_found {
                            eng.wrapper_script_path = s(w);
                        }
                        if let Some(ref c) = cfg_found {
                            eng.config_dir = s(c);
                        }
                        eng.working_dir = exe_found
                            .as_ref()
                            .and_then(|p| p.parent())
                            .map(s)
                            .unwrap_or_else(|| s(primary_root));

                        let ver = evaluate_version_parts(
                            primary_root,
                            exe_found.as_deref(),
                            &disc.version_parts,
                        );
                        if !ver.is_empty() {
                            eng.version = ver;
                        }
                    }
                }
            }
        } else if eng.integration_mode == "managed-process"
            && !eng.executable_path.trim().is_empty()
        {
            let exe_p = PathBuf::from(eng.executable_path.trim());
            if let Some(parent) = exe_p.parent() {
                matched_roots.push(parent.to_path_buf());
                if eng.working_dir.trim().is_empty() {
                    eng.working_dir = s(parent);
                }
            }
            if eng.version.trim().is_empty() && exe_p.is_file() {
                eng.version = quick_exe_version(&exe_p);
            }
        }

        if eng.integration_mode == "managed-process" && eng.base_url.trim().is_empty() {
            eng.base_url = gateway_base.to_string();
        }

        out.push(ResolvedEngineRecord {
            engine: eng,
            source: "registry".to_string(),
            matched_roots,
        });
    }

    // Fallback auto-scan: surface any unregistered runtime/<dir> not claimed by any engines.yaml dirGlob
    if let Some(rt) = runtime_root {
        if rt.is_dir() {
            let existing_ids: HashSet<String> =
                out.iter().map(|r| r.engine.id.to_ascii_lowercase()).collect();
            for dir in subdirs(rt) {
                let key = normalize_path_key(&dir);
                if claimed_runtime_dirs.contains(&key) {
                    continue;
                }
                let Some(dir_name) = dir.file_name().map(|n| n.to_string_lossy().to_string()) else {
                    continue;
                };
                if dir_name.starts_with('.') {
                    continue;
                }
                let id = dir_name.to_ascii_lowercase();
                if existing_ids.contains(&id) {
                    continue;
                }
                let Some(exe) = pick_auto_scan_exe(&dir) else {
                    continue;
                };
                let rel_exe = exe
                    .strip_prefix(&dir)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let ver = quick_exe_version(&exe);
                out.push(ResolvedEngineRecord {
                    engine: BackendEngine {
                        id: id.clone(),
                        name: format!("{dir_name}（自动发现）"),
                        engine_family: dir_name.clone(),
                        version: ver,
                        integration_mode: "managed-process".to_string(),
                        config_style: "cli-args".to_string(),
                        discovery: Some(EngineDiscoverySpec {
                            dir_glob: dir_name,
                            exe_candidates: if rel_exe.is_empty() {
                                Vec::new()
                            } else {
                                vec![rel_exe]
                            },
                            wrapper_candidates: Vec::new(),
                            config_dir: String::new(),
                            version_parts: vec![VersionPartSpec {
                                kind: "exe-cli".to_string(),
                                optional: true,
                                ..Default::default()
                            }],
                        }),
                        executable_path: s(&exe),
                        wrapper_script_path: String::new(),
                        working_dir: s(exe.parent().unwrap_or(&dir)),
                        config_dir: String::new(),
                        base_url: gateway_base.to_string(),
                        health_path: "/health".to_string(),
                        models_path: "/v1/models".to_string(),
                        help_flag: "--help".to_string(),
                        version_flag: "--version".to_string(),
                        default_check_endpoint: "/health".to_string(),
                        cmd_template: "\"{exe}\" --host {host} --port {port}".to_string(),
                        env_defaults: HashMap::new(),
                        capabilities: default_text_caps(&id),
                        enabled: true,
                        notes: "在 runtime/ 下自动发现的未登记运行时；可在界面点击「编辑」写入 engines.yaml。".to_string(),
                    },
                    source: "auto-scanned".to_string(),
                    matched_roots: vec![dir],
                });
            }
        }
    }

    out
}
