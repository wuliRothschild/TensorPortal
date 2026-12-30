use crate::gateway_config::{split_command_tokens, GatewayConfig, ModelConfig};
use crate::log_hub::LogHub;
use crate::telemetry::iso_timestamp_now;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex as AsyncMutex;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(windows)]
struct JobHandle(isize);

#[cfg(windows)]
impl JobHandle {
    fn create_kill_on_close() -> Option<Self> {
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return None;
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                windows_sys::Win32::Foundation::CloseHandle(h);
                return None;
            }
            Some(Self(h as isize))
        }
    }

    fn assign_process(&self, proc_handle: *mut core::ffi::c_void) -> bool {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        if self.0 == 0 || proc_handle.is_null() {
            return false;
        }
        unsafe { AssignProcessToJobObject(self.0 as HANDLE, proc_handle as HANDLE) != 0 }
    }

    fn terminate_and_close(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        if self.0 != 0 {
            unsafe {
                let h = self.0 as HANDLE;
                let _ = TerminateJobObject(h, 0);
                let _ = CloseHandle(h);
            }
            self.0 = 0;
        }
    }
}

#[cfg(windows)]
impl Drop for JobHandle {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        if self.0 != 0 {
            unsafe {
                let _ = CloseHandle(self.0 as HANDLE);
            }
            self.0 = 0;
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RunningModelInfo {
    pub model: String,
    pub state: String,
    pub port: u16,
    pub pid: Option<u32>,
    pub started_at: String,
    pub last_used_at: String,
    pub active_requests: usize,
}

pub struct ActiveRequestGuard {
    counter: Arc<AtomicUsize>,
    last_used_epoch: Arc<AtomicU64>,
}

impl Drop for ActiveRequestGuard {
    fn drop(&mut self) {
        self.last_used_epoch.store(now_epoch_secs(), Ordering::Relaxed);
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

struct ManagedProcess {
    model_id: String,
    port: u16,
    pid: Option<u32>,
    base_url: String,
    started_at: String,
    last_used_at: Arc<Mutex<String>>,
    last_used_epoch: Arc<AtomicU64>,
    active_requests: Arc<AtomicUsize>,
    ttl_secs: u64,
    child: Option<Child>,
    #[cfg(windows)]
    job: Option<JobHandle>,
}

impl ManagedProcess {
    fn to_info(&self, state: &str) -> RunningModelInfo {
        let last_used_at = self
            .last_used_at
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        RunningModelInfo {
            model: self.model_id.clone(),
            state: state.to_string(),
            port: self.port,
            pid: self.pid,
            started_at: self.started_at.clone(),
            last_used_at,
            active_requests: self.active_requests.load(Ordering::Relaxed),
        }
    }
}

pub struct ReadyEndpoint {
    pub model: ModelConfig,
    pub base_url: String,
    pub _guard: Option<ActiveRequestGuard>,
}

#[derive(Clone)]
pub struct ProcessSupervisor {
    config: Arc<RwLock<GatewayConfig>>,
    logs: LogHub,
    http: reqwest::Client,
    processes: Arc<Mutex<HashMap<String, ManagedProcess>>>,
    lifecycle_lock: Arc<AsyncMutex<()>>,
}

impl ProcessSupervisor {
    pub fn new(config: Arc<RwLock<GatewayConfig>>, logs: LogHub, http: reqwest::Client) -> Self {
        Self {
            config,
            logs,
            http,
            processes: Arc::new(Mutex::new(HashMap::new())),
            lifecycle_lock: Arc::new(AsyncMutex::new(())),
        }
    }

    pub fn spawn_watchdog(&self) -> tokio::task::JoinHandle<()> {
        let sup = self.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(10)).await;
                let now = now_epoch_secs();
                let mut due: Vec<(String, u64)> = Vec::new();
                if let Ok(mut guard) = sup.processes.lock() {
                    let mut dead = Vec::new();
                    for (id, proc) in guard.iter_mut() {
                        if let Some(child) = proc.child.as_mut() {
                            if matches!(child.try_wait(), Ok(Some(_))) {
                                dead.push(id.clone());
                                continue;
                            }
                        }
                        if proc.ttl_secs > 0
                            && proc.active_requests.load(Ordering::Relaxed) == 0
                        {
                            let last = proc.last_used_epoch.load(Ordering::Relaxed);
                            if now.saturating_sub(last) >= proc.ttl_secs {
                                due.push((id.clone(), proc.ttl_secs));
                            }
                        }
                    }
                    for d in dead {
                        sup.logs
                            .push_proxy(format!("[supervisor] 检测到模型 `{d}` 后端进程已自行退出，已清理状态"));
                        guard.remove(&d);
                    }
                }
                for (id, ttl) in due {
                    sup.logs.push_proxy(format!(
                        "[watchdog] 模型 `{id}` 空闲超过 {ttl}s，正在自动卸载释放显存"
                    ));
                    let _ = sup.unload_model(&id).await;
                }
            }
        })
    }

    pub fn running_list(&self) -> Vec<RunningModelInfo> {
        let mut out = Vec::new();
        if let Ok(mut guard) = self.processes.lock() {
            let mut dead = Vec::new();
            for (id, proc) in guard.iter_mut() {
                if let Some(child) = proc.child.as_mut() {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        dead.push(id.clone());
                        continue;
                    }
                }
                out.push(proc.to_info("ready"));
            }
            for d in dead {
                guard.remove(&d);
            }
        }
        out
    }

    fn acquire_if_running(&self, model: &ModelConfig) -> Option<ReadyEndpoint> {
        let mut guard = self.processes.lock().ok()?;
        let proc = guard.get_mut(&model.id)?;
        if let Some(child) = proc.child.as_mut() {
            if matches!(child.try_wait(), Ok(Some(_))) {
                guard.remove(&model.id);
                return None;
            }
        }
        proc.active_requests.fetch_add(1, Ordering::SeqCst);
        let now_str = iso_timestamp_now();
        if let Ok(mut ts) = proc.last_used_at.lock() {
            *ts = now_str;
        }
        proc.last_used_epoch.store(now_epoch_secs(), Ordering::Relaxed);
        Some(ReadyEndpoint {
            model: model.clone(),
            base_url: proc.base_url.clone(),
            _guard: Some(ActiveRequestGuard {
                counter: proc.active_requests.clone(),
                last_used_epoch: proc.last_used_epoch.clone(),
            }),
        })
    }

    fn pick_free_port(&self, start_port: u16) -> Result<u16, String> {
        let in_use: HashSet<u16> = self
            .processes
            .lock()
            .map(|g| g.values().map(|p| p.port).collect())
            .unwrap_or_default();
        for p in start_port..=65000 {
            if in_use.contains(&p) {
                continue;
            }
            if TcpListener::bind(("127.0.0.1", p)).is_ok() {
                return Ok(p);
            }
        }
        Err("未找到可用的本地上游监听端口".to_string())
    }

    pub async fn ensure_ready(&self, requested: &str) -> Result<ReadyEndpoint, String> {
        let (model, cfg_snapshot) = {
            let cfg = self
                .config
                .read()
                .map_err(|_| "配置锁已损坏".to_string())?;
            let m = cfg
                .resolve_model(requested)
                .cloned()
                .ok_or_else(|| format!("未配置模型: {requested}"))?;
            (m, cfg.clone())
        };

        // Strict Model <-> Engine binding gate: refuse before touching any running GPU peer.
        let model_for_gate = model.clone();
        let cfg_for_gate = cfg_snapshot.clone();
        let binding = tokio::task::spawn_blocking(move || {
            let settings = crate::settings::load_settings_sync();
            let registry = crate::engines::resolve_unified_engines(&settings, Some(&cfg_for_gate));
            crate::engines::validate_model_binding(&model_for_gate, &registry)
        })
        .await
        .map_err(|e| format!("引擎绑定校验任务异常: {e}"))?;
        if binding.status != "ready" {
            let msg = binding.error.unwrap_or_else(|| {
                format!(
                    "模型 `{}` 绑定的后端引擎状态异常 ({})",
                    model.id, binding.status
                )
            });
            self.logs.push_proxy(format!("[supervisor] REFUSE: {msg}"));
            return Err(msg);
        }

        if model.cmd.is_empty() && !model.proxy.is_empty() {
            return Ok(ReadyEndpoint {
                base_url: model.proxy.clone(),
                model,
                _guard: None,
            });
        }

        if let Some(ready) = self.acquire_if_running(&model) {
            return Ok(ready);
        }

        let _lock = self.lifecycle_lock.lock().await;
        if let Some(ready) = self.acquire_if_running(&model) {
            return Ok(ready);
        }

        // Swap out any exclusive peers in shared routing groups before starting
        let peers = cfg_snapshot.exclusive_peers(&model.id);
        let running_ids: Vec<String> = self
            .processes
            .lock()
            .map(|g| g.keys().cloned().collect())
            .unwrap_or_default();
        for peer in running_ids {
            if peers.contains(&peer) {
                self.logs.push_proxy(format!(
                    "[supervisor] gpu-exclusive 切换：正在卸载 `{peer}` 以释放显存给 `{}`",
                    model.id
                ));
                self.unload_model_inner(&peer, cfg_snapshot.unload_timeout_secs)
                    .await;
            }
        }

        let port = self.pick_free_port(cfg_snapshot.start_port)?;
        let cmd_line = model.cmd.replace("${PORT}", &port.to_string());
        let tokens = split_command_tokens(&cmd_line)?;
        let (exe, args) = tokens
            .split_first()
            .ok_or_else(|| format!("模型 `{}` 启动命令为空", model.id))?;

        self.logs.push_proxy(format!(
            "[supervisor] 正在拉起 `{}` -> 127.0.0.1:{port} ({})",
            model.id, exe
        ));

        let mut cmd = Command::new(exe);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(parent) = Path::new(exe).parent() {
            if parent.is_dir() {
                cmd.current_dir(parent);
            }
        }
        for (k, v) in &model.env {
            cmd.env(k, v);
        }
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动模型 `{}` 进程失败: {e}", model.id))?;
        let pid = child.id();

        #[cfg(windows)]
        let mut job = JobHandle::create_kill_on_close();
        #[cfg(windows)]
        if let (Some(j), Some(raw_h)) = (job.as_ref(), child.raw_handle()) {
            let _ = j.assign_process(raw_h);
        }

        if let Some(stdout) = child.stdout.take() {
            pipe_stream_to_logs(stdout, model.id.clone(), self.logs.clone());
        }
        if let Some(stderr) = child.stderr.take() {
            pipe_stream_to_logs(stderr, model.id.clone(), self.logs.clone());
        }

        let base_url = format!("http://127.0.0.1:{port}");
        let check_path = if model.check_endpoint.starts_with('/') {
            model.check_endpoint.clone()
        } else {
            format!("/{}", model.check_endpoint)
        };
        let health_url = format!("{base_url}{check_path}");
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(cfg_snapshot.health_check_timeout_secs);

        loop {
            if let Ok(Some(exit)) = child.try_wait() {
                #[cfg(windows)]
                if let Some(j) = job.as_mut() {
                    j.terminate_and_close();
                }
                let msg = format!("模型 `{}` 启动进程提前退出 ({exit})", model.id);
                self.logs.push_proxy(format!("[supervisor] ERROR: {msg}"));
                return Err(msg);
            }

            if let Ok(resp) = self
                .http
                .get(&health_url)
                .timeout(Duration::from_millis(1500))
                .send()
                .await
            {
                if resp.status().is_success() {
                    break;
                }
            }

            if tokio::time::Instant::now() >= deadline {
                #[cfg(windows)]
                if let Some(j) = job.as_mut() {
                    j.terminate_and_close();
                }
                let _ = child.kill().await;
                let msg = format!(
                    "等待模型 `{}` 健康检查超时 ({}s)",
                    model.id, cfg_snapshot.health_check_timeout_secs
                );
                self.logs.push_proxy(format!("[supervisor] ERROR: {msg}"));
                return Err(msg);
            }

            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let now_str = iso_timestamp_now();
        let active_counter = Arc::new(AtomicUsize::new(1));
        let epoch_atomic = Arc::new(AtomicU64::new(now_epoch_secs()));
        let ttl_secs = cfg_snapshot.effective_ttl_secs(&model);

        let managed = ManagedProcess {
            model_id: model.id.clone(),
            port,
            pid,
            base_url: base_url.clone(),
            started_at: now_str.clone(),
            last_used_at: Arc::new(Mutex::new(now_str)),
            last_used_epoch: epoch_atomic.clone(),
            active_requests: active_counter.clone(),
            ttl_secs,
            child: Some(child),
            #[cfg(windows)]
            job,
        };

        if let Ok(mut guard) = self.processes.lock() {
            guard.insert(model.id.clone(), managed);
        }

        self.logs.push_proxy(format!(
            "[supervisor] 模型 `{}` 已就绪 (PID={}, port={port}, ttl={}s)",
            model.id,
            pid.map(|p| p.to_string()).unwrap_or_else(|| "-".into()),
            ttl_secs
        ));

        Ok(ReadyEndpoint {
            model,
            base_url,
            _guard: Some(ActiveRequestGuard {
                counter: active_counter,
                last_used_epoch: epoch_atomic,
            }),
        })
    }

    async fn unload_model_inner(&self, model_id: &str, unload_timeout_secs: u64) {
        let proc_opt = self
            .processes
            .lock()
            .ok()
            .and_then(|mut g| g.remove(model_id));
        let Some(mut proc) = proc_opt else {
            return;
        };

        #[cfg(windows)]
        if let Some(j) = proc.job.as_mut() {
            j.terminate_and_close();
        }

        if let Some(mut child) = proc.child.take() {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(
                Duration::from_secs(unload_timeout_secs.min(10)),
                child.wait(),
            )
            .await;
        }

        // Wait briefly for OS socket/VRAM cleanup on the vacated upstream port
        for _ in 0..20 {
            if TcpListener::bind(("127.0.0.1", proc.port)).is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }

        self.logs.push_proxy(format!(
            "[supervisor] 已卸载 `{model_id}` (port {} 已释放)",
            proc.port
        ));
    }

    pub async fn unload_model(&self, requested: &str) -> Result<(), String> {
        let (canonical, timeout) = {
            let cfg = self.config.read().map_err(|_| "配置锁异常".to_string())?;
            let id = cfg
                .resolve_model(requested)
                .map(|m| m.id.clone())
                .unwrap_or_else(|| requested.to_string());
            (id, cfg.unload_timeout_secs)
        };
        let _lock = self.lifecycle_lock.lock().await;
        self.unload_model_inner(&canonical, timeout).await;
        Ok(())
    }

    pub async fn unload_all(&self) {
        let _lock = self.lifecycle_lock.lock().await;
        let ids: Vec<String> = self
            .processes
            .lock()
            .map(|g| g.keys().cloned().collect())
            .unwrap_or_default();
        let timeout = self
            .config
            .read()
            .map(|c| c.unload_timeout_secs)
            .unwrap_or(10);
        for id in ids {
            self.unload_model_inner(&id, timeout).await;
        }
    }

    /// Synchronous teardown for Application Exit paths (Job Object guarantees child termination).
    pub fn unload_all_blocking(&self) {
        let procs: Vec<ManagedProcess> = self
            .processes
            .lock()
            .map(|mut g| g.drain().map(|(_, v)| v).collect())
            .unwrap_or_default();
        for mut proc in procs {
            #[cfg(windows)]
            if let Some(j) = proc.job.as_mut() {
                j.terminate_and_close();
            }
            if let Some(mut child) = proc.child.take() {
                let _ = child.start_kill();
            }
        }
    }
}

fn pipe_stream_to_logs<R>(reader: R, model_id: String, logs: LogHub)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut br = BufReader::new(reader);
        let mut buf = Vec::with_capacity(512);
        loop {
            buf.clear();
            match br.read_until(b'\n', &mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&buf)
                        .trim_end_matches(&['\r', '\n'][..])
                        .to_string();
                    if !line.is_empty() {
                        logs.push_upstream(format!("[{model_id}] {line}"));
                    }
                }
            }
        }
    });
}
