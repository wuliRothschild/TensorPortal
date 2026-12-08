use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::process::{Command, Stdio};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::System;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MAX_GPU_SAMPLES: usize = 120;
const MAX_ACTIVITY_ROWS: usize = 200;

#[derive(Debug, Clone, Serialize)]
pub struct GpuSample {
    pub timestamp: String,
    pub id: u32,
    pub name: String,
    pub uuid: String,
    pub temp_c: f64,
    pub temperature_c: f64,
    pub gpu_util_pct: f64,
    pub mem_util_pct: f64,
    pub mem_used_mb: f64,
    pub mem_total_mb: f64,
    pub fan_speed_pct: f64,
    pub power_draw_w: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityTokenDetails {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub prompt_per_second: f64,
    pub tokens_per_second: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ActivityRow {
    pub id: u64,
    pub timestamp: String,
    pub src: String,
    pub model: String,
    pub task: String,
    pub route: String,
    pub req_path: String,
    pub resp_content_type: String,
    pub resp_status_code: u16,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub prompt_tokens_per_second: f64,
    pub tokens_per_second: f64,
    pub duration_ms: u64,
    pub tokens: ActivityTokenDetails,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct MetricsStats {
    pub total_requests: u64,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_tokens: u64,
}

pub struct ActivityInput {
    pub model: String,
    pub req_path: String,
    pub resp_content_type: String,
    pub resp_status_code: u16,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_tokens: u64,
    pub prompt_tokens_per_second: f64,
    pub tokens_per_second: f64,
    pub duration_ms: u64,
}

#[derive(Default)]
struct TelemetryInner {
    gpu_history: VecDeque<GpuSample>,
    activity: VecDeque<ActivityRow>,
    stats: MetricsStats,
    next_id: u64,
    hardware_cached: Option<Value>,
}

#[derive(Clone, Default)]
pub struct TelemetryStore {
    inner: Arc<RwLock<TelemetryInner>>,
}

/// Converts UNIX epoch seconds into an ISO-8601 `+08:00` timestamp using Hinnant's algorithm.
pub fn iso_timestamp_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        + 8 * 3600;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}+08:00")
}

fn parse_nvml_num(raw: &str) -> f64 {
    raw.trim().parse::<f64>().unwrap_or(0.0)
}

fn query_nvidia_smi() -> Vec<GpuSample> {
    let mut cmd = Command::new("nvidia-smi");
    cmd.args([
        "--query-gpu=index,name,uuid,temperature.gpu,utilization.gpu,memory.used,memory.total,fan.speed,power.draw",
        "--format=csv,noheader,nounits",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let text = String::from_utf8_lossy(&out.stdout);
    let ts = iso_timestamp_now();
    let mut samples = Vec::new();

    for line in text.lines() {
        let cols: Vec<&str> = line.split(',').collect();
        if cols.len() < 9 {
            continue;
        }
        let id = cols[0].trim().parse::<u32>().unwrap_or(0);
        let name = cols[1].trim().to_string();
        let uuid = cols[2].trim().to_string();
        let temp = parse_nvml_num(cols[3]);
        let util = parse_nvml_num(cols[4]);
        let mem_used = parse_nvml_num(cols[5]);
        let mem_total = parse_nvml_num(cols[6]);
        let fan = parse_nvml_num(cols[7]);
        let power = parse_nvml_num(cols[8]);
        let mem_pct = if mem_total > 0.0 {
            (mem_used * 100.0) / mem_total
        } else {
            0.0
        };

        samples.push(GpuSample {
            timestamp: ts.clone(),
            id,
            name,
            uuid,
            temp_c: temp,
            temperature_c: temp,
            gpu_util_pct: util,
            mem_util_pct: mem_pct,
            mem_used_mb: mem_used,
            mem_total_mb: mem_total,
            fan_speed_pct: fan,
            power_draw_w: power,
        });
    }
    samples
}

fn collect_static_hardware(latest_gpu: Option<&GpuSample>) -> Value {
    let mut sys = System::new();
    sys.refresh_cpu_list(sysinfo::CpuRefreshKind::everything());
    sys.refresh_memory();

    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let cpu_vendor = sys
        .cpus()
        .first()
        .map(|c| c.vendor_id().trim().to_string())
        .unwrap_or_default();
    let physical = System::physical_core_count().unwrap_or_else(|| sys.cpus().len());
    let logical = sys.cpus().len();
    let mem_bytes = sys.total_memory();
    let os_name = System::long_os_version()
        .or_else(System::name)
        .unwrap_or_else(|| "Windows".to_string());
    let os_ver = System::os_version().unwrap_or_default();

    let accelerators = if let Some(gpu) = latest_gpu {
        json!([{
            "index": gpu.id,
            "kind": "gpu",
            "vendor": "NVIDIA",
            "model": gpu.name,
            "memory_total_mb": gpu.mem_total_mb
        }])
    } else {
        json!([])
    };

    json!({
        "schema_version": 1,
        "captured_at": iso_timestamp_now(),
        "capture": {
            "scope": "inference_host",
            "method": "native",
            "detector": { "name": "tensorportal-native", "version": env!("CARGO_PKG_VERSION") }
        },
        "architecture": {
            "name": std::env::consts::ARCH,
            "raw_name": std::env::consts::ARCH
        },
        "operating_system": {
            "family": std::env::consts::OS,
            "name": os_name,
            "version": os_ver
        },
        "cpu": {
            "vendor": cpu_vendor,
            "model": cpu_brand,
            "socket_count": 1,
            "physical_core_count": physical,
            "logical_thread_count": logical
        },
        "memory": {
            "capacity_bytes": mem_bytes
        },
        "accelerators": accelerators
    })
}

impl TelemetryStore {
    pub fn sample_gpu_once(&self) {
        let gpus = query_nvidia_smi();
        if gpus.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.inner.write() {
            for sample in gpus {
                if guard.gpu_history.len() >= MAX_GPU_SAMPLES {
                    guard.gpu_history.pop_front();
                }
                guard.gpu_history.push_back(sample);
            }
        }
    }

    pub fn spawn_sampler(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                let store = self.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    store.sample_gpu_once();
                })
                .await;
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        })
    }

    pub fn hardware_json(&self) -> Value {
        if let Ok(guard) = self.inner.read() {
            if let Some(cached) = &guard.hardware_cached {
                return cached.clone();
            }
        }
        let latest = self.latest_gpu();
        let hw = collect_static_hardware(latest.as_ref());
        if let Ok(mut guard) = self.inner.write() {
            guard.hardware_cached = Some(hw.clone());
        }
        hw
    }

    pub fn latest_gpu(&self) -> Option<GpuSample> {
        self.inner
            .read()
            .ok()
            .and_then(|g| g.gpu_history.back().cloned())
    }

    pub fn performance_json(&self) -> Value {
        let stats: Vec<GpuSample> = self
            .inner
            .read()
            .map(|g| g.gpu_history.iter().cloned().collect())
            .unwrap_or_default();
        json!({
            "enabled": true,
            "gpu_stats": stats
        })
    }

    pub fn stats_json(&self) -> MetricsStats {
        self.inner
            .read()
            .map(|g| g.stats.clone())
            .unwrap_or_default()
    }

    pub fn activity_json(&self) -> Value {
        let rows: Vec<ActivityRow> = self
            .inner
            .read()
            .map(|g| g.activity.iter().cloned().collect())
            .unwrap_or_default();
        json!({ "data": rows })
    }

    pub fn record_activity(&self, input: ActivityInput) {
        if let Ok(mut guard) = self.inner.write() {
            guard.next_id += 1;
            let id = guard.next_id;
            guard.stats.total_requests += 1;
            guard.stats.total_input_tokens += input.input_tokens;
            guard.stats.total_output_tokens += input.output_tokens;
            guard.stats.total_cache_tokens += input.cache_tokens;

            let row = ActivityRow {
                id,
                timestamp: iso_timestamp_now(),
                src: "ip:127.0.0.1".to_string(),
                model: input.model,
                task: "chat".to_string(),
                route: "local".to_string(),
                req_path: input.req_path,
                resp_content_type: input.resp_content_type,
                resp_status_code: input.resp_status_code,
                input_tokens: input.input_tokens,
                output_tokens: input.output_tokens,
                cache_tokens: input.cache_tokens,
                prompt_tokens_per_second: input.prompt_tokens_per_second,
                tokens_per_second: input.tokens_per_second,
                duration_ms: input.duration_ms,
                tokens: ActivityTokenDetails {
                    input_tokens: input.input_tokens,
                    output_tokens: input.output_tokens,
                    cache_tokens: input.cache_tokens,
                    prompt_per_second: input.prompt_tokens_per_second,
                    tokens_per_second: input.tokens_per_second,
                },
            };

            if guard.activity.len() >= MAX_ACTIVITY_ROWS {
                guard.activity.pop_back();
            }
            guard.activity.push_front(row);
        }
    }
}
