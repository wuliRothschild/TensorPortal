use crate::gateway_config::GatewayConfig;
use crate::log_hub::LogHub;
use crate::process_supervisor::ProcessSupervisor;
use crate::router::{build_router, GatewayState};
use crate::settings::{load_settings_sync, resolve_gateway_paths};
use crate::telemetry::TelemetryStore;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tauri::State;
use tauri_plugin_opener::OpenerExt;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Mutex as AsyncMutex};
use tokio::task::JoinHandle;

struct GatewayRuntime {
    config: Arc<RwLock<GatewayConfig>>,
    supervisor: ProcessSupervisor,
    logs: LogHub,
    listen_addr: String,
    shutdown_tx: oneshot::Sender<()>,
    server_task: JoinHandle<()>,
    watchdog_task: JoinHandle<()>,
    gpu_task: JoinHandle<()>,
}

#[derive(Default)]
pub struct GatewayInner {
    runtime: Option<GatewayRuntime>,
}

#[derive(Clone)]
pub struct GatewayManager {
    inner: Arc<Mutex<GatewayInner>>,
    start_lock: Arc<AsyncMutex<()>>,
}

impl Default for GatewayManager {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(GatewayInner::default())),
            start_lock: Arc::new(AsyncMutex::new(())),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayStatus {
    pub online: bool,
    pub managed_by_app: bool,
    pub pid: Option<u32>,
    pub base_url: String,
    pub running_models: Vec<String>,
    pub config_exists: bool,
    pub config_path: String,
    pub engine_mode: String,
}

pub fn listen_to_base_url(listen_addr: &str) -> String {
    let trimmed = listen_addr.trim();
    let host_port = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(rest) = trimmed.strip_prefix("0.0.0.0:") {
        format!("http://127.0.0.1:{rest}")
    } else if let Some(rest) = trimmed.strip_prefix(':') {
        format!("http://127.0.0.1:{rest}")
    } else {
        format!("http://{trimmed}")
    };
    host_port.trim_end_matches('/').to_string()
}

fn normalize_bind_addr(raw: &str) -> String {
    let s = raw
        .trim()
        .trim_start_matches("http://")
        .trim_start_matches("https://")
        .trim_end_matches('/');
    if s.is_empty() {
        "127.0.0.1:8848".to_string()
    } else if let Some(rest) = s.strip_prefix(':') {
        format!("127.0.0.1:{rest}")
    } else {
        s.to_string()
    }
}

impl GatewayManager {
    pub fn apply_parsed_config(&self, parsed: GatewayConfig) {
        if let Ok(guard) = self.inner.lock() {
            if let Some(rt) = guard.runtime.as_ref() {
                if let Ok(mut w) = rt.config.write() {
                    *w = parsed;
                    rt.logs
                        .push_proxy("[config] 已验证并热重载 gateway.yaml 配置");
                }
            }
        }
    }

    pub async fn status(&self, _client: &reqwest::Client) -> GatewayStatus {
        let settings = load_settings_sync();
        let resolved = resolve_gateway_paths(&settings);
        let fallback_base = listen_to_base_url(&resolved.listen_addr);

        let (online, running_models, base_url) = {
            let guard = self.inner.lock().ok();
            if let Some(rt) = guard.as_ref().and_then(|g| g.runtime.as_ref()) {
                let running = rt
                    .supervisor
                    .running_list()
                    .into_iter()
                    .map(|r| r.model)
                    .collect();
                (true, running, listen_to_base_url(&rt.listen_addr))
            } else {
                (false, Vec::new(), fallback_base)
            }
        };

        GatewayStatus {
            online,
            managed_by_app: online,
            pid: if online { Some(std::process::id()) } else { None },
            base_url,
            running_models,
            config_exists: resolved.config_exists,
            config_path: resolved.config_path,
            engine_mode: "tensorportal-native".to_string(),
        }
    }

    pub async fn ensure_started(&self, client: &reqwest::Client) -> Result<GatewayStatus, String> {
        let _guard = self.start_lock.lock().await;
        if self
            .inner
            .lock()
            .map(|g| g.runtime.is_some())
            .unwrap_or(false)
        {
            return Ok(self.status(client).await);
        }

        let settings = load_settings_sync();
        let resolved = resolve_gateway_paths(&settings);
        if !resolved.config_exists {
            return Err(format!("未找到网关配置文件: {}", resolved.config_path));
        }

        let parsed = GatewayConfig::load_from_file(Path::new(&resolved.config_path))?;
        let max_body_mb = parsed.max_request_body_mb;
        let bind_str = normalize_bind_addr(&resolved.listen_addr);
        let addr: SocketAddr = bind_str
            .parse()
            .map_err(|e| format!("监听地址 `{bind_str}` 无效: {e}"))?;

        let listener = TcpListener::bind(addr)
            .await
            .map_err(|e| format!("无法绑定原生网关端口 {bind_str}: {e}"))?;

        let config = Arc::new(RwLock::new(parsed));
        let logs = LogHub::default();
        let telemetry = TelemetryStore::default();
        telemetry.sample_gpu_once();

        let http = client.clone();
        let supervisor = ProcessSupervisor::new(config.clone(), logs.clone(), http.clone());
        let state = GatewayState {
            config_path: resolved.config_path.clone(),
            config: config.clone(),
            supervisor: supervisor.clone(),
            telemetry: telemetry.clone(),
            logs: logs.clone(),
            http,
        };

        let router = build_router(state, max_body_mb);
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

        logs.push_proxy(format!(
            "[gateway] TensorPortal 原生网关已启动并监听 http://{bind_str} ({})",
            resolved.config_path
        ));

        let watchdog_task = supervisor.spawn_watchdog();
        let gpu_task = telemetry.clone().spawn_sampler();
        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown_rx.await;
                })
                .await;
        });

        if let Ok(mut inner) = self.inner.lock() {
            inner.runtime = Some(GatewayRuntime {
                config,
                supervisor,
                logs,
                listen_addr: bind_str,
                shutdown_tx,
                server_task,
                watchdog_task,
                gpu_task,
            });
        }

        Ok(self.status(client).await)
    }

    pub async fn unload_all(&self, _client: &reqwest::Client) -> Result<(), String> {
        let sup = {
            let guard = self.inner.lock().map_err(|e| e.to_string())?;
            guard.runtime.as_ref().map(|r| r.supervisor.clone())
        };
        if let Some(s) = sup {
            s.unload_all().await;
        }
        Ok(())
    }

    pub async fn stop_owned(&self, _client: &reqwest::Client) -> Result<(), String> {
        let rt_opt = {
            let mut guard = self.inner.lock().map_err(|e| e.to_string())?;
            guard.runtime.take()
        };
        if let Some(rt) = rt_opt {
            rt.logs.push_proxy("[gateway] 正在卸载运行中模型并关闭原生网关...");
            rt.supervisor.unload_all().await;
            let _ = rt.shutdown_tx.send(());
            rt.watchdog_task.abort();
            rt.gpu_task.abort();
            let _ = tokio::time::timeout(Duration::from_secs(3), rt.server_task).await;
        }
        Ok(())
    }

    pub fn stop_owned_blocking(&self) {
        let rt_opt = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            guard.runtime.take()
        };
        if let Some(rt) = rt_opt {
            rt.supervisor.unload_all_blocking();
            let _ = rt.shutdown_tx.send(());
            rt.watchdog_task.abort();
            rt.gpu_task.abort();
            rt.server_task.abort();
        }
    }
}

#[tauri::command]
pub async fn get_gateway_status(
    gw: State<'_, GatewayManager>,
    client: State<'_, reqwest::Client>,
) -> Result<GatewayStatus, String> {
    Ok(gw.status(&client).await)
}

#[tauri::command]
pub async fn start_gateway(
    gw: State<'_, GatewayManager>,
    client: State<'_, reqwest::Client>,
) -> Result<GatewayStatus, String> {
    gw.ensure_started(&client).await
}

#[tauri::command]
pub async fn stop_gateway(
    gw: State<'_, GatewayManager>,
    client: State<'_, reqwest::Client>,
) -> Result<GatewayStatus, String> {
    gw.stop_owned(&client).await?;
    Ok(gw.status(&client).await)
}

#[tauri::command]
pub async fn restart_gateway(
    gw: State<'_, GatewayManager>,
    client: State<'_, reqwest::Client>,
) -> Result<GatewayStatus, String> {
    gw.stop_owned(&client).await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    gw.ensure_started(&client).await
}

#[tauri::command]
pub async fn unload_all_models(
    gw: State<'_, GatewayManager>,
    client: State<'_, reqwest::Client>,
) -> Result<(), String> {
    gw.unload_all(&client).await
}

#[tauri::command]
pub fn open_config_file() -> Result<(), String> {
    let settings = load_settings_sync();
    let resolved = resolve_gateway_paths(&settings);
    if !resolved.config_exists {
        return Err(format!("未找到配置文件: {}", resolved.config_path));
    }
    #[cfg(windows)]
    {
        Command::new("notepad.exe")
            .arg(&resolved.config_path)
            .spawn()
            .map_err(|e| format!("打开编辑器失败: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub fn open_path_in_explorer(path: String) -> Result<(), String> {
    let target = path.trim();
    if target.is_empty() {
        return Err("路径为空".to_string());
    }
    let p = Path::new(target);
    let dir = if p.is_file() {
        p.parent().unwrap_or(p)
    } else {
        p
    };
    #[cfg(windows)]
    {
        Command::new("explorer.exe")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("打开资源管理器失败: {e}"))?;
    }
    Ok(())
}

#[tauri::command]
pub fn open_external_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("仅支持打开 http/https 链接".to_string());
    }
    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|e| format!("打开外部链接失败: {e}"))
}

#[tauri::command]
pub fn get_app_memory_mb() -> f64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            return (pmc.WorkingSetSize as f64) / (1024.0 * 1024.0);
        }
    }
    0.0
}
