use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const TASK_NAME: &str = r"\TensorPortal\autostart";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartResult {
    pub enabled: bool,
    pub cancelled: bool,
    pub message: String,
}

pub fn query_autostart() -> bool {
    let mut cmd = Command::new("schtasks");
    cmd.args(["/Query", "/TN", TASK_NAME, "/XML"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    match cmd.output() {
        Ok(out) if out.status.success() => {
            let xml = String::from_utf8_lossy(&out.stdout);
            xml.contains("TensorPortal.exe") || xml.contains("tensorportal")
        }
        _ => false,
    }
}

fn find_toggle_script() -> Result<PathBuf, String> {
    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            if let Some(d) = dir.as_ref() {
                let cand = d.join("scripts").join("toggle-autostart.ps1");
                if cand.exists() {
                    return Ok(cand);
                }
                dir = d.parent().map(|p| p.to_path_buf());
            } else {
                break;
            }
        }
    }
    Err("未找到 scripts\\toggle-autostart.ps1 脚本".to_string())
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(windows)]
fn run_elevated_powershell(params: &str) -> Result<u32, (u32, String)> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    let verb = to_wide_null("runas");
    let file = to_wide_null("powershell.exe");
    let parameters = to_wide_null(params);

    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = verb.as_ptr();
    sei.lpFile = file.as_ptr();
    sei.lpParameters = parameters.as_ptr();
    sei.nShow = SW_HIDE;

    let ok = unsafe { ShellExecuteExW(&mut sei) };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        if err == ERROR_CANCELLED {
            return Err((1223, "已取消管理员授权，开机自启状态未变更。".to_string()));
        }
        return Err((err, format!("请求管理员授权失败 (Win32 {err})。")));
    }

    let mut exit_code: u32 = 1;
    if !sei.hProcess.is_null() {
        unsafe {
            WaitForSingleObject(sei.hProcess, INFINITE);
            GetExitCodeProcess(sei.hProcess, &mut exit_code);
            CloseHandle(sei.hProcess);
        }
    }
    Ok(exit_code)
}

pub fn set_autostart(enable: bool) -> Result<AutostartResult, String> {
    let script = find_toggle_script()?;
    let exe = std::env::current_exe().map_err(|e| format!("无法获取当前程序路径: {e}"))?;
    let exe_str = exe.to_string_lossy();
    let script_str = script.to_string_lossy();
    let action = if enable { "enable" } else { "disable" };
    let user_id = {
        let domain = std::env::var("USERDOMAIN").unwrap_or_default();
        let user = std::env::var("USERNAME").unwrap_or_default();
        if !domain.is_empty() && !user.is_empty() {
            format!("{domain}\\{user}")
        } else {
            user
        }
    };

    let mut ps_args = format!(
        "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"{}\" -Action {} -ExePath \"{}\" -TaskFolder TensorPortal -TaskName autostart",
        script_str.replace('"', "`\""),
        action,
        exe_str.replace('"', "`\""),
    );
    if !user_id.is_empty() {
        ps_args.push_str(&format!(" -UserId \"{}\"", user_id.replace('"', "`\"")));
    }

    #[cfg(windows)]
    match run_elevated_powershell(&ps_args) {
        Ok(0) => {
            let now = query_autostart();
            let msg = if now {
                "已开启登录开机自启（计划任务 \\TensorPortal\\autostart）。"
            } else {
                "已关闭登录开机自启。"
            };
            Ok(AutostartResult {
                enabled: now,
                cancelled: false,
                message: msg.to_string(),
            })
        }
        Ok(code) => Err(format!("开机自启配置失败（脚本退出码 {code}）。")),
        Err((1223, msg)) => Ok(AutostartResult {
            enabled: query_autostart(),
            cancelled: true,
            message: msg,
        }),
        Err((_, msg)) => Err(msg),
    }

    #[cfg(not(windows))]
    Err("仅支持 Windows 计划任务开机自启".to_string())
}

#[tauri::command]
pub async fn get_autostart_status() -> bool {
    tokio::task::spawn_blocking(query_autostart)
        .await
        .unwrap_or(false)
}

#[tauri::command]
pub async fn set_autostart_enabled(enable: bool) -> Result<AutostartResult, String> {
    tokio::task::spawn_blocking(move || set_autostart(enable))
        .await
        .map_err(|e| format!("执行开机自启任务异常: {e}"))?
}
