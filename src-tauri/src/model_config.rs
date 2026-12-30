//! Gateway `gateway.yaml` 与各引擎 JSON 配置文件的读写 / 校验 / 热重载命令。

use crate::gateway::GatewayManager;
use crate::gateway_config::GatewayConfig;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use tauri::State;

const SAVE_TMP: &str = ".gateway.tensorportal-save.tmp";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayYamlPayload {
    pub path: String,
    pub exists: bool,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JsonConfigPayload {
    pub path: String,
    pub exists: bool,
    pub raw_text: String,
    pub value: serde_json::Value,
}

fn gateway_config_path() -> String {
    crate::settings::resolve_gateway_paths(&crate::settings::load_settings_sync()).config_path
}

fn strip_bom(raw: &str) -> &str {
    raw.trim_start_matches('\u{feff}')
}

fn normalize_crlf(content: &str) -> String {
    let mut out = content
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\n', "\r\n");
    if !out.ends_with("\r\n") {
        out.push_str("\r\n");
    }
    out
}

fn atomic_replace(tmp: &Path, dest: &Path) -> Result<(), String> {
    if fs::rename(tmp, dest).is_ok() {
        return Ok(());
    }
    fs::copy(tmp, dest).map_err(|e| format!("写入 gateway.yaml 失败: {e}"))?;
    let _ = fs::remove_file(tmp);
    Ok(())
}

#[tauri::command]
pub fn read_gateway_yaml() -> Result<GatewayYamlPayload, String> {
    let path = gateway_config_path();
    let file = PathBuf::from(path.trim());
    if file.as_os_str().is_empty() || !file.is_file() {
        return Ok(GatewayYamlPayload {
            path,
            exists: false,
            content: String::new(),
        });
    }
    let raw = fs::read_to_string(&file).map_err(|e| format!("读取 gateway.yaml 失败: {e}"))?;
    Ok(GatewayYamlPayload {
        path,
        exists: true,
        content: strip_bom(&raw).to_string(),
    })
}

#[tauri::command]
pub async fn validate_and_write_gateway_yaml(
    gw: State<'_, GatewayManager>,
    content: String,
) -> Result<String, String> {
    let normalized = normalize_crlf(&content);
    let parsed = GatewayConfig::parse_yaml_str(&normalized)
        .map_err(|e| format!("gateway.yaml 校验失败:\n{e}"))?;
    let parsed_for_check = parsed.clone();
    tokio::task::spawn_blocking(move || {
        let settings = crate::settings::load_settings_sync();
        crate::engines::validate_gateway_bindings_for_save(&parsed_for_check, &settings)
    })
    .await
    .map_err(|e| format!("引擎绑定校验任务异常: {e}"))?
    .map_err(|e| format!("模型-引擎绑定校验失败:\n{e}"))?;

    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let paths = crate::settings::resolve_gateway_paths(&crate::settings::load_settings_sync());
        let config = PathBuf::from(paths.config_path.trim());
        let parent = config
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| format!("gateway.yaml 路径无效: {}", config.display()))?;
        if !parent.is_dir() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
        let save_tmp = parent.join(SAVE_TMP);
        let written = (|| -> Result<(), String> {
            fs::write(&save_tmp, normalized.as_bytes())
                .map_err(|e| format!("写入临时保存文件失败: {e}"))?;
            atomic_replace(&save_tmp, &config)
        })();
        let _ = fs::remove_file(&save_tmp);
        written
    })
    .await
    .map_err(|e| format!("gateway.yaml 写入任务异常: {e}"))??;

    gw.apply_parsed_config(parsed);
    Ok("原生校验通过，已原子写入并热重载 gateway.yaml".to_string())
}

#[tauri::command]
pub fn list_engine_json_configs(dir: String) -> Result<Vec<String>, String> {
    let target = PathBuf::from(dir.trim());
    if dir.trim().is_empty() || !target.is_dir() {
        return Ok(Vec::new());
    }
    let entries = fs::read_dir(&target).map_err(|e| format!("读取配置目录失败: {e}"))?;
    let mut out: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_json = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("json"))
            .unwrap_or(false);
        if is_json && path.is_file() {
            out.push(path.to_string_lossy().to_string());
        }
    }
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    Ok(out)
}

#[tauri::command]
pub fn read_json_config_file(path: String) -> Result<JsonConfigPayload, String> {
    let file = PathBuf::from(path.trim());
    if file.as_os_str().is_empty() || !file.is_file() {
        return Ok(JsonConfigPayload {
            path,
            exists: false,
            raw_text: String::new(),
            value: serde_json::json!({}),
        });
    }
    let raw = fs::read_to_string(&file).map_err(|e| format!("读取 JSON 配置失败: {e}"))?;
    let raw = strip_bom(&raw);
    let value = if raw.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str::<serde_json::Value>(raw)
            .map_err(|e| format!("解析 JSON 配置失败: {e}"))?
    };
    Ok(JsonConfigPayload {
        path,
        exists: true,
        raw_text: raw.to_string(),
        value,
    })
}

#[tauri::command]
pub fn write_json_config_file(
    path: String,
    value: serde_json::Value,
    indent_spaces: Option<usize>,
) -> Result<String, String> {
    let indent = indent_spaces.unwrap_or(1).clamp(1, 4);
    let pad = vec![b' '; indent];

    let mut buf: Vec<u8> = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(&pad);
    let mut serializer = serde_json::Serializer::with_formatter(&mut buf, formatter);
    value
        .serialize(&mut serializer)
        .map_err(|e| format!("序列化 JSON 配置失败: {e}"))?;

    let mut text = String::from_utf8(buf).map_err(|e| format!("JSON 文本编码失败: {e}"))?;
    text = text.replace('\n', "\r\n");
    if !text.ends_with("\r\n") {
        text.push_str("\r\n");
    }

    let file = PathBuf::from(path.trim());
    if file.as_os_str().is_empty() {
        return Err("JSON 配置路径为空".to_string());
    }
    if let Some(parent) = file.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
    }
    fs::write(&file, text.as_bytes()).map_err(|e| format!("写入 JSON 配置失败: {e}"))?;
    Ok(path)
}
