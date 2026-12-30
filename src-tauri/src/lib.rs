mod autostart;
mod engines;
mod gateway;
mod gateway_config;
mod log_hub;
mod model_config;
mod process_supervisor;
mod router;
mod settings;
mod telemetry;
mod tray;

use gateway::GatewayManager;
use tauri::{Manager, RunEvent, WindowEvent};

pub fn run() {
    let gw_manager = GatewayManager::default();
    let gw_for_exit = gw_manager.clone();
    let http_client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main_window(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(gw_manager)
        .manage(http_client)
        .setup(|app| {
            let app_handle = app.handle().clone();
            let current_settings = settings::load_settings_sync();

            if let Some(win) = app.get_webview_window("main") {
                let _ = settings::apply_material_to_window(&win, &current_settings.appearance.material);
            }

            if let Ok(handles) = tray::init_tray(&app_handle) {
                app.manage(handles);
            }

            let startup_handle = app_handle.clone();
            let auto_gateway = current_settings.gateway.auto_start_gateway;
            tauri::async_runtime::spawn(async move {
                if auto_gateway {
                    let gw = startup_handle.state::<GatewayManager>();
                    let client = startup_handle.state::<reqwest::Client>();
                    let _ = gw.ensure_started(&client).await;
                }
                tray::spawn_sync_loop(startup_handle);
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let cfg = settings::load_settings_sync();
                if cfg.gateway.close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    window.app_handle().exit(0);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            settings::load_settings,
            settings::save_settings,
            settings::resolve_gateway_paths_cmd,
            settings::apply_window_material,
            settings::read_wallpaper_data_url,
            gateway::get_gateway_status,
            gateway::start_gateway,
            gateway::stop_gateway,
            gateway::restart_gateway,
            gateway::unload_all_models,
            gateway::open_config_file,
            gateway::open_path_in_explorer,
            gateway::open_external_url,
            gateway::get_app_memory_mb,
            autostart::get_autostart_status,
            autostart::set_autostart_enabled,
            engines::probe::probe_endpoint,
            engines::probe::http_post_json,
            engines::list_unified_engines,
            engines::set_engine_enabled,
            engines::save_engine_capabilities,
            engines::save_engine_notes,
            engines::upsert_engine,
            engines::remove_engine,
            engines::probe::probe_engine_and_capabilities,
            engines::introspect::introspect_engine_cli,
            engines::probe::run_capability_verification,
            model_config::read_gateway_yaml,
            model_config::validate_and_write_gateway_yaml,
            model_config::list_engine_json_configs,
            model_config::read_json_config_file,
            model_config::write_json_config_file,
        ])
        .build(tauri::generate_context!())
        .expect("Failed to build TensorPortal application")
        .run(move |_app, event| {
            if let RunEvent::Exit = event {
                gw_for_exit.stop_owned_blocking();
            }
        });
}
