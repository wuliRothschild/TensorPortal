use crate::autostart;
use crate::gateway::{open_config_file, GatewayManager, GatewayStatus};
use std::sync::Mutex;
use std::time::Duration;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Wry};

const TRAY_IDLE_PNG: &[u8] = include_bytes!("../icons/tray-idle.png");
const TRAY_ACTIVE_PNG: &[u8] = include_bytes!("../icons/tray-active.png");
const TRAY_OFFLINE_PNG: &[u8] = include_bytes!("../icons/tray-offline.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayVisualState {
    Offline,
    Idle,
    Active,
}

pub struct TrayHandles {
    pub tray: TrayIcon<Wry>,
    pub mi_status: MenuItem<Wry>,
    pub mi_unload: MenuItem<Wry>,
    pub mi_start: MenuItem<Wry>,
    pub mi_stop: MenuItem<Wry>,
    pub mi_autostart: MenuItem<Wry>,
    pub icon_idle: Image<'static>,
    pub icon_active: Image<'static>,
    pub icon_offline: Image<'static>,
    pub last_visual: Mutex<TrayVisualState>,
}

fn decode_png_icon(bytes: &[u8]) -> Result<Image<'static>, String> {
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("解码托盘图标失败: {e}"))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    Ok(Image::new_owned(img.into_raw(), w, h))
}

pub fn show_main_window(app: &AppHandle<Wry>) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

pub fn init_tray(app: &AppHandle<Wry>) -> Result<TrayHandles, String> {
    let icon_idle = decode_png_icon(TRAY_IDLE_PNG)?;
    let icon_active = decode_png_icon(TRAY_ACTIVE_PNG)?;
    let icon_offline = decode_png_icon(TRAY_OFFLINE_PNG)?;

    let mi_status = MenuItem::with_id(app, "tp_status", "状态: 检测中...", false, None::<&str>)
        .map_err(|e| e.to_string())?;
    let sep1 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let mi_show = MenuItem::with_id(app, "tp_show", "打开 TensorPortal 主界面", true, None::<&str>)
        .map_err(|e| e.to_string())?;
    let mi_unload = MenuItem::with_id(
        app,
        "tp_unload",
        "卸载全部模型（释放显存）",
        false,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let mi_start =
        MenuItem::with_id(app, "tp_start", "启动网关服务", false, None::<&str>)
            .map_err(|e| e.to_string())?;
    let mi_stop =
        MenuItem::with_id(app, "tp_stop", "停止网关服务", false, None::<&str>)
            .map_err(|e| e.to_string())?;
    let mi_config =
        MenuItem::with_id(app, "tp_config", "编辑 gateway.yaml", true, None::<&str>)
            .map_err(|e| e.to_string())?;
    let sep2 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let mi_autostart = MenuItem::with_id(
        app,
        "tp_autostart",
        "开机自启检测中...",
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;
    let sep3 = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let mi_quit = MenuItem::with_id(
        app,
        "tp_quit",
        "退出 TensorPortal（并卸载全部模型）",
        true,
        None::<&str>,
    )
    .map_err(|e| e.to_string())?;

    let menu = Menu::with_items(
        app,
        &[
            &mi_status,
            &sep1,
            &mi_show,
            &mi_unload,
            &mi_start,
            &mi_stop,
            &mi_config,
            &sep2,
            &mi_autostart,
            &sep3,
            &mi_quit,
        ],
    )
    .map_err(|e| e.to_string())?;

    let initial_icon = icon_offline.clone();
    let tray = TrayIconBuilder::with_id("main-tray")
        .icon(initial_icon)
        .tooltip("TensorPortal")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => {
                show_main_window(tray.app_handle());
            }
            _ => {}
        })
        .on_menu_event(|app, event| {
            let id = event.id.as_ref().to_string();
            let app_h = app.clone();
            match id.as_str() {
                "tp_show" => show_main_window(&app_h),
                "tp_config" => {
                    let _ = open_config_file();
                }
                "tp_unload" => {
                    tauri::async_runtime::spawn(async move {
                        let gw = app_h.state::<GatewayManager>();
                        let client = app_h.state::<reqwest::Client>();
                        let _ = gw.unload_all(&client).await;
                        sync_once(&app_h).await;
                    });
                }
                "tp_start" => {
                    tauri::async_runtime::spawn(async move {
                        let gw = app_h.state::<GatewayManager>();
                        let client = app_h.state::<reqwest::Client>();
                        let _ = gw.ensure_started(&client).await;
                        sync_once(&app_h).await;
                    });
                }
                "tp_stop" => {
                    tauri::async_runtime::spawn(async move {
                        let gw = app_h.state::<GatewayManager>();
                        let client = app_h.state::<reqwest::Client>();
                        let _ = gw.stop_owned(&client).await;
                        sync_once(&app_h).await;
                    });
                }
                "tp_autostart" => {
                    tauri::async_runtime::spawn(async move {
                        let cur = tokio::task::spawn_blocking(autostart::query_autostart)
                            .await
                            .unwrap_or(false);
                        let res = tokio::task::spawn_blocking(move || autostart::set_autostart(!cur))
                            .await;
                        if let Ok(Ok(payload)) = res {
                            let _ = app_h.emit("tp://autostart-changed", payload);
                        }
                        sync_once(&app_h).await;
                    });
                }
                "tp_quit" => {
                    tauri::async_runtime::spawn(async move {
                        let gw = app_h.state::<GatewayManager>();
                        let client = app_h.state::<reqwest::Client>();
                        let _ = gw.stop_owned(&client).await;
                        app_h.exit(0);
                    });
                }
                _ => {}
            }
        })
        .build(app)
        .map_err(|e| format!("初始化托盘失败: {e}"))?;

    Ok(TrayHandles {
        tray,
        mi_status,
        mi_unload,
        mi_start,
        mi_stop,
        mi_autostart,
        icon_idle,
        icon_active,
        icon_offline,
        last_visual: Mutex::new(TrayVisualState::Offline),
    })
}

fn shorten_tooltip(raw: String) -> String {
    if raw.chars().count() <= 60 {
        raw
    } else {
        let head: String = raw.chars().take(57).collect();
        format!("{head}...")
    }
}

pub async fn sync_once(app: &AppHandle<Wry>) {
    let gw = app.state::<GatewayManager>();
    let client = app.state::<reqwest::Client>();
    let status: GatewayStatus = gw.status(&client).await;
    let auto_on = tokio::task::spawn_blocking(autostart::query_autostart)
        .await
        .unwrap_or(false);

    if let Some(handles) = app.try_state::<TrayHandles>() {
        let next_visual = if !status.online {
            TrayVisualState::Offline
        } else if !status.running_models.is_empty() {
            TrayVisualState::Active
        } else {
            TrayVisualState::Idle
        };

        if let Ok(mut prev) = handles.last_visual.lock() {
            if *prev != next_visual {
                let icon = match next_visual {
                    TrayVisualState::Idle => handles.icon_idle.clone(),
                    TrayVisualState::Active => handles.icon_active.clone(),
                    TrayVisualState::Offline => handles.icon_offline.clone(),
                };
                let _ = handles.tray.set_icon(Some(icon));
                *prev = next_visual;
            }
        }

        let status_label = if !status.online {
            "状态: 已停止".to_string()
        } else if status.running_models.is_empty() {
            "状态: 运行中 · 显存空闲".to_string()
        } else {
            format!("状态: 运行中 · {}", status.running_models.join(", "))
        };
        let tooltip = if !status.online {
            "TensorPortal Native · 网关已停止".to_string()
        } else if status.running_models.is_empty() {
            "TensorPortal Native :8848 · 就绪（0 显存）".to_string()
        } else {
            format!("TensorPortal Native · {}", status.running_models.join(", "))
        };
        let auto_label = if auto_on {
            "关闭登录开机自启（当前: 已开启）"
        } else {
            "开启登录开机自启（当前: 已关闭）"
        };

        let _ = handles.tray.set_tooltip(Some(shorten_tooltip(tooltip)));
        let _ = handles.mi_status.set_text(status_label);
        let _ = handles
            .mi_unload
            .set_enabled(status.online && !status.running_models.is_empty());
        let _ = handles.mi_start.set_enabled(!status.online);
        let _ = handles.mi_stop.set_enabled(status.online);
        let _ = handles.mi_autostart.set_text(auto_label);
    }

    let _ = app.emit("tp://gateway-tick", &status);
}

pub fn spawn_sync_loop(app: AppHandle<Wry>) {
    tauri::async_runtime::spawn(async move {
        loop {
            sync_once(&app).await;
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}
