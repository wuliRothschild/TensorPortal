use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::window::{Effect, EffectState, EffectsBuilder};
use tauri::WebviewWindow;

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
    pub theme: String,        // obsidian | liquid-glass | aurora | daylight | swiss-optical | liquid-mercury | studio-console | ceramic-arch
    pub material: String,     // solid | mica | acrylic | tabbed
    pub accent_color: String, // hex
    pub glass_opacity: f32,   // 0.25 .. 0.96
    pub blur_px: u32,         // 0 .. 40
    pub wallpaper_path: String,
    pub wallpaper_opacity: f32, // 0.05 .. 0.85
    pub wallpaper_blur: u32,    // 0 .. 32
    pub art_backdrop: bool,
    pub motion_level: String,   // rich | subtle | reduced
    pub compact_density: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: "obsidian".to_string(),
            material: "solid".to_string(),
            accent_color: "#38BDF8".to_string(),
            glass_opacity: 0.72,
            blur_px: 20,
            wallpaper_path: String::new(),
            wallpaper_opacity: 0.28,
            wallpaper_blur: 10,
            art_backdrop: false,
            motion_level: "rich".to_string(),
            compact_density: false,
        }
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
    pub confirmed: bool,
    pub status: String,
    pub evidence: String,
    pub last_checked_at: String,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackendEngine {
    pub id: String,
    pub name: String,
    pub engine_family: String,
    pub version: String,
    pub integration_mode: String,
    pub config_style: String,
    pub executable_path: String,
    pub wrapper_script_path: String,
    pub working_dir: String,
    pub config_dir: String,
    pub base_url: String,
    pub health_path: String,
    pub models_path: String,
    pub help_flag: String,
    pub version_flag: String,
    pub default_check_endpoint: String,
    pub cmd_template: String,
    pub env_defaults: std::collections::HashMap<String, String>,
    pub capabilities: Vec<EngineCapability>,
    pub enabled: bool,
    pub notes: String,
}

impl Default for BackendEngine {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            engine_family: "Custom".to_string(),
            version: String::new(),
            integration_mode: "managed-process".to_string(),
            config_style: "cli-args".to_string(),
            executable_path: String::new(),
            wrapper_script_path: String::new(),
            working_dir: String::new(),
            config_dir: String::new(),
            base_url: String::new(),
            health_path: "/health".to_string(),
            models_path: "/v1/models".to_string(),
            help_flag: "--help".to_string(),
            version_flag: "--version".to_string(),
            default_check_endpoint: String::new(),
            cmd_template: String::new(),
            env_defaults: std::collections::HashMap::new(),
            capabilities: Vec::new(),
            enabled: true,
            notes: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppSettings {
    pub gateway: GatewaySettings,
    pub appearance: AppearanceSettings,
    pub engines: Vec<BackendEngine>,
}

impl Default for AppSettings {
    fn default() -> Self {
        let mut settings = Self {
            gateway: GatewaySettings::default(),
            appearance: AppearanceSettings::default(),
            engines: Vec::new(),
        };
        apply_portable_defaults(&mut settings);
        settings.engines = default_engines(&settings);
        settings
    }
}

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct AppSettingsShadow {
    gateway: GatewaySettings,
    appearance: AppearanceSettings,
    engines: Vec<serde_json::Value>,
    extensions: Vec<serde_json::Value>,
}

fn value_looks_like_engine(value: &serde_json::Value) -> bool {
    ["engineFamily", "capabilities", "integrationMode", "configStyle"]
        .iter()
        .any(|key| value.get(*key).is_some())
}

impl<'de> Deserialize<'de> for AppSettings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let shadow = AppSettingsShadow::deserialize(deserializer)?;
        let mut engines: Vec<BackendEngine> = shadow
            .engines
            .iter()
            .filter(|v| value_looks_like_engine(v))
            .filter_map(|v| serde_json::from_value::<BackendEngine>(v.clone()).ok())
            .collect();
        if engines.is_empty() {
            engines = shadow
                .extensions
                .iter()
                .filter(|v| value_looks_like_engine(v))
                .filter_map(|v| serde_json::from_value::<BackendEngine>(v.clone()).ok())
                .collect();
        }
        Ok(AppSettings {
            gateway: shadow.gateway,
            appearance: shadow.appearance,
            engines,
        })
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
        state.serialize_field("engines", &self.engines)?;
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
    pub asr_script_path: String,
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

pub(crate) fn find_relative_upward(rel: &str) -> Option<PathBuf> {
    let mut cur = exe_dir();
    for _ in 0..5 {
        let cand = cur.join(rel);
        if cand.exists() {
            return fs::canonicalize(&cand).ok().or(Some(cand));
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn resolve_path_from_base(raw: &str, base: &Path) -> PathBuf {
    let p = PathBuf::from(raw.trim());
    if p.is_absolute() {
        p
    } else {
        let joined = base.join(&p);
        fs::canonicalize(&joined).unwrap_or(joined)
    }
}

pub(crate) fn clean_win_verbatim(p: PathBuf) -> String {
    let s = p.to_string_lossy().to_string();
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

fn read_portable_config() -> Option<(PathBuf, PortableConfig)> {
    let mut cur = exe_dir();
    for _ in 0..5 {
        let cand = cur.join("tensorportal.config.json");
        if cand.exists() {
            if let Ok(raw) = fs::read_to_string(&cand) {
                if let Ok(cfg) = serde_json::from_str::<PortableConfig>(&raw) {
                    return Some((cur, cfg));
                }
            }
        }
        if !cur.pop() {
            break;
        }
    }
    None
}

fn is_legacy_swap_path(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("llama-swap")
}

fn apply_portable_defaults(settings: &mut AppSettings) {
    if is_legacy_swap_path(&settings.gateway.config_path) {
        settings.gateway.config_path.clear();
    }

    if let Some((base_dir, pcfg)) = read_portable_config() {
        if let Some(gw) = pcfg.gateway {
            if settings.gateway.config_path.trim().is_empty() {
                if let Some(cp) = gw.config_path {
                    if !is_legacy_swap_path(&cp) {
                        settings.gateway.config_path =
                            clean_win_verbatim(resolve_path_from_base(&cp, &base_dir));
                    }
                }
            }
            if settings.gateway.listen_addr.trim().is_empty() {
                if let Some(la) = gw.listen_addr {
                    if !la.trim().is_empty() {
                        settings.gateway.listen_addr = la;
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

fn default_engines(settings: &AppSettings) -> Vec<BackendEngine> {
    crate::engines::discover_local_engines_with_settings(settings)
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

pub fn settings_file_path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(exe_dir);
    base.join("TensorPortal").join("settings.json")
}

pub fn load_settings_sync() -> AppSettings {
    let path = settings_file_path();
    let mut settings = if path.exists() {
        fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str::<AppSettings>(&strip_bom(&s)).ok())
            .unwrap_or_default()
    } else {
        AppSettings::default()
    };

    apply_portable_defaults(&mut settings);
    if settings.engines.is_empty() {
        settings.engines = crate::engines::discover_local_engines_with_settings(&settings);
    } else {
        let defaults = crate::engines::discover_local_engines_with_settings(&settings);
        for engine in settings.engines.iter_mut() {
            let Some(fresh) = defaults.iter().find(|d| d.id == engine.id) else {
                continue;
            };
            if engine.executable_path.trim().is_empty() && !fresh.executable_path.is_empty() {
                engine.executable_path = fresh.executable_path.clone();
            }
            if engine.wrapper_script_path.trim().is_empty() && !fresh.wrapper_script_path.is_empty() {
                engine.wrapper_script_path = fresh.wrapper_script_path.clone();
            }
            if engine.working_dir.trim().is_empty() && !fresh.working_dir.is_empty() {
                engine.working_dir = fresh.working_dir.clone();
            }
            if engine.config_dir.trim().is_empty() && !fresh.config_dir.is_empty() {
                engine.config_dir = fresh.config_dir.clone();
            }
            if engine.version.trim().is_empty() && !fresh.version.is_empty() {
                engine.version = fresh.version.clone();
            }
            if engine.notes.contains("llama-swap") && !fresh.notes.is_empty() {
                engine.notes = fresh.notes.clone();
            }
        }
    }
    settings
}

pub(crate) fn strip_bom(raw: &str) -> String {
    raw.trim_start_matches('\u{feff}').to_string()
}

pub fn save_settings_sync(settings: &AppSettings) -> Result<(), String> {
    let path = settings_file_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| format!("序列化配置失败: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("写入配置失败: {e}"))?;
    Ok(())
}

pub fn resolve_gateway_paths(settings: &AppSettings) -> ResolvedGatewayPaths {
    let base = exe_dir();
    let cfg_p = if settings.gateway.config_path.trim().is_empty()
        || is_legacy_swap_path(&settings.gateway.config_path)
    {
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

    let asr_p = find_relative_upward(r"runtime\stt\qwen3_asr.ps1")
        .map(clean_win_verbatim)
        .unwrap_or_default();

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
        asr_script_path: asr_p,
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
            .map_err(|e| format!("设置 Tabbed 云母材质失败: {e}")),
        _ => window
            .set_effects(None)
            .map_err(|e| format!("重置窗体材质失败: {e}")),
    }
}

#[tauri::command]
pub fn load_settings() -> AppSettings {
    load_settings_sync()
}

#[tauri::command]
pub fn save_settings(window: WebviewWindow, settings: AppSettings) -> Result<AppSettings, String> {
    save_settings_sync(&settings)?;
    let _ = apply_material_to_window(&window, &settings.appearance.material);
    Ok(settings)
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
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let p = Path::new(trimmed);
    if !p.exists() {
        return Err("壁纸文件不存在".to_string());
    }
    let meta = fs::metadata(p).map_err(|e| format!("读取壁纸信息失败: {e}"))?;
    if meta.len() > 25 * 1024 * 1024 {
        return Err("壁纸图片超过 25 MB，请选用更轻量的图片".to_string());
    }
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png")
        .to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => "image/png",
    };
    let bytes = fs::read(p).map_err(|e| format!("读取壁纸失败: {e}"))?;
    Ok(format!("data:{mime};base64,{}", B64.encode(bytes)))
}
