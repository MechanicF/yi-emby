//! 壹Emby Electron 版 Rust sidecar：复用 Tauri 版全部后端逻辑
//! （emby/mpv/config/ducklog/commands 等模块原样 include），
//! 用本地 fake `tauri` 模块垫片替代 Tauri 运行时：
//! - AppHandle::emit -> stdout JSON lines 事件
//! - State/WebviewWindow -> 垫片类型（hwnd/scale 由 Electron 经 env 注入）
//! - #[tauri::command] -> proc-macro 桩（普通函数）
//! 协议（stdin/stdout JSON lines）：
//!   请求 {id, cmd, args} -> 响应 {id, ok, result|error}
//!   事件 {event, payload}（无 id）

#![allow(dead_code)]

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[path = "../../src-tauri/src/anime4k.rs"]
mod anime4k;
#[path = "../../src-tauri/src/commands.rs"]
mod commands;
#[path = "../../src-tauri/src/config.rs"]
mod config;
#[path = "../../src-tauri/src/danmaku.rs"]
mod danmaku;
#[path = "../../src-tauri/src/ducklog.rs"]
mod ducklog;
#[path = "../../src-tauri/src/emby.rs"]
mod emby;
#[path = "../../src-tauri/src/imgproxy.rs"]
mod imgproxy;
#[path = "../../src-tauri/src/mpv.rs"]
mod mpv;
#[path = "../../src-tauri/src/playstate.rs"]
mod playstate;
#[path = "../../src-tauri/src/secret.rs"]
mod secret;
#[path = "../../src-tauri/src/state.rs"]
mod state;
#[path = "../../src-tauri/src/util.rs"]
mod util;

use serde_json::{json, Value};
use state::{AppState, PlayerShared};
use tauri::{AppHandle, State, WebviewWindow};

fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake};
    struct Nop;
    impl Wake for Nop {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Arc::new(Nop).into();
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(v) => return v,
            Poll::Pending => std::thread::sleep(std::time::Duration::from_millis(2)),
        }
    }
}

fn arg<'a>(args: &'a Value, camel: &str, snake: &str) -> Option<&'a Value> {
    args.get(camel).or_else(|| args.get(snake))
}
fn s(args: &Value, camel: &str, snake: &str) -> String {
    arg(args, camel, snake).and_then(|v| v.as_str()).unwrap_or("").to_string()
}
fn so(args: &Value, camel: &str, snake: &str) -> Option<String> {
    arg(args, camel, snake).and_then(|v| v.as_str()).map(|x| x.to_string())
}
fn i(args: &Value, camel: &str, snake: &str) -> i64 {
    arg(args, camel, snake).and_then(|v| v.as_i64()).unwrap_or(0)
}
fn f(args: &Value, camel: &str, snake: &str) -> f64 {
    arg(args, camel, snake).and_then(|v| v.as_f64()).unwrap_or(0.0)
}
fn io(args: &Value, camel: &str, snake: &str) -> Option<i64> {
    arg(args, camel, snake).and_then(|v| v.as_i64())
}
fn b(args: &Value, camel: &str, snake: &str) -> bool {
    arg(args, camel, snake).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn dispatch(st: &AppState, cmd: &str, args: &Value) -> Result<Value, String> {
    let app = AppHandle;
    let win = WebviewWindow;
    let state = State(st);
    macro_rules! ok {
        ($e:expr) => {
            serde_json::to_value($e).map_err(|e| e.to_string())
        };
    }
    match cmd {
        "list_servers" => ok!(commands::list_servers(state)),
        "add_server" => ok!(block_on(commands::add_server(state, s(args, "name", "name"), s(args, "address", "address"), s(args, "username", "username"), s(args, "password", "password")))?),
        "remove_server" => ok!(commands::remove_server(state, s(args, "id", "id"))?),
        "set_active_server" => ok!(commands::set_active_server(state, s(args, "id", "id"))?),
        "rename_server" => ok!(commands::rename_server(state, s(args, "id", "id"), s(args, "name", "name"))?),
        "get_home" => ok!(block_on(commands::get_home(state))?),
        "get_home_all" => ok!(block_on(commands::get_home_all(state))?),
        "get_items" => ok!(block_on(commands::get_items(state, s(args, "parentId", "parent_id"), i(args, "start", "start"), i(args, "limit", "limit"), so(args, "sort", "sort"), so(args, "collectionType", "collection_type")))?),
        "search_items" => ok!(block_on(commands::search_items(state, s(args, "query", "query")))?),
        "search_server" => ok!(block_on(commands::search_server(state, s(args, "serverId", "server_id"), s(args, "query", "query")))?),
        "tmdb_trending" => ok!(block_on(commands::tmdb_trending(state))?),
        "get_resume_all" => ok!(block_on(commands::get_resume_all(state))?),
        "cache_stats" => ok!(block_on(commands::cache_stats(state))?),
        "clear_cache" => ok!(block_on(commands::clear_cache(state, s(args, "kind", "kind")))?),
        "get_detail" => ok!(block_on(commands::get_detail(state, s(args, "itemId", "item_id")))?),
        "get_other_versions" => ok!(block_on(commands::get_other_versions(state, s(args, "name", "name"), so(args, "seriesName", "series_name"), s(args, "itemType", "item_type"), io(args, "year", "year"), io(args, "tmdbId", "tmdb_id"), io(args, "seasonNumber", "season_number"), io(args, "episodeNumber", "episode_number"), so(args, "currentServerId", "current_server_id")))?),
        "sync_version_progress" => ok!(block_on(commands::sync_version_progress(state, s(args, "fromServerId", "from_server_id"), s(args, "fromItemId", "from_item_id"), s(args, "toServerId", "to_server_id"), s(args, "toItemId", "to_item_id")))?),
        "get_seasons" => ok!(block_on(commands::get_seasons(state, s(args, "seriesId", "series_id")))?),
        "get_episodes" => ok!(block_on(commands::get_episodes(state, s(args, "seriesId", "series_id"), s(args, "seasonId", "season_id")))?),
        "set_favorite" => ok!(block_on(commands::set_favorite(state, s(args, "itemId", "item_id"), b(args, "favorite", "favorite")))?),
        "get_resume" => ok!(block_on(commands::get_resume(state))?),
        "remove_resume" => ok!(block_on(commands::remove_resume(state, s(args, "itemId", "item_id"), so(args, "serverId", "server_id")))?),
        "get_favorites" => ok!(block_on(commands::get_favorites(state))?),
        "play" => ok!(block_on(commands::play(app, win, state, s(args, "itemId", "item_id"), so(args, "mediaSourceId", "media_source_id"), i(args, "startTicks", "start_ticks"), { let a = s(args, "anime4k", "anime4k"); if a.is_empty() { "auto".into() } else { a } }, so(args, "voOverride", "vo_override"), so(args, "hwdecOverride", "hwdec_override")))?),
        "player_cmd" => ok!(block_on(commands::player_cmd(win, state, s(args, "cmd", "cmd"), args.get("value").cloned().unwrap_or(Value::Null), args.get("direct").cloned()))?),
        "texture_event" => ok!(block_on(commands::texture_event(app, state, args.clone()))?),
        "texture_fallback" => ok!(block_on(commands::texture_fallback(app, win, state, i(args, "generation", "generation"), s(args, "reason", "reason")))?),
        "player_screenshot" => ok!(block_on(commands::player_screenshot(state))?),
        "player_thumb" => ok!(commands::player_thumb(state, f(args, "timeSec", "time_sec"), i(args, "x", "x"), i(args, "y", "y"))?),
        "stop_player" => ok!(block_on(commands::stop_player(app, state))?),
        "request_close" => { commands::request_close(state); ok!(Value::Null) }
        "set_video_rect" => ok!(commands::set_video_rect(win, state, f(args, "x", "x"), f(args, "y", "y"), f(args, "width", "width"), f(args, "height", "height"))?),
        "set_caption_color" => { commands::set_caption_color(win, s(args, "mode", "mode")); ok!(Value::Null) }
        "get_settings" => ok!(commands::get_settings(state)),
        "set_settings" => {
            let settings: config::SettingsDto = serde_json::from_value(args.get("settings").cloned().unwrap_or(Value::Null)).map_err(|e| e.to_string())?;
            ok!(commands::set_settings(win, state, settings)?)
        }
        "test_proxy" => ok!(block_on(commands::test_proxy(state, so(args, "proxyUrl", "proxy_url")))?),
        "get_ducklog_watched" => ok!(block_on(commands::get_ducklog_watched(state, i(args, "tmdbId", "tmdb_id"), so(args, "itemId", "item_id")))?),
        "calibrate_resume" => ok!(block_on(commands::calibrate_resume(state, args.get("items").and_then(|v| v.as_array()).cloned().unwrap_or_default()))?),
        "ducklog_login" => ok!(block_on(commands::ducklog_login(state))?),
        "ducklog_logout" => ok!(commands::ducklog_logout(state)?),
        "danmu_match_candidates" => ok!(block_on(commands::danmu_match_candidates(state, s(args, "title", "title"), arg(args, "episode", "episode").and_then(|v| v.as_i64()), arg(args, "force", "force").and_then(|v| v.as_bool())))?),
        "danmu_match" => ok!(block_on(commands::danmu_match(state, s(args, "title", "title"), arg(args, "episode", "episode").and_then(|v| v.as_i64())))?),
        "danmu_comments" => ok!(block_on(commands::danmu_comments(state, i(args, "episodeId", "episode_id")))?),
        "check_update" => ok!(block_on(commands::check_update(app))?),
        "install_update" => ok!(block_on(commands::install_update(app))?),
        "__set_window" => {
            tauri::MAIN_HWND.store(i(args, "hwnd", "hwnd") as isize, std::sync::atomic::Ordering::Relaxed);
            let scale = f(args, "scaleFactor", "scale_factor");
            if scale > 0.0 {
                tauri::SCALE_X1000.store((scale * 1000.0) as isize, std::sync::atomic::Ordering::Relaxed);
            }
            ok!(Value::Null)
        }
        other => Err(format!("未知命令 {other}")),
    }
}

fn env_dir(key: &str, fallback: PathBuf) -> PathBuf {
    std::env::var_os(key).map(PathBuf::from).unwrap_or(fallback)
}

fn main() {
    // 0.6.1：sidecar 必须 PerMonitorV2 DPI 感知，否则 GetClientRect/SetWindowPos
    // 被系统虚拟化（真机日志 client=1536 而物理宽 1920），mpv rect 全错位。
    #[cfg(windows)]
    unsafe {
        #[link(name = "user32")]
        extern "system" { fn SetProcessDpiAwarenessContext(ctx: isize) -> i32; }
        SetProcessDpiAwarenessContext(-4); // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
    }
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| appdata.clone());
    let config_dir = env_dir("YIEMBY_CONFIG_DIR", appdata.join("lol.1e.nepemby"));
    let cache_dir = env_dir("YIEMBY_CACHE_DIR", local.join("lol.1e.nepemby"));
    let resource_dir = std::env::var_os("YIEMBY_RESOURCE_DIR").map(PathBuf::from);
    if let Ok(h) = std::env::var("YIEMBY_HWND") {
        if let Ok(h) = h.parse::<isize>() {
            tauri::MAIN_HWND.store(h, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let _ = std::fs::create_dir_all(&config_dir);
    let _ = std::fs::create_dir_all(&cache_dir);
    let logs_dir = util::migrate_logs(&config_dir);
    util::set_log_path(logs_dir.join("yiemby.log"));
    util::log(&format!("壹Emby sidecar {} 启动 (Electron)", env!("CARGO_PKG_VERSION")));
    let config_path = config_dir.join("config.json");
    let (cfg, dirty) = config::Config::load(&config_path);
    if dirty {
        let _ = cfg.save(&config_path);
    }
    util::set_current_proxy(cfg.effective_proxy());
    util::set_ignore_ssl(cfg.settings.ignore_ssl);
    imgproxy::start(cache_dir.join("images"), cfg.settings.image_cache_mb, cfg.settings.image_cache_refresh_days);
    let st = AppState {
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
    };
    tauri::emit_line("__ready", json!({ "version": env!("CARGO_PKG_VERSION") }));
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let cmd = req.get("cmd").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let args = req.get("args").cloned().unwrap_or(json!({}));
        // 每命令一线程，避免长命令（播放/登录）堵住 player_cmd/stop
        let st2 = st.clone();
        std::thread::spawn(move || {
            let resp = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| dispatch(&st2, &cmd, &args))) {
                Ok(Ok(result)) => json!({ "id": id, "ok": true, "result": result }),
                Ok(Err(e)) => json!({ "id": id, "ok": false, "error": e }),
                Err(_) => json!({ "id": id, "ok": false, "error": "后端内部错误（panic 已记录日志）" }),
            };
            tauri::respond_line(resp);
        });
    }
    // stdin 关闭 = Electron 退出，停播放回收 mpv
    mpv::stop_current(&st, None);
}
