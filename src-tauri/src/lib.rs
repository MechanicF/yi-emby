mod anime4k;
mod commands;
mod config;
mod ducklog;
mod emby;
mod mpv;
mod state;
mod util;

use std::sync::{Arc, Mutex};
use tauri::Manager;

use config::Config;
use state::{AppState, PlayerShared};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // single-instance 必须第一个注册：第二实例直接唤起已有窗口后退出
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .expect("无法解析 app config dir");
            let cache_dir = app
                .path()
                .app_cache_dir()
                .expect("无法解析 app cache dir");
            let _ = std::fs::create_dir_all(&config_dir);
            let _ = std::fs::create_dir_all(&cache_dir);
            // 文件日志：app 数据目录 yiemby.log（真机排障用，脱敏见 util）
            util::set_log_path(config_dir.join("yiemby.log"));
            util::log(&format!("壹Emby {} 启动", env!("CARGO_PKG_VERSION")));
            let resource_dir = app.path().resource_dir().ok();

            let config_path = config_dir.join("config.json");
            let (cfg, dirty) = Config::load(&config_path);
            if dirty {
                // device_id 首次生成等需要立即持久化
                if let Err(e) = cfg.save(&config_path) {
                    eprintln!("[config] 初始保存失败: {e}");
                }
            }
            // 原生标题栏主题按 config settings.theme（0.4.0，默认 light；
            // Windows 走 DWM immersive dark mode）。保留原生标题栏，
            // 不做自绘无边框（Simon 2026-12-22 要求）。运行中改主题由
            // commands::set_settings 同步。tauri.conf.json 的 theme 只作
            // 窗口创建瞬间的初值，这里以 config 为准覆盖。
            if let Some(window) = app.get_webview_window("main") {
                commands::apply_caption_color(&window, &cfg.effective_theme());
            }
            // 本地代理启动即生效（Emby/DuckLog/弹幕/mpv 共用全局）
            crate::util::set_current_proxy(cfg.effective_proxy());

            app.manage(AppState {
                config: Arc::new(Mutex::new(cfg)),
                config_path,
                config_dir,
                cache_dir,
                resource_dir,
                player: Arc::new(Mutex::new(PlayerShared::default())),
                next_cache: Arc::new(Mutex::new(None)),
                suppress_close_until: Arc::new(Mutex::new(None)),
                closing: Arc::new(Mutex::new(false)),
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>().inner().clone();
                // mpv --wid 嵌入退出向父窗口发 WM_CLOSE：手动停播后
                // 2 秒内的关窗请求多半是它，不是用户点的 X，拦截之；
                // 用户真关窗先置 closing，后续 WM_CLOSE 不再拦。
                let already_closing = *state.closing.lock().unwrap();
                let suppress = state
                    .suppress_close_until
                    .lock()
                    .unwrap()
                    .map(|t| std::time::Instant::now() < t)
                    .unwrap_or(false);
                if suppress && !already_closing {
                    *state.suppress_close_until.lock().unwrap() = None;
                    crate::util::log("[window] 拦截 mpv 退出引发的关窗请求（非用户关窗）");
                    api.prevent_close();
                    return;
                }
                *state.closing.lock().unwrap() = true;
                // 关窗时停播放并上报进度（同步执行，宁可慢一点也别丢记录）
                let app = window.app_handle().clone();
                mpv::stop_current(&state, Some(&app));
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_servers,
            commands::add_server,
            commands::remove_server,
            commands::set_active_server,
            commands::get_home,
            commands::get_items,
            commands::search_items,
            commands::get_detail,
            commands::get_seasons,
            commands::get_episodes,
            commands::set_favorite,
            commands::get_favorites,
            commands::get_resume,
            commands::remove_resume,
            commands::play,
            commands::player_cmd,
            commands::player_screenshot,
            commands::player_thumb,
            commands::stop_player,
            commands::set_video_rect,
            commands::get_settings,
            commands::set_settings,
            commands::set_caption_color,
            commands::test_proxy,
            commands::danmu_match,
            commands::danmu_comments,
            commands::ducklog_login,
            commands::ducklog_logout,
            commands::check_update,
            commands::install_update,
        ])
        .run(tauri::generate_context!())
        .expect("启动 壹Emby 失败");
}
