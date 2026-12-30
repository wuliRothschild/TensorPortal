//! Unified Engine Registry (Single Source of Truth) + strict model<->engine binding gate.
//!
//! All engine definitions live declaratively in `engines.yaml` (sibling of `gateway.yaml`) and are
//! resolved live against `<workspace>/runtime/` on every read. Machine-local probe confirmation
//! records live separately in `%APPDATA%\TensorPortal\settings.json` (`probeEvidence`).

pub mod discovery;
pub mod introspect;
pub mod probe;

use crate::gateway_config::{split_command_tokens, GatewayConfig, ModelConfig};
use crate::settings::{
    load_settings_sync, resolve_gateway_paths, save_settings_sync, AppSettings, BackendEngine,
    CapabilityProbeRecord, EngineCapability,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Validates and normalizes an engine ID into canonical lowercase kebab/dot/underscore form.
pub fn normalize_engine_id(raw: &str) -> Result<String, String> {
    let id = raw.trim().to_ascii_lowercase();
    if id.is_empty() {
        return Err("引擎 ID 不能为空".to_string());
    }
    if id.len() > 64 {
        return Err(format!("引擎 ID 超过 64 字符上限：{id}"));
    }
    let bytes = id.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() {
        return Err(format!("引擎 ID 必须以字母或数字开头：{id}"));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(format!(
            "引擎 ID 仅允许字母、数字、`-`、`_`、`.`：{id}"
        ));
    }
    Ok(id)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnifiedEngineInfo {
    #[serde(flatten)]
    pub engine: BackendEngine,
    /// `"registry"` (defined in `engines.yaml`) or `"auto-scanned"` (unregistered `runtime/<dir>`).
    pub source: String,
    pub binary_exists: bool,
    /// `"ready"` | `"disabled"` | `"binary_missing"`
    pub status: String,
    /// Model IDs in `gateway.yaml` explicitly bound to this engine.
    pub bound_models: Vec<String>,
    #[serde(skip)]
    pub matched_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEngineBinding {
    pub engine_id: String,
    pub engine_name: String,
    pub engine_family: String,
    pub engine_version: String,
    /// `"ready"` | `"unbound"` | `"missing"` | `"disabled"` | `"binary_missing"` | `"mismatch"`
    pub status: String,
    pub error: Option<String>,
}

fn merge_probe_evidence(base: &mut [EngineCapability], records: &[CapabilityProbeRecord]) {
    for rec in records {
        if let Some(target) = base.iter_mut().find(|c| c.id == rec.id) {
            target.confirmed = rec.confirmed || rec.status == "confirmed";
            target.status = rec.status.clone();
            target.evidence = rec.evidence.clone();
            target.last_checked_at = rec.last_checked_at.clone();
        }
    }
}

fn check_binary_ready(engine: &BackendEngine) -> bool {
    if engine.integration_mode != "managed-process" {
        return true;
    }
    let exe_ok = !engine.executable_path.trim().is_empty()
        && Path::new(engine.executable_path.trim()).is_file();
    if !exe_ok {
        return false;
    }
    if engine.config_style == "json-config" && !engine.wrapper_script_path.trim().is_empty() {
        return Path::new(engine.wrapper_script_path.trim()).is_file();
    }
    true
}

/// Resolves the live authoritative engine registry (`engines.yaml` + live disk + `probeEvidence`).
pub fn resolve_unified_engines(
    settings: &AppSettings,
    gateway_cfg: Option<&GatewayConfig>,
) -> Vec<UnifiedEngineInfo> {
    let records = discovery::resolve_all_engines(settings);
    let mut out: Vec<UnifiedEngineInfo> = Vec::with_capacity(records.len());

    for mut rec in records {
        if let Some(ev) = settings.probe_evidence.get(&rec.engine.id) {
            merge_probe_evidence(&mut rec.engine.capabilities, ev);
        }
        let binary_exists = check_binary_ready(&rec.engine);
        let status = if !rec.engine.enabled {
            "disabled".to_string()
        } else if !binary_exists {
            "binary_missing".to_string()
        } else {
            "ready".to_string()
        };
        let bound_models = collect_bound_models(&rec.engine.id, gateway_cfg);
        out.push(UnifiedEngineInfo {
            engine: rec.engine,
            source: rec.source,
            binary_exists,
            status,
            bound_models,
            matched_roots: rec.matched_roots,
        });
    }

    out
}

fn collect_bound_models(engine_id: &str, gateway_cfg: Option<&GatewayConfig>) -> Vec<String> {
    let Some(cfg) = gateway_cfg else {
        return Vec::new();
    };
    cfg.models
        .iter()
        .filter(|(_, m)| m.engine.eq_ignore_ascii_case(engine_id))
        .map(|(id, _)| id.clone())
        .collect()
}

fn path_is_inside_root(candidate_norm: &str, root: &Path) -> bool {
    let root_norm = discovery::normalize_path_key(root);
    if root_norm.is_empty() {
        return false;
    }
    candidate_norm == root_norm || candidate_norm.starts_with(&format!("{root_norm}\\"))
}

fn exe_basename(path_str: &str) -> String {
    let norm = path_str.trim().replace('/', "\\");
    Path::new(&norm)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn candidate_basenames(eng: &BackendEngine) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !names.contains(&s) {
            names.push(s);
        }
    };
    push_unique(exe_basename(&eng.executable_path));
    push_unique(exe_basename(&eng.wrapper_script_path));
    if let Some(ref disc) = eng.discovery {
        for c in &disc.exe_candidates {
            push_unique(exe_basename(c));
        }
        for w in &disc.wrapper_candidates {
            push_unique(exe_basename(w));
        }
    }
    names
}

fn wrapper_basenames(eng: &BackendEngine) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !names.contains(&s) {
            names.push(s);
        }
    };
    push_unique(exe_basename(&eng.wrapper_script_path));
    if let Some(ref disc) = eng.discovery {
        for w in &disc.wrapper_candidates {
            push_unique(exe_basename(w));
        }
    }
    names
}

fn is_script_interpreter(basename: &str) -> bool {
    let b = basename.to_ascii_lowercase();
    let stem = b.strip_suffix(".exe").unwrap_or(&b);
    matches!(
        stem,
        "python" | "python3" | "pythonw" | "py" | "pwsh" | "powershell" | "cmd" | "node" | "bash" | "sh" | "uv"
    ) || (stem.starts_with("python3.") && stem[8..].chars().all(|c| c.is_ascii_digit()))
}

fn is_script_file(basename: &str) -> bool {
    let b = basename.to_ascii_lowercase();
    b.ends_with(".py")
        || b.ends_with(".ps1")
        || b.ends_with(".bat")
        || b.ends_with(".cmd")
        || b.ends_with(".js")
        || b.ends_with(".mjs")
        || b.ends_with(".sh")
}

/// Directory-scoped command-to-engine binding verification.
/// - Blocks same-basename collisions across sibling engines (e.g. `basalt-ada\bin\basalt.exe` vs `basalt-rtx40\bin\basalt.exe`).
/// - Blocks `..` traversal escapes via lexical path normalization in `normalize_path_key`.
/// - Only allows script wrapper matching when token 0 is an explicit script interpreter, blocking alien `.exe` + wrapper arg spoofing.
/// - Preserves multi-version sibling bindings under the same `dirGlob` (e.g. `llama-b13171` while `llama-b13614` is newest, or Strata rollback `control\0.1.79`).
fn cmd_matches_managed_engine(
    cmd: &str,
    info: &UnifiedEngineInfo,
    registry: &[UnifiedEngineInfo],
) -> bool {
    let sample = cmd.replace("${PORT}", "18201");
    let Ok(tokens) = split_command_tokens(&sample) else {
        return false;
    };
    let Some(first) = tokens.first() else {
        return false;
    };
    let allowed_names = candidate_basenames(&info.engine);
    let allowed_wrappers = wrapper_basenames(&info.engine);
    let roots: Vec<PathBuf> = if !info.matched_roots.is_empty() {
        info.matched_roots.clone()
    } else if !info.engine.executable_path.trim().is_empty() {
        Path::new(info.engine.executable_path.trim())
            .parent()
            .map(|p| vec![p.to_path_buf()])
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let first_has_sep = first.contains('\\') || first.contains('/');
    let first_name = exe_basename(first);

    if first_has_sep {
        let first_norm = discovery::normalize_path_key(Path::new(first));
        let inside = roots.iter().any(|r| path_is_inside_root(&first_norm, r));
        if inside && (allowed_names.is_empty() || allowed_names.contains(&first_name)) {
            return true;
        }
    }

    // Wrapper launcher pattern (e.g. `<python.exe> -B <engine_root>\serve\server.py --config ...`):
    // ONLY allowed when token 0 is a legitimate script interpreter (never an alien engine `.exe`).
    if is_script_interpreter(&first_name)
        && (info.engine.config_style == "json-config" || !allowed_wrappers.is_empty())
    {
        for tok in tokens.iter().skip(1) {
            if !(tok.contains('\\') || tok.contains('/')) {
                continue;
            }
            let tok_norm = discovery::normalize_path_key(Path::new(tok));
            if roots.iter().any(|r| path_is_inside_root(&tok_norm, r)) {
                let tname = exe_basename(tok);
                if !allowed_wrappers.is_empty() {
                    if allowed_wrappers.contains(&tname) {
                        return true;
                    }
                } else if is_script_file(&tname) {
                    return true;
                }
            }
        }
        return false;
    }

    if first_has_sep {
        return false;
    }

    // Bare command without directory separators (e.g. `seppia.exe serve m`):
    // allow basename match ONLY when unambiguous across all registered managed engines.
    if first_name.is_empty() || !allowed_names.contains(&first_name) {
        return false;
    }
    let collision_count = registry
        .iter()
        .filter(|other| other.engine.integration_mode == "managed-process")
        .filter(|other| candidate_basenames(&other.engine).contains(&first_name))
        .count();
    collision_count <= 1
}

/// Validates a model's explicit `engine:` binding against the live unified engine registry.
pub fn validate_model_binding(
    model: &ModelConfig,
    registry: &[UnifiedEngineInfo],
) -> ModelEngineBinding {
    let raw_id = model.engine.trim();
    if raw_id.is_empty() {
        return ModelEngineBinding {
            engine_id: String::new(),
            engine_name: String::new(),
            engine_family: String::new(),
            engine_version: String::new(),
            status: "unbound".to_string(),
            error: Some(format!(
                "模型「{}」未在 gateway.yaml 中声明绑定引擎 (engine: <id>)，拒绝启动",
                model.id
            )),
        };
    }

    let Some(info) = registry
        .iter()
        .find(|e| e.engine.id.eq_ignore_ascii_case(raw_id))
    else {
        let available: Vec<&str> = registry.iter().map(|e| e.engine.id.as_str()).collect();
        return ModelEngineBinding {
            engine_id: raw_id.to_string(),
            engine_name: raw_id.to_string(),
            engine_family: String::new(),
            engine_version: String::new(),
            status: "missing".to_string(),
            error: Some(format!(
                "模型「{}」绑定的后端引擎「{}」不存在于当前注册表（可用引擎: {}）",
                model.id,
                raw_id,
                if available.is_empty() {
                    "无".to_string()
                } else {
                    available.join(", ")
                }
            )),
        };
    };

    let base = ModelEngineBinding {
        engine_id: info.engine.id.clone(),
        engine_name: info.engine.name.clone(),
        engine_family: info.engine.engine_family.clone(),
        engine_version: info.engine.version.clone(),
        status: "ready".to_string(),
        error: None,
    };

    if !info.engine.enabled {
        return ModelEngineBinding {
            status: "disabled".to_string(),
            error: Some(format!(
                "模型「{}」绑定的后端引擎「{} ({})」已被停用，请在「扩展」页启用后再启动",
                model.id, info.engine.name, info.engine.id
            )),
            ..base
        };
    }

    if info.engine.integration_mode == "managed-process" {
        if !info.binary_exists {
            return ModelEngineBinding {
                status: "binary_missing".to_string(),
                error: Some(format!(
                    "模型「{}」绑定的引擎「{}」可执行文件不存在: {}",
                    model.id, info.engine.name, info.engine.executable_path
                )),
                ..base
            };
        }
        if model.cmd.trim().is_empty() {
            return ModelEngineBinding {
                status: "mismatch".to_string(),
                error: Some(format!(
                    "模型「{}」绑定本地受管引擎「{}」，但未配置启动命令 `cmd`",
                    model.id, info.engine.name
                )),
                ..base
            };
        }
        if !cmd_matches_managed_engine(&model.cmd, info, registry) {
            return ModelEngineBinding {
                status: "mismatch".to_string(),
                error: Some(format!(
                    "模型「{}」的 `cmd` 可执行程序路径不属于所绑定引擎「{} ({})」的目录边界",
                    model.id, info.engine.name, info.engine.id
                )),
                ..base
            };
        }
    } else if model.proxy.trim().is_empty() && info.engine.base_url.trim().is_empty() {
        return ModelEngineBinding {
            status: "mismatch".to_string(),
            error: Some(format!(
                "模型「{}」绑定外部端口引擎「{}」，但既未填写模型 `proxy` 也未配置引擎 `baseUrl`",
                model.id, info.engine.name
            )),
            ..base
        };
    }

    base
}

/// Validates all model->engine bindings before persisting `gateway.yaml`.
pub fn validate_gateway_bindings_for_save(
    cfg: &GatewayConfig,
    settings: &AppSettings,
) -> Result<(), String> {
    let registry = resolve_unified_engines(settings, Some(cfg));
    let mut errors: Vec<String> = Vec::new();
    for (_, model) in &cfg.models {
        let binding = validate_model_binding(model, &registry);
        if binding.status != "ready" && binding.status != "disabled" {
            if let Some(err) = binding.error {
                errors.push(err);
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn load_gateway_cfg_for_settings(settings: &AppSettings) -> Option<GatewayConfig> {
    let paths = resolve_gateway_paths(settings);
    if paths.config_exists {
        GatewayConfig::load_from_file(Path::new(&paths.config_path)).ok()
    } else {
        None
    }
}

fn list_unified_sync() -> Vec<UnifiedEngineInfo> {
    let settings = load_settings_sync();
    let gw_cfg = load_gateway_cfg_for_settings(&settings);
    resolve_unified_engines(&settings, gw_cfg.as_ref())
}

fn ensure_engine_in_registry<'a>(
    reg: &'a mut discovery::EngineRegistryFile,
    settings: &AppSettings,
    id: &str,
) -> Result<&'a mut BackendEngine, String> {
    if let Some(idx) = reg.engines.iter().position(|e| e.id.eq_ignore_ascii_case(id)) {
        return Ok(&mut reg.engines[idx]);
    }
    // Materialize an auto-scanned engine cleanly into engines.yaml when toggled/edited
    let live = discovery::resolve_all_engines(settings);
    if let Some(found) = live.into_iter().find(|r| r.engine.id.eq_ignore_ascii_case(id)) {
        reg.engines.push(discovery::sanitize_engine_for_registry(found.engine));
        return Ok(reg.engines.last_mut().unwrap());
    }
    Err(format!("未找到引擎「{id}」"))
}

#[tauri::command]
pub async fn list_unified_engines() -> Result<Vec<UnifiedEngineInfo>, String> {
    tokio::task::spawn_blocking(list_unified_sync)
        .await
        .map_err(|e| format!("读取统一引擎注册表失败: {e}"))
}

#[tauri::command]
pub async fn set_engine_enabled(
    engine_id: String,
    enabled: bool,
) -> Result<Vec<UnifiedEngineInfo>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<UnifiedEngineInfo>, String> {
        let id = normalize_engine_id(&engine_id)?;
        let _guard = discovery::registry_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let settings = load_settings_sync();
        let mut reg = discovery::load_registry_checked(&settings)?;
        let entry = ensure_engine_in_registry(&mut reg, &settings, &id)?;
        entry.enabled = enabled;
        discovery::save_registry(&settings, &reg)?;
        let gw_cfg = load_gateway_cfg_for_settings(&settings);
        Ok(resolve_unified_engines(&settings, gw_cfg.as_ref()))
    })
    .await
    .map_err(|e| format!("更新引擎启用状态失败: {e}"))?
}

#[tauri::command]
pub async fn save_engine_capabilities(
    engine_id: String,
    capabilities: Vec<EngineCapability>,
) -> Result<Vec<UnifiedEngineInfo>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<UnifiedEngineInfo>, String> {
        let id = normalize_engine_id(&engine_id)?;
        let _reg_guard = discovery::registry_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _set_guard = crate::settings::settings_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut settings = load_settings_sync();
        let mut reg = discovery::load_registry_checked(&settings)?;

        // 1. Update capability declarations in engines.yaml (if present in registry)
        if let Some(entry) = reg.engines.iter_mut().find(|e| e.id.eq_ignore_ascii_case(&id)) {
            entry.capabilities = capabilities.clone();
            discovery::save_registry(&settings, &reg)?;
        }

        // 2. Persist ONLY machine-local probe evidence into settings.json
        let records: Vec<CapabilityProbeRecord> = capabilities
            .iter()
            .filter(|c| {
                !c.id.trim().is_empty()
                    && (c.confirmed
                        || c.status == "confirmed"
                        || c.status == "failed"
                        || c.status == "manual"
                        || !c.evidence.trim().is_empty())
            })
            .map(|c| CapabilityProbeRecord {
                id: c.id.clone(),
                confirmed: c.confirmed || c.status == "confirmed",
                status: c.status.clone(),
                evidence: c.evidence.clone(),
                last_checked_at: c.last_checked_at.clone(),
            })
            .collect();
        if records.is_empty() {
            settings.probe_evidence.remove(&id);
        } else {
            settings.probe_evidence.insert(id, records);
        }
        save_settings_sync(&settings)?;
        let gw_cfg = load_gateway_cfg_for_settings(&settings);
        Ok(resolve_unified_engines(&settings, gw_cfg.as_ref()))
    })
    .await
    .map_err(|e| format!("保存引擎能力探测结果失败: {e}"))?
}

#[tauri::command]
pub async fn save_engine_notes(
    engine_id: String,
    notes: String,
) -> Result<Vec<UnifiedEngineInfo>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<UnifiedEngineInfo>, String> {
        let id = normalize_engine_id(&engine_id)?;
        let _guard = discovery::registry_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let settings = load_settings_sync();
        let mut reg = discovery::load_registry_checked(&settings)?;
        let entry = ensure_engine_in_registry(&mut reg, &settings, &id)?;
        entry.notes = notes;
        discovery::save_registry(&settings, &reg)?;
        let gw_cfg = load_gateway_cfg_for_settings(&settings);
        Ok(resolve_unified_engines(&settings, gw_cfg.as_ref()))
    })
    .await
    .map_err(|e| format!("保存引擎备注失败: {e}"))?
}

/// Inserts or updates ANY engine (`managed-process` OR `external-port`) in `engines.yaml`.
#[tauri::command]
pub async fn upsert_engine(mut engine: BackendEngine) -> Result<Vec<UnifiedEngineInfo>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<UnifiedEngineInfo>, String> {
        let id = normalize_engine_id(&engine.id)?;
        engine.id = id.clone();
        if engine.name.trim().is_empty() {
            return Err("引擎名称不能为空".to_string());
        }
        if engine.integration_mode != "managed-process"
            && engine.integration_mode != "external-port"
        {
            return Err(format!(
                "无效的集成模式「{}」（仅支持 managed-process 或 external-port）",
                engine.integration_mode
            ));
        }
        if let Some(ref d) = engine.discovery {
            discovery::validate_discovery_spec(d)?;
        }
        if engine.config_style.trim().is_empty() {
            engine.config_style = if engine.integration_mode == "external-port" {
                "external-api".to_string()
            } else {
                "cli-args".to_string()
            };
        }

        let _guard = discovery::registry_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let settings = load_settings_sync();
        let mut reg = discovery::load_registry_checked(&settings)?;
        if let Some(existing) = reg.engines.iter_mut().find(|e| e.id.eq_ignore_ascii_case(&id)) {
            *existing = engine;
        } else {
            reg.engines.push(engine);
        }
        discovery::save_registry(&settings, &reg)?;
        let gw_cfg = load_gateway_cfg_for_settings(&settings);
        Ok(resolve_unified_engines(&settings, gw_cfg.as_ref()))
    })
    .await
    .map_err(|e| format!("保存引擎失败: {e}"))?
}

/// Removes an engine from `engines.yaml`, strictly refusing if any model in `gateway.yaml` binds it.
pub fn remove_engine_inner(
    engine_id: &str,
    reg: &mut discovery::EngineRegistryFile,
    gw_cfg: Option<&GatewayConfig>,
) -> Result<(), String> {
    let id = normalize_engine_id(engine_id)?;
    let bound = collect_bound_models(&id, gw_cfg);
    if !bound.is_empty() {
        return Err(format!(
            "无法移除引擎「{id}」：gateway.yaml 中仍有 {} 个模型绑定于此（{}），请先解绑或迁移模型",
            bound.len(),
            bound.join(", ")
        ));
    }
    let before = reg.engines.len();
    reg.engines.retain(|e| !e.id.eq_ignore_ascii_case(&id));
    if reg.engines.len() == before {
        return Err(format!("engines.yaml 中未找到引擎「{id}」"));
    }
    Ok(())
}

#[tauri::command]
pub async fn remove_engine(engine_id: String) -> Result<Vec<UnifiedEngineInfo>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<UnifiedEngineInfo>, String> {
        let id = normalize_engine_id(&engine_id)?;
        let _reg_guard = discovery::registry_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _set_guard = crate::settings::settings_lock()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut settings = load_settings_sync();
        let gw_cfg = load_gateway_cfg_for_settings(&settings);
        let mut reg = discovery::load_registry_checked(&settings)?;
        remove_engine_inner(&id, &mut reg, gw_cfg.as_ref())?;
        discovery::save_registry(&settings, &reg)?;
        if settings.probe_evidence.remove(&id).is_some() {
            let _ = save_settings_sync(&settings);
        }
        Ok(resolve_unified_engines(&settings, gw_cfg.as_ref()))
    })
    .await
    .map_err(|e| format!("移除引擎失败: {e}"))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{EngineDiscoverySpec, VersionPartSpec};
    use serde_json::json;
    use std::fs;

    fn sample_model(engine: &str, cmd: &str, proxy: &str) -> ModelConfig {
        ModelConfig {
            id: "TestModel".to_string(),
            engine: engine.to_string(),
            name: "org/test".to_string(),
            description: "Engine-1M-off".to_string(),
            capabilities: json!({}),
            metadata: json!({}),
            env: Vec::new(),
            cmd: cmd.to_string(),
            proxy: proxy.to_string(),
            use_model_name: String::new(),
            aliases: Vec::new(),
            check_endpoint: "/health".to_string(),
            ttl: Some(300),
            strip_params: Vec::new(),
            set_params: serde_json::Map::new(),
        }
    }

    fn sample_unified_engine(
        id: &str,
        mode: &str,
        exe: &str,
        roots: Vec<PathBuf>,
        enabled: bool,
        binary_exists: bool,
    ) -> UnifiedEngineInfo {
        UnifiedEngineInfo {
            engine: BackendEngine {
                id: id.to_string(),
                name: format!("{id} Engine"),
                engine_family: id.to_string(),
                version: "1.0.0".to_string(),
                integration_mode: mode.to_string(),
                config_style: if mode == "managed-process" {
                    "cli-args".to_string()
                } else {
                    "external-api".to_string()
                },
                executable_path: exe.to_string(),
                base_url: if mode == "external-port" {
                    "http://127.0.0.1:8188".to_string()
                } else {
                    "http://127.0.0.1:8848".to_string()
                },
                enabled,
                ..Default::default()
            },
            source: "registry".to_string(),
            binary_exists,
            status: if !enabled {
                "disabled".to_string()
            } else if !binary_exists {
                "binary_missing".to_string()
            } else {
                "ready".to_string()
            },
            bound_models: Vec::new(),
            matched_roots: roots,
        }
    }

    #[test]
    fn binding_gate_rejects_same_basename_cross_engine_collision() {
        let reg = vec![
            sample_unified_engine(
                "engine-a",
                "managed-process",
                r"C:\runtime\engine-a\bin\runner.exe",
                vec![PathBuf::from(r"C:\runtime\engine-a")],
                true,
                true,
            ),
            sample_unified_engine(
                "engine-b",
                "managed-process",
                r"C:\runtime\engine-b\bin\runner.exe",
                vec![PathBuf::from(r"C:\runtime\engine-b")],
                true,
                true,
            ),
        ];

        // Cross-engine runner.exe must be strictly rejected
        assert_eq!(
            validate_model_binding(
                &sample_model("engine-a", r"C:\runtime\engine-b\bin\runner.exe serve m", ""),
                &reg
            )
            .status,
            "mismatch"
        );
        // Bare ambiguous `runner.exe` must also be rejected when 2 engines share basename
        assert_eq!(
            validate_model_binding(&sample_model("engine-a", "runner.exe serve m", ""), &reg)
                .status,
            "mismatch"
        );
        // Matching own directory succeeds
        assert_eq!(
            validate_model_binding(
                &sample_model("engine-a", r"C:\runtime\engine-a\bin\runner.exe serve m", ""),
                &reg
            )
            .status,
            "ready"
        );
    }

    #[test]
    fn binding_gate_allows_sibling_versions_under_same_dir_glob() {
        let reg = vec![sample_unified_engine(
            "llamacpp",
            "managed-process",
            r"C:\runtime\llama-b6000-bin\llama-server.exe",
            vec![
                PathBuf::from(r"C:\runtime\llama-b5000-bin"),
                PathBuf::from(r"C:\runtime\llama-b6000-bin"),
            ],
            true,
            true,
        )];

        assert_eq!(
            validate_model_binding(
                &sample_model(
                    "llamacpp",
                    r"C:\runtime\llama-b5000-bin\llama-server.exe -m a",
                    ""
                ),
                &reg
            )
            .status,
            "ready"
        );
    }

    #[test]
    fn discovery_rejects_path_traversal_and_absolute_escapes() {
        assert!(discovery::validate_rel_pattern("dirGlob", "../escape").is_err());
        assert!(discovery::validate_rel_pattern("exeCandidates", r"C:\Windows\cmd.exe").is_err());
        assert!(discovery::validate_rel_pattern("exeCandidates", r"\\server\share\a.exe").is_err());
        assert!(discovery::validate_rel_pattern("exeCandidates", "/etc/passwd").is_err());
        assert!(discovery::validate_rel_pattern("exeCandidates", "bin/runner.exe").is_ok());
        assert!(discovery::validate_rel_pattern("exeCandidates", "components/engine/*/server.exe").is_ok());
    }

    #[test]
    fn autoscan_skips_all_glob_matched_sibling_directories() {
        let tmp = std::env::temp_dir().join(format!(
            "tp_registry_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let rt = tmp.join("runtime");
        fs::create_dir_all(rt.join("llama-b5000-bin")).unwrap();
        fs::create_dir_all(rt.join("llama-b6000-bin")).unwrap();
        fs::create_dir_all(rt.join("unregistered-engine").join("bin")).unwrap();
        fs::write(rt.join("llama-b5000-bin").join("llama-server.exe"), b"").unwrap();
        fs::write(rt.join("llama-b6000-bin").join("llama-server.exe"), b"").unwrap();
        fs::write(
            rt.join("unregistered-engine").join("bin").join("myengine.exe"),
            b"",
        )
        .unwrap();

        let reg = discovery::EngineRegistryFile {
            version: 1,
            engines: vec![BackendEngine {
                id: "llamacpp".to_string(),
                name: "llama.cpp".to_string(),
                integration_mode: "managed-process".to_string(),
                config_style: "cli-args".to_string(),
                discovery: Some(EngineDiscoverySpec {
                    dir_glob: "llama-b*".to_string(),
                    exe_candidates: vec!["llama-server.exe".to_string()],
                    version_parts: vec![VersionPartSpec {
                        kind: "dir-semver".to_string(),
                        prefix: "b".to_string(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }],
        };

        let resolved = discovery::resolve_all_engines_from_parts(&reg, Some(&rt), "http://127.0.0.1:8848");
        let ids: Vec<&str> = resolved.iter().map(|r| r.engine.id.as_str()).collect();
        // Sibling version dir must NOT appear as a duplicate auto-scanned engine!
        assert_eq!(ids, vec!["llamacpp", "unregistered-engine"]);
        assert_eq!(resolved[0].engine.version, "b6000");
        assert_eq!(resolved[0].matched_roots.len(), 2);
        assert_eq!(resolved[1].source, "auto-scanned");

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn remove_engine_refuses_when_bound_and_succeeds_when_unbound() {
        let mut reg = discovery::EngineRegistryFile {
            version: 1,
            engines: vec![
                BackendEngine {
                    id: "engine-a".to_string(),
                    name: "Engine A".to_string(),
                    ..Default::default()
                },
                BackendEngine {
                    id: "engine-b".to_string(),
                    name: "Engine B".to_string(),
                    ..Default::default()
                },
            ],
        };
        let mut gw = GatewayConfig::default();
        gw.models.push((
            "demo-model".to_string(),
            sample_model("engine-a", r"C:\runtime\engine-a\bin\runner.exe serve", ""),
        ));

        assert!(remove_engine_inner("engine-a", &mut reg, Some(&gw)).is_err());
        assert!(remove_engine_inner("engine-b", &mut reg, Some(&gw)).is_ok());
        assert_eq!(reg.engines.len(), 1);
    }

    #[test]
    fn legacy_settings_migration_extracts_probe_evidence_and_drops_engine_snapshots() {
        let legacy_json = r#"{
            "gateway": { "configPath": "C:\\app\\gateway.yaml", "listenAddr": "127.0.0.1:8848" },
            "appearance": { "theme": "obsidian" },
            "engineOverrides": {
                "demo-engine": { "enabled": true, "capabilities": [{ "id": "demo-text", "confirmed": true, "status": "confirmed", "evidence": "HTTP 200" }] }
            },
            "externalEngines": [
                { "id": "comfyui-local", "name": "ComfyUI", "integrationMode": "external-port", "baseUrl": "http://127.0.0.1:8188", "enabled": true }
            ]
        }"#;

        let migrated: AppSettings = serde_json::from_str(legacy_json).expect("migrate legacy settings");
        assert_eq!(
            migrated.probe_evidence.get("demo-engine").map(|v| v.len()),
            Some(1)
        );
        let mig = migrated.pending_legacy_migration.as_ref().expect("pending mig");
        assert_eq!(mig.external_engines.len(), 1);

        let serialized = serde_json::to_string(&migrated).expect("serialize v3");
        assert!(!serialized.contains("\"engines\""));
        assert!(!serialized.contains("\"engineOverrides\""));
        assert!(!serialized.contains("\"externalEngines\""));
        assert!(serialized.contains("\"probeEvidence\""));
    }

    #[test]
    fn binding_gate_rejects_dotdot_traversal_escape() {
        let reg = vec![
            sample_unified_engine(
                "engine-a",
                "managed-process",
                r"C:\runtime\engine-a\bin\runner.exe",
                vec![PathBuf::from(r"C:\runtime\engine-a")],
                true,
                true,
            ),
            sample_unified_engine(
                "engine-b",
                "managed-process",
                r"C:\runtime\engine-b\bin\runner.exe",
                vec![PathBuf::from(r"C:\runtime\engine-b")],
                true,
                true,
            ),
        ];

        assert_eq!(
            validate_model_binding(
                &sample_model(
                    "engine-a",
                    r"C:\runtime\engine-a\..\engine-b\bin\runner.exe serve m",
                    ""
                ),
                &reg
            )
            .status,
            "mismatch"
        );
    }

    #[test]
    fn binding_gate_rejects_alien_exe_passing_own_root_script_arg() {
        let mut engine_c = sample_unified_engine(
            "engine-c",
            "managed-process",
            r"C:\runtime\engine-c\components\engine\0.1.0\server.exe",
            vec![PathBuf::from(r"C:\runtime\engine-c")],
            true,
            true,
        );
        engine_c.engine.config_style = "json-config".to_string();
        engine_c.engine.wrapper_script_path =
            r"C:\runtime\engine-c\components\control\0.1.1\serve\server.py".to_string();
        let reg = vec![engine_c];

        // Alien engine .exe passing an engine-c-owned .py argument MUST be rejected
        assert_eq!(
            validate_model_binding(
                &sample_model(
                    "engine-c",
                    r"C:\runtime\engine-b\bin\runner.exe --hook C:\runtime\engine-c\components\control\0.1.1\serve\server.py",
                    ""
                ),
                &reg
            )
            .status,
            "mismatch"
        );

        // Legitimate Python interpreter invoking engine-c's wrapper script MUST pass
        assert_eq!(
            validate_model_binding(
                &sample_model(
                    "engine-c",
                    r"C:\runtime\engine-c\components\control\0.1.1\python\python.exe -B C:\runtime\engine-c\components\control\0.1.1\serve\server.py --config x",
                    ""
                ),
                &reg
            )
            .status,
            "ready"
        );
    }

    #[test]
    fn malformed_engines_yaml_fails_checked_load_without_wiping() {
        let tmp = std::env::temp_dir().join(format!(
            "tp_malformed_yaml_test_{}.yaml",
            std::process::id()
        ));
        let broken = "version: 1\nengines:\n  - id: [unclosed\n";
        fs::write(&tmp, broken).unwrap();
        let res = discovery::load_registry_file_from(&tmp);
        assert!(res.is_err());
        assert_eq!(fs::read_to_string(&tmp).unwrap(), broken);
        let _ = fs::remove_file(&tmp);
    }
}
