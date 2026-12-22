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
    // panic 落盘（0.5.6 闪退排障）：任何线程 panic 都写 yiemby.log
    // （含位置与 payload，脱敏截断），再走默认 hook。日志路径在 setup
    // 里才设置，setup 前的 panic 只进 stderr。
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "未知位置".to_string());
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "非字符串 payload".to_string()
        };
        crate::util::log(&format!(
            "[panic] 线程 {:?} 在 {loc} panic: {}",
            std::thread::current().name().unwrap_or("未命名"),
            crate::util::truncate(&crate::util::redact_text(&payload), 500)
        ));
        default_hook(info);
    }));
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
            crate::util::set_ignore_ssl(cfg.settings.ignore_ssl);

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
                user_close_requested: Arc::new(Mutex::new(false)),
            });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>().inner().clone();
                // 0.5.6 闪退根因：mpv 异常退出（4K 杜比视界播放中）向父
                // 窗口发 WM_CLOSE，旧拦截只在主动停播后武装 2 秒，竞态下
                // 被当用户关窗整应用退出且无任何日志。现在：用户经自绘
                // 关闭按钮先调 request_close 置位才放行；播放中未置位的
                // CloseRequested 一律拦截、回收会话、提示用户，app 不死。
                // Alt+F4 播放中同走拦截（停播返回，再按一次正常关窗）。
                let already_closing = *state.closing.lock().unwrap();
                let user_close = *state.user_close_requested.lock().unwrap();
                let suppress = state
                    .suppress_close_until
                    .lock()
                    .unwrap()
                    .map(|t| std::time::Instant::now() < t)
                    .unwrap_or(false);
                let (session_active, intentional) = {
                    let player = state.player.lock().unwrap();
                    match &player.session {
                        Some(s) => (!s.stopped_reported, s.intentional_stop),
                        None => (player.child.is_some(), false),
                    }
                };
                if !already_closing && !user_close && (suppress || session_active) {
                    *state.suppress_close_until.lock().unwrap() = None;
                    crate::util::log(&format!(
                        "[window] 拦截非用户关窗请求（suppress={suppress} session_active={session_active} intentional={intentional}），疑似 mpv 异常退出"
                    ));
                    api.prevent_close();
                    if session_active && !intentional {
                        let app = window.app_handle().clone();
                        std::thread::spawn(move || {
                            use tauri::Emitter;
                            let _ = app.emit(
                                "player-error",
                                serde_json::json!({ "message": "播放内核异常退出，已停止播放（日志见数据目录 yiemby.log）" }),
                            );
                            mpv::finalize_session(&state, Some(&app), None, None, false);
                        });
                    }
                    return;
                }
                *state.closing.lock().unwrap() = true;
                crate::util::log("[window] 用户关窗，放行并停播放上报");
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
            commands::search_server,
            commands::get_resume_all,
            commands::tmdb_trending,
            commands::cache_stats,
            commands::clear_cache,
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
            commands::request_close,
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
