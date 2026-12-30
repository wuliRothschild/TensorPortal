use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::WebviewWindow;

static SETTINGS_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn settings_lock() -> &'static Mutex<()> {
    SETTINGS_LOCK.get_or_init(|| Mutex::new(()))
}

/// Atomically writes UTF-8 text to `path` without ever deleting the target prior to replacement.
/// Uses a unique PID+sequence temp file in the same directory and Win32 `MoveFileExW`
/// (`MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH`) on Windows.
pub fn atomic_write_text(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目标目录失败: {e}"))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".to_string());
    let tmp = path.with_file_name(format!(".{fname}.{pid}.{seq}.tmp"));

    if let Err(e) = fs::write(&tmp, content) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("写入临时文件失败: {e}"));
    }

    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::{
            MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };
        let src_w: Vec<u16> = tmp
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let ok = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            let err = std::io::Error::last_os_error();
            let _ = fs::remove_file(&tmp);
            return Err(format!("原子替换文件失败 ({}): {err}", path.display()));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("原子替换文件失败 ({}): {e}", path.display()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GatewaySettings {
    pub config_path: String,
    pub listen_addr: String,
    pub auto_start_gateway: bool,
    pub close_to_tray: bool,
}

impl Default for GatewaySettings {
    fn default() -> Self {
        Self {
            config_path: String::new(),
            listen_addr: "127.0.0.1:8848".to_string(),
            auto_start_gateway: true,
            close_to_tray: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppearanceSettings {
    pub theme: String,
    pub material: String,
    pub accent_color: String,
    pub glass_opacity: f64,
    pub blur_px: u32,
    pub wallpaper_path: String,
    pub wallpaper_opacity: f64,
    pub wallpaper_blur: u32,
    pub art_backdrop: bool,
    pub motion_level: String,
    pub compact_density: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: "obsidian".to_string(),
            material: "solid".to_string(),
            accent_color: "#38BDF8".to_string(),
            glass_opacity: 0.86,
            blur_px: 18,
            wallpaper_path: String::new(),
            wallpaper_opacity: 0.28,
            wallpaper_blur: 10,
            art_backdrop: false,
            motion_level: "rich".to_string(),
            compact_density: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct VersionPartSpec {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// `"exe-cli"` | `"text-file"` | `"json-field"` | `"dir-semver"`
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pointer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub semver: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub optional: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineDiscoverySpec {
    /// Relative directory name or single-segment `*` glob under `<workspace>/runtime/` (e.g. `"basalt-ada"`, `"llama-b*"`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dir_glob: String,
    /// Ordered relative candidate paths for the primary executable (single-segment `*` supported).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exe_candidates: Vec<String>,
    /// Ordered relative candidate paths for an optional launcher/server script wrapper.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wrapper_candidates: Vec<String>,
    /// Optional relative config directory inside the engine root.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub config_dir: String,
    /// Declarative version extraction parts joined by `" · "`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub version_parts: Vec<VersionPartSpec>,
}

impl EngineDiscoverySpec {
    pub fn is_empty(&self) -> bool {
        self.dir_glob.trim().is_empty()
            && self.exe_candidates.is_empty()
            && self.wrapper_candidates.is_empty()
            && self.config_dir.trim().is_empty()
            && self.version_parts.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EngineCapability {
    pub id: String,
    pub name: String,
    pub category: String,
    pub endpoint_path: String,
    pub probe_method: String,
    pub probe_payload: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub confirmed: bool,
    #[serde(default, skip_serializing_if = "is_unknown_status")]
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_checked_at: String,
}

fn is_unknown_status(s: &str) -> bool {
    s.is_empty() || s == "unknown"
}

impl Default for EngineCapability {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            category: "custom".to_string(),
            endpoint_path: String::new(),
            probe_method: "GET".to_string(),
            probe_payload: String::new(),
            confirmed: false,
            status: "unknown".to_string(),
            evidence: String::new(),
            last_checked_at: String::new(),
        }
    }
}

/// Machine-local probe verification evidence persisted in `%APPDATA%\TensorPortal\settings.json`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct CapabilityProbeRecord {
    pub id: String,
    pub confirmed: bool,
    pub status: String,
    pub evidence: String,
    pub last_checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackendEngine {
    pub id: String,
    pub name: String,
    pub engine_family: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
    pub integration_mode: String,
    pub config_style: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery: Option<EngineDiscoverySpec>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub executable_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub wrapper_script_path: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub working_dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub config_dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_url: String,
    pub health_path: String,
    pub models_path: String,
    pub help_flag: String,
    pub version_flag: String,
    pub default_check_endpoint: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cmd_template: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub env_defaults: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capabilities: Vec<EngineCapability>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
}

impl Default for BackendEngine {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            engine_family: "Custom".to_string(),
            version: String::new(),
            integration_mode: "external-port".to_string(),
            config_style: "external-api".to_string(),
            discovery: None,
            executable_path: String::new(),
            wrapper_script_path: String::new(),
            working_dir: String::new(),
            config_dir: String::new(),
            base_url: String::new(),
            health_path: "/health".to_string(),
            models_path: "/v1/models".to_string(),
            help_flag: "--help".to_string(),
            version_flag: "--version".to_string(),
            default_check_endpoint: "/v1/models".to_string(),
            cmd_template: String::new(),
            env_defaults: HashMap::new(),
            capabilities: Vec::new(),
            enabled: true,
            notes: String::new(),
        }
    }
}

/// Legacy v1/v2 `settings.json` fields kept solely for one-way migration into `engines.yaml` + `probeEvidence`.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct LegacyEngineOverride {
    enabled: Option<bool>,
    notes: Option<String>,
    capabilities: Vec<EngineCapability>,
}

#[derive(Debug, Clone, Default)]
pub struct LegacyEngineMigration {
    pub external_engines: Vec<BackendEngine>,
    pub enabled_overrides: HashMap<String, bool>,
    pub notes_overrides: HashMap<String, String>,
}

/// Clean v3 application settings persisted to `%APPDATA%\TensorPortal\settings.json`.
/// Engine definitions live SOLELY in portable `engines.yaml` (sibling of `gateway.yaml`).
/// `settings.json` persists ONLY gateway pointer, UI appearance, and machine-local probe evidence.
#[derive(Debug, Clone, Default)]
pub struct AppSettings {
    pub gateway: GatewaySettings,
    pub appearance: AppearanceSettings,
    pub probe_evidence: HashMap<String, Vec<CapabilityProbeRecord>>,
    pub pending_legacy_migration: Option<LegacyEngineMigration>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct AppSettingsWire {
    gateway: GatewaySettings,
    appearance: AppearanceSettings,
    probe_evidence: HashMap<String, Vec<CapabilityProbeRecord>>,
    /// Legacy v2 override map — one-way migration input only, never written back.
    engine_overrides: HashMap<String, LegacyEngineOverride>,
    /// Legacy v2 external engine list — one-way migration input only, never written back.
    external_engines: Vec<BackendEngine>,
    /// Legacy v1 snapshot array — one-way migration input only, never written back.
    engines: Vec<BackendEngine>,
}

fn extract_probe_records(caps: &[EngineCapability]) -> Vec<CapabilityProbeRecord> {
    caps.iter()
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
            status: if c.status.trim().is_empty() {
                if c.confirmed {
                    "confirmed".to_string()
                } else {
                    "unknown".to_string()
                }
            } else {
                c.status.clone()
            },
            evidence: c.evidence.clone(),
            last_checked_at: c.last_checked_at.clone(),
        })
        .collect()
}

fn normalize_legacy_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.starts_with("llama-cpp-") || lower == "llama.cpp" {
        return "llamacpp".to_string();
    }
    if lower == "audio.cpp" {
        return "audiocpp".to_string();
    }
    lower
}

impl<'de> Deserialize<'de> for AppSettings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let wire = AppSettingsWire::deserialize(deserializer)?;
        let mut settings = AppSettings {
            gateway: wire.gateway,
            appearance: wire.appearance,
            probe_evidence: wire.probe_evidence,
            pending_legacy_migration: None,
        };

        let mut mig = LegacyEngineMigration::default();
        let mut had_legacy = false;

        if !wire.engine_overrides.is_empty() {
            had_legacy = true;
            for (raw_id, ov) in wire.engine_overrides {
                let key = normalize_legacy_id(&raw_id);
                if key.is_empty() {
                    continue;
                }
                if let Some(en) = ov.enabled {
                    mig.enabled_overrides.insert(key.clone(), en);
                }
                if let Some(notes) = ov.notes {
                    if !notes.trim().is_empty() {
                        mig.notes_overrides.insert(key.clone(), notes);
                    }
                }
                let recs = extract_probe_records(&ov.capabilities);
                if !recs.is_empty() {
                    settings.probe_evidence.entry(key).or_insert(recs);
                }
            }
        }

        if !wire.external_engines.is_empty() {
            had_legacy = true;
            for mut ext in wire.external_engines {
                let key = normalize_legacy_id(&ext.id);
                if key.is_empty() {
                    continue;
                }
                ext.id = key.clone();
                let recs = extract_probe_records(&ext.capabilities);
                if !recs.is_empty() {
                    settings.probe_evidence.entry(key).or_insert(recs);
                }
                mig.external_engines.push(ext);
            }
        }

        if !wire.engines.is_empty() {
            had_legacy = true;
            for mut legacy in wire.engines {
                let key = normalize_legacy_id(&legacy.id);
                if key.is_empty() {
                    continue;
                }
                let recs = extract_probe_records(&legacy.capabilities);
                if !recs.is_empty() {
                    settings.probe_evidence.entry(key.clone()).or_insert(recs);
                }
                if legacy.integration_mode == "external-port" {
                    legacy.id = key;
                    mig.external_engines.push(legacy);
                } else if !legacy.enabled {
                    mig.enabled_overrides.insert(key, false);
                }
            }
        }

        if had_legacy {
            settings.pending_legacy_migration = Some(mig);
        }

        Ok(settings)
    }
}

impl Serialize for AppSettings {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("AppSettings", 3)?;
        state.serialize_field("gateway", &self.gateway)?;
        state.serialize_field("appearance", &self.appearance)?;
        state.serialize_field("probeEvidence", &self.probe_evidence)?;
        state.end()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedGatewayPaths {
    pub app_dir: String,
    pub config_path: String,
    pub listen_addr: String,
    pub config_exists: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortableConfig {
    gateway: Option<PortableGatewayConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortableGatewayConfig {
    config_path: Option<String>,
    listen_addr: Option<String>,
}

fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn find_relative_upward(rel: &str) -> Option<PathBuf> {
    let mut cur = Some(exe_dir());
    for _ in 0..8 {
        let dir = cur?;
        let candidate = dir.join(rel);
        if candidate.exists() {
            return Some(candidate);
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    None
}

fn resolve_path_from_base(raw: &str, base: &Path) -> PathBuf {
    let p = PathBuf::from(raw.trim());
    if p.is_absolute() {
        p
    } else {
        base.join(p)
    }
}

fn clean_win_verbatim(p: PathBuf) -> String {
    let s = p.to_string_lossy().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn read_portable_config() -> Option<(PathBuf, PortableConfig)> {
    let mut cur = Some(exe_dir());
    for _ in 0..5 {
        let dir = cur?;
        let candidate = dir.join("tensorportal.config.json");
        if candidate.is_file() {
            let text = fs::read_to_string(&candidate).ok()?;
            let clean = strip_bom(&text);
            if let Ok(cfg) = serde_json::from_str::<PortableConfig>(&clean) {
                return Some((dir, cfg));
            }
        }
        cur = dir.parent().map(|p| p.to_path_buf());
    }
    None
}

fn is_legacy_swap_path(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.contains("llama-swap") || lower.ends_with("config.yaml")
}

fn apply_portable_defaults(settings: &mut AppSettings) {
    if is_legacy_swap_path(&settings.gateway.config_path) {
        settings.gateway.config_path.clear();
    }

    if let Some((pbase, pcfg)) = read_portable_config() {
        if let Some(gw) = pcfg.gateway {
            if settings.gateway.config_path.trim().is_empty() {
                if let Some(cp) = gw.config_path {
                    if !cp.trim().is_empty() {
                        settings.gateway.config_path =
                            clean_win_verbatim(resolve_path_from_base(&cp, &pbase));
                    }
                }
            }
            if settings.gateway.listen_addr.trim().is_empty() {
                if let Some(addr) = gw.listen_addr {
                    if !addr.trim().is_empty() {
                        settings.gateway.listen_addr = addr;
                    }
                }
            }
        }
    }

    if settings.gateway.config_path.trim().is_empty() {
        if let Some(found) = find_relative_upward("gateway.yaml") {
            settings.gateway.config_path = clean_win_verbatim(found);
        }
    }
}

pub fn resolve_workspace_root(settings: &AppSettings) -> Option<PathBuf> {
    let resolved = resolve_gateway_paths(settings);
    let candidates = [resolved.config_path, resolved.app_dir];
    for raw in candidates.iter().filter(|p| !p.trim().is_empty()) {
        let start = PathBuf::from(raw.trim());
        let mut cur = if start.is_dir() {
            start
        } else {
            start
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| start.clone())
        };
        for _ in 0..8 {
            if cur.join("runtime").is_dir() {
                return Some(cur);
            }
            if !cur.pop() {
                break;
            }
        }
    }
    if let Some(runtime) = find_relative_upward("runtime") {
        return runtime.parent().map(|p| p.to_path_buf());
    }
    None
}

/// Resolves declarative `engines.yaml` strictly as a sibling of the active `gateway.yaml`.
pub fn resolve_engines_yaml_path(settings: &AppSettings) -> PathBuf {
    let gw = resolve_gateway_paths(settings);
    let cfg_path = PathBuf::from(gw.config_path.trim());
    if let Some(parent) = cfg_path.parent() {
        if !parent.as_os_str().is_empty() {
            return parent.join("engines.yaml");
        }
    }
    PathBuf::from(gw.app_dir).join("engines.yaml")
}

pub fn settings_file_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(exe_dir);
    base.join("TensorPortal").join("settings.json")
}

pub fn load_settings_sync() -> AppSettings {
    let path = settings_file_path();
    let mut had_legacy_fields = false;
    let mut settings = if path.exists() {
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| {
                let clean = strip_bom(&s);
                had_legacy_fields = clean.contains("\"engines\"")
                    || clean.contains("\"engineOverrides\"")
                    || clean.contains("\"externalEngines\"");
                serde_json::from_str::<AppSettings>(&clean).ok()
            })
            .unwrap_or_default()
    } else {
        AppSettings::default()
    };

    apply_portable_defaults(&mut settings);
    if let Some(mig) = settings.pending_legacy_migration.take() {
        crate::engines::discovery::apply_legacy_migration_if_needed(&settings, &mig);
    }
    if had_legacy_fields {
        let _ = save_settings_sync(&settings);
    }
    settings
}

pub(crate) fn strip_bom(raw: &str) -> String {
    raw.trim_start_matches('\u{feff}').to_string()
}

pub fn save_settings_sync(settings: &AppSettings) -> Result<(), String> {
    let path = settings_file_path();
    let json =
        serde_json::to_string_pretty(settings).map_err(|e| format!("序列化配置失败: {e}"))?;
    atomic_write_text(&path, &format!("{json}\n"))
}

pub fn resolve_gateway_paths(settings: &AppSettings) -> ResolvedGatewayPaths {
    let base = exe_dir();
    let cfg_p = if settings.gateway.config_path.trim().is_empty() {
        if let Some((pbase, pcfg)) = read_portable_config() {
            if let Some(cp) = pcfg.gateway.and_then(|g| g.config_path) {
                resolve_path_from_base(&cp, &pbase)
            } else {
                find_relative_upward("gateway.yaml").unwrap_or_else(|| base.join("gateway.yaml"))
            }
        } else {
            find_relative_upward("gateway.yaml").unwrap_or_else(|| base.join("gateway.yaml"))
        }
    } else {
        resolve_path_from_base(&settings.gateway.config_path, &base)
    };

    let listen = if settings.gateway.listen_addr.trim().is_empty() {
        "127.0.0.1:8848".to_string()
    } else {
        settings.gateway.listen_addr.trim().to_string()
    };

    ResolvedGatewayPaths {
        app_dir: clean_win_verbatim(base),
        config_exists: !cfg_p.as_os_str().is_empty() && cfg_p.exists(),
        config_path: clean_win_verbatim(cfg_p),
        listen_addr: listen,
    }
}

pub fn apply_material_to_window(window: &WebviewWindow, material: &str) -> Result<(), String> {
    match material {
        "mica" => window
            .set_effects(
                EffectsBuilder::new()
                    .effect(Effect::Mica)
                    .state(EffectState::Active)
                    .build(),
            )
            .map_err(|e| format!("设置 Mica 材质失败: {e}")),
        "acrylic" => window
            .set_effects(
                EffectsBuilder::new()
                    .effect(Effect::Acrylic)
                    .state(EffectState::Active)
                    .build(),
            )
            .map_err(|e| format!("设置 Acrylic 材质失败: {e}")),
        "tabbed" => window
            .set_effects(
                EffectsBuilder::new()
                    .effect(Effect::Tabbed)
                    .state(EffectState::Active)
                    .build(),
            )
            .map_err(|e| format!("设置 Tabbed 材质失败: {e}")),
        _ => window
            .set_effects(None)
            .map_err(|e| format!("清除窗口材质失败: {e}")),
    }
}

#[tauri::command]
pub fn load_settings() -> AppSettings {
    load_settings_sync()
}

#[tauri::command]
pub fn save_settings(window: WebviewWindow, settings: AppSettings) -> Result<AppSettings, String> {
    let _guard = settings_lock().lock().unwrap_or_else(|e| e.into_inner());
    let mut current = load_settings_sync();
    current.gateway = settings.gateway;
    current.appearance = settings.appearance;
    apply_portable_defaults(&mut current);
    save_settings_sync(&current)?;
    let _ = apply_material_to_window(&window, &current.appearance.material);
    Ok(current)
}

#[tauri::command]
pub fn resolve_gateway_paths_cmd(settings: Option<AppSettings>) -> ResolvedGatewayPaths {
    let s = settings.unwrap_or_else(load_settings_sync);
    resolve_gateway_paths(&s)
}

#[tauri::command]
pub fn apply_window_material(window: WebviewWindow, material: String) -> Result<(), String> {
    apply_material_to_window(&window, &material)
}

#[tauri::command]
pub fn read_wallpaper_data_url(path: String) -> Result<String, String> {
    use base64::Engine as _;
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let p = PathBuf::from(trimmed);
    if !p.exists() {
        return Err(format!("壁纸文件不存在: {trimmed}"));
    }
    let meta = fs::metadata(&p).map_err(|e| format!("读取壁纸元信息失败: {e}"))?;
    if meta.len() > 20 * 1024 * 1024 {
        return Err("壁纸图片超过 20 MB 限制，请压缩后再试".to_string());
    }
    let bytes = fs::read(&p).map_err(|e| format!("读取壁纸文件失败: {e}"))?;
    let ext = p
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("png")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        _ => "image/png",
    };
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    Ok(format!("data:{mime};base64,{b64}"))
}
