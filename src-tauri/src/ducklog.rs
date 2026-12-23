//! DuckLog 集成（Trakt v2 兼容 API）。
//!
//! - API:  https://ducklog-api.feifeiduck.cn
//! - Auth: https://ducklog.feifeiduck.cn
//! - OAuth 2.0 Authorization Code + PKCE (S256)，loopback redirect
//!   http://127.0.0.1:28822/callback，本地 TcpListener 等回调，state 校验，超时 5 分钟。
//! - client_id 来自用户 settings，代码里绝不编造/硬编码任何真实凭据；
//!   无 client_id / 未登录 / 无 tmdb_id 时 scrobble 静默跳过。
//! - token 刷新轮换：临过期或 401 时用 refresh_token 换新，并保存轮换后的新 refresh_token。
//! - scrobble 进度为百分比；>=80% 由服务端计为已看（客户端只如实上报）。

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::config::{Config, DucklogTokens};
use crate::util;

pub const API_BASE: &str = "https://ducklog-api.feifeiduck.cn";
pub const AUTH_BASE: &str = "https://ducklog.feifeiduck.cn";
pub const REDIRECT_URI: &str = "http://127.0.0.1:28822/callback";
const CALLBACK_PORT: u16 = 28822;
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

fn agent() -> ureq::Agent {
    agent_timeout(20)
}

fn agent_timeout(secs: u64) -> ureq::Agent {
    crate::util::with_current_proxy(
        ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(secs))
            .timeout_connect(Duration::from_secs(8.min(secs)))
            .timeout_read(Duration::from_secs(secs)),
    )
    .build()
}

// ---------------------------------------------------------------------------
// scrobble payload（纯逻辑，可单测）
// ---------------------------------------------------------------------------

/// 构造 scrobble 请求体。
/// - movie:   { "movie": { "ids": { "trakt": <tmdb_id> } }, "progress": pct }
/// - episode: { "show": { "ids": { "trakt": <show tmdb_id> } },
///              "episode": { "season": n, "number": n }, "progress": pct }
/// 无 tmdb_id（或 episode 缺季/集号）返回 None，调用方静默跳过。
pub fn build_scrobble_payload(
    is_episode: bool,
    tmdb_id: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    progress_pct: f64,
) -> Option<Value> {
    let tmdb_id = tmdb_id.filter(|id| *id > 0)?;
    let progress = progress_pct.clamp(0.0, 100.0);
    if is_episode {
        let season = season_number.filter(|n| *n >= 0)?;
        let number = episode_number.filter(|n| *n > 0)?;
        Some(json!({
            "show": { "ids": { "trakt": tmdb_id } },
            "episode": { "season": season, "number": number },
            "progress": progress,
        }))
    } else {
        Some(json!({
            "movie": { "ids": { "trakt": tmdb_id } },
            "progress": progress,
        }))
    }
}

pub fn build_favorite_payload(is_show: bool, tmdb_id: Option<i64>) -> Option<Value> {
    let tmdb_id = tmdb_id.filter(|id| *id > 0)?;
    Some(if is_show {
        json!({ "shows": [{ "ids": { "trakt": tmdb_id } }] })
    } else {
        json!({ "movies": [{ "ids": { "trakt": tmdb_id } }] })
    })
}

// ---------------------------------------------------------------------------
// token 管理
// ---------------------------------------------------------------------------

fn save_tokens(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
    tokens: DucklogTokens,
) {
    let mut cfg = config.lock().unwrap();
    cfg.ducklog = Some(tokens);
    if let Err(e) = cfg.save(config_path) {
        eprintln!("[ducklog] 保存 token 失败: {e}");
    }
}

/// 用 refresh_token 换新 token（轮换：保存服务端返回的新 refresh_token，
/// 若响应未带新 refresh_token 则保留旧的）。成功返回新 access_token。
fn refresh_tokens(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
) -> Result<String, String> {
    let (client_id, refresh_token, username) = {
        let cfg = config.lock().unwrap();
        let tokens = cfg
            .ducklog
            .as_ref()
            .ok_or("DuckLog 未登录")?;
        (
            cfg.effective_ducklog_client_id(),
            tokens.refresh_token.clone(),
            tokens.username.clone(),
        )
    };
    if client_id.is_empty() {
        return Err("未填写 DuckLog client_id".to_string());
    }
    if refresh_token.is_empty() {
        return Err("DuckLog refresh_token 为空，需要重新登录".to_string());
    }
    let resp = agent()
        .post(&format!("{AUTH_BASE}/oauth/token"))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_json(json!({
            "client_id": client_id,
            "refresh_token": refresh_token,
            "grant_type": "refresh_token",
            "redirect_uri": REDIRECT_URI,
        }))
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => { crate::util::log(&format!("[ducklog] token 刷新失败 HTTP {code}")); "DuckLog 登录已失效，请重新登录".to_string() }
            ureq::Error::Transport(t) => { crate::util::log(&format!("[ducklog] token 刷新失败: {t}")); "DuckLog 登录已失效，请重新登录".to_string() }
        })?;
    let v: Value = resp
        .into_json()
        .map_err(|e| { crate::util::log(&format!("[ducklog] token 刷新响应无效: {e}")); "DuckLog 响应异常，请重新登录".to_string() })?;
    let access_token = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or("DuckLog token 刷新响应缺少 access_token")?
        .to_string();
    let new_refresh = v
        .get("refresh_token")
        .and_then(|x| x.as_str())
        .map(|x| x.to_string())
        .unwrap_or(refresh_token);
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64()).unwrap_or(0);
    save_tokens(
        config,
        config_path,
        DucklogTokens {
            access_token: access_token.clone(),
            refresh_token: new_refresh,
            expires_at: if expires_in > 0 {
                util::now_unix() + expires_in
            } else {
                0
            },
            username,
        },
    );
    Ok(access_token)
}

/// 取可用的 (client_id, access_token)：未登录/无 client_id 返回 None（静默跳过）；
/// 临过期（60 秒内）先刷新，刷新失败也返回 None 并打日志。
fn usable_token(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
) -> Option<(String, String)> {
    let (client_id, access_token, expires_at) = {
        let cfg = config.lock().unwrap();
        let tokens = cfg.ducklog.as_ref()?;
        (
            cfg.effective_ducklog_client_id(),
            tokens.access_token.clone(),
            tokens.expires_at,
        )
    };
    if client_id.is_empty() || access_token.is_empty() {
        return None;
    }
    if expires_at > 0 && expires_at - util::now_unix() < 60 {
        match refresh_tokens(config, config_path) {
            Ok(new_token) => return Some((client_id, new_token)),
            Err(e) => {
                eprintln!("[ducklog] {e}");
                return None;
            }
        }
    }
    Some((client_id, access_token))
}

// ---------------------------------------------------------------------------
// scrobble 发送
// ---------------------------------------------------------------------------

/// 发送 scrobble（action: "start" | "pause" | "stop"）。
/// 未登录 / 无 client_id / 无 tmdb_id 时静默跳过；网络失败只打日志，不影响播放。
pub fn scrobble(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
    action: &str,
    is_episode: bool,
    tmdb_id: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    progress_pct: f64,
) {
    let Some(payload) =
        build_scrobble_payload(is_episode, tmdb_id, season_number, episode_number, progress_pct)
    else {
        return; // 无 tmdb_id 等，静默跳过
    };
    let Some((client_id, access_token)) = usable_token(config, config_path) else {
        return; // 未登录 / 无 client_id，静默跳过
    };
    let url = format!("{API_BASE}/scrobble/{action}");
    let send = |token: &str| {
        agent()
            .post(&url)
            .set("Content-Type", "application/json")
            .set("trakt-api-key", &client_id)
            .set("trakt-api-version", "2")
            .set("Authorization", &format!("Bearer {token}"))
            .send_json(payload.clone())
    };
    util::log(&format!(
        "[ducklog] scrobble/{action} episode={is_episode} season={season_number:?} number={episode_number:?} progress={:.1}",
        progress_pct.clamp(0.0, 100.0)
    ));
    match send(&access_token) {
        Ok(_) => {}
        Err(ureq::Error::Status(401, _)) => {
            // token 已失效：刷新轮换后重试一次
            match refresh_tokens(config, config_path) {
                Ok(new_token) => {
                    if let Err(e) = send(&new_token) {
                        eprintln!("[ducklog] scrobble/{action} 重试失败: {e}");
                    }
                }
                Err(e) => eprintln!("[ducklog] {e}"),
            }
        }
        Err(e) => eprintln!("[ducklog] scrobble/{action} 失败: {e}"),
    }
}

/// 同步收藏到 DuckLog（Trakt 兼容 /sync/favorites[/remove]）。
/// 返回 (status, message)：synced / skipped / failed；不影响 Emby 收藏结果。
pub fn sync_favorite(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
    favorite: bool,
    is_show: bool,
    tmdb_id: Option<i64>,
) -> (String, String) {
    let Some(payload) = build_favorite_payload(is_show, tmdb_id) else {
        return ("skipped".into(), "无 TMDB 编号，DuckLog 未同步".into());
    };
    let Some((client_id, access_token)) = usable_token(config, config_path) else {
        return ("skipped".into(), "DuckLog 未登录，未同步".into());
    };
    let url = format!(
        "{API_BASE}/sync/favorites{}",
        if favorite { "" } else { "/remove" }
    );
    let send = |token: &str| {
        agent()
            .post(&url)
            .set("Content-Type", "application/json")
            .set("trakt-api-key", &client_id)
            .set("trakt-api-version", "2")
            .set("Authorization", &format!("Bearer {token}"))
            .send_json(payload.clone())
    };
    let result = match send(&access_token) {
        Ok(r) => Ok(r),
        Err(ureq::Error::Status(401, _)) => match refresh_tokens(config, config_path) {
            Ok(new_token) => send(&new_token),
            Err(e) => {
                util::log(&format!("[ducklog] favorite token refresh failed: {e}"));
                return ("failed".into(), "DuckLog 登录已失效，收藏未同步".into());
            }
        },
        Err(e) => Err(e),
    };
    match result {
        Ok(resp) => {
            let body = resp.into_string().unwrap_or_default();
            util::log(&format!(
                "[ducklog] favorite sync favorite={favorite} show={is_show} tmdb={tmdb_id:?} resp={}",
                util::truncate(body.trim(), 200)
            ));
            // Trakt 兼容响应含 not_found 时不能报假成功。
            if let Ok(v) = serde_json::from_str::<Value>(&body) {
                let not_found = v.get("not_found").cloned().unwrap_or(Value::Null);
                let missing = ["movies", "shows"].iter().any(|k| {
                    not_found.get(k).and_then(|x| x.as_array()).is_some_and(|a| !a.is_empty())
                });
                if missing {
                    return ("failed".into(), "DuckLog 未找到该条目，收藏未同步".into());
                }
            }
            ("synced".into(), "已同步 DuckLog 收藏".into())
        }
        Err(e) => {
            util::log(&format!("[ducklog] favorite sync failed: {e}"));
            ("failed".into(), "DuckLog 收藏同步失败".into())
        }
    }
}

// ---------------------------------------------------------------------------
// 已看记录（0.6.19 续播校准）：Trakt 兼容 GET /sync/watched/shows。
// 只读校准本地续播定位/显示，不回写 Emby、不回退已看；
// 未登录/无记录/拉取失败一律 None，调用方静默用 Emby 进度。
// ---------------------------------------------------------------------------

/// 一部剧在 DuckLog 的已看集（season, episode），已排序去重。
pub type WatchedEpisodes = Vec<(i64, i64)>;

/// 解析 /sync/watched/shows 响应为 tmdb_id -> 已看集列表。
/// ids 容错：本应用 scrobble 时把 TMDB id 放在 ids.trakt，
/// 服务端回读可能给 tmdb 或 trakt 字段，两个都认。
pub fn parse_watched_shows(v: &Value) -> std::collections::HashMap<i64, WatchedEpisodes> {
    let mut out: std::collections::HashMap<i64, WatchedEpisodes> = Default::default();
    let Some(items) = v.as_array() else { return out };
    for item in items {
        let ids = item
            .get("show")
            .and_then(|sh| sh.get("ids"))
            .or_else(|| item.get("ids"));
        let Some(ids) = ids else { continue };
        let tmdb = ids
            .get("tmdb")
            .and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|t| t.parse().ok())))
            .or_else(|| {
                ids.get("trakt")
                    .and_then(|x| x.as_i64().or_else(|| x.as_str().and_then(|t| t.parse().ok())))
            })
            .filter(|id| *id > 0);
        let Some(tmdb) = tmdb else { continue };
        let mut eps: WatchedEpisodes = Vec::new();
        if let Some(seasons) = item.get("seasons").and_then(|x| x.as_array()) {
            for season in seasons {
                let Some(sn) = season.get("number").and_then(|x| x.as_i64()) else {
                    continue;
                };
                if sn < 0 {
                    continue;
                }
                if let Some(list) = season.get("episodes").and_then(|x| x.as_array()) {
                    for ep in list {
                        if let Some(en) = ep.get("number").and_then(|x| x.as_i64()) {
                            // plays 明确为 0 的不算已看；缺失按已看（列表本身即已看集）
                            let plays = ep.get("plays").and_then(|x| x.as_i64());
                            if en > 0 && plays != Some(0) {
                                eps.push((sn, en));
                            }
                        }
                    }
                }
            }
        }
        eps.sort_unstable();
        eps.dedup();
        if !eps.is_empty() {
            out.entry(tmdb).or_default().extend(eps);
        }
    }
    for eps in out.values_mut() {
        eps.sort_unstable();
        eps.dedup();
    }
    out
}

/// 已看全量缓存（5 分钟）：详情/继续观看多次校准不反复拉全量。
static WATCHED_CACHE: Mutex<
    Option<(String, Instant, std::collections::HashMap<i64, WatchedEpisodes>)>,
> = Mutex::new(None);

/// 登录/登出时清空已看缓存，防跨账号串看（DS P1）。
pub fn clear_watched_cache() {
    *WATCHED_CACHE.lock().unwrap() = None;
}

/// 拉 DuckLog 已看剧集全量（带缓存）。未登录/失败返回 None（静默）。
pub fn watched_shows(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
) -> Option<std::collections::HashMap<i64, WatchedEpisodes>> {
    // 先确认当前登录身份再看缓存：缓存按账号隔离，登出/换号不串看
    let (client_id, access_token) = usable_token(config, config_path)?;
    let cache_key = format!(
        "{}:{}",
        client_id,
        util::sha256_base64url(&access_token)
    );
    if let Some((key, at, map)) = WATCHED_CACHE.lock().unwrap().as_ref() {
        if key == &cache_key && at.elapsed() < Duration::from_secs(300) {
            return Some(map.clone());
        }
    }
    let url = format!("{API_BASE}/sync/watched/shows");
    let send = |token: &str| {
        agent_timeout(6)
            .get(&url)
            .set("trakt-api-key", &client_id)
            .set("trakt-api-version", "2")
            .set("Authorization", &format!("Bearer {token}"))
            .call()
    };
    let resp = match send(&access_token) {
        Ok(r) => r,
        Err(ureq::Error::Status(401, _)) => match refresh_tokens(config, config_path) {
            Ok(new_token) => send(&new_token).ok()?,
            Err(e) => {
                util::log(&format!("[ducklog] watched token refresh failed: {e}"));
                return None;
            }
        },
        Err(e) => {
            util::log(&format!("[ducklog] watched 拉取失败，续播校准跳过: {e}"));
            return None;
        }
    };
    let v: Value = resp.into_json().ok()?;
    let map = parse_watched_shows(&v);
    util::log(&format!("[ducklog] watched 校准源 {} 部剧", map.len()));
    *WATCHED_CACHE.lock().unwrap() = Some((cache_key, Instant::now(), map.clone()));
    Some(map)
}

/// 某部剧的 DuckLog 已看集；无记录/未登录/失败 None。
pub fn watched_for_show(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
    tmdb_id: i64,
) -> Option<WatchedEpisodes> {
    if tmdb_id <= 0 {
        return None;
    }
    watched_shows(config, config_path)?.remove(&tmdb_id)
}

// ---------------------------------------------------------------------------
// OAuth PKCE 登录
// ---------------------------------------------------------------------------

/// UTF-16 NUL 结尾编码（ShellExecuteW 用；纯逻辑可单测）。
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open_system_browser(url: &str) -> Result<(), String> {
    util::log(&format!("[ducklog] 打开授权页 {}", util::redact_url(url)));
    #[cfg(windows)]
    {
        // 禁止 cmd /C start 传 URL：authorize URL 含多个 &，Rust Command 对
        // 不含空格的参数不加引号，cmd 把 & 当命令分隔符，client_id 等参数
        // 被截断，服务端报「发起授权的应用未登记」（2026-12-22 真机 bug）。
        // 改 ShellExecuteW raw FFI（与项目 BCrypt/Win32 先例一致），
        // URL 作为单个宽字符串直达 shell，不经任何命令行解析。
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut core::ffi::c_void,
                operation: *const u16,
                file: *const u16,
                parameters: *const u16,
                directory: *const u16,
                show_cmd: i32,
            ) -> isize;
        }
        const SW_SHOWNORMAL: i32 = 1;
        let operation = to_wide("open");
        let file = to_wide(url);
        let ret = unsafe {
            ShellExecuteW(
                core::ptr::null_mut(),
                operation.as_ptr(),
                file.as_ptr(),
                core::ptr::null(),
                core::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW 返回值 > 32 为成功，否则为错误码
        if ret <= 32 {
            crate::util::log(&format!("[ducklog] ShellExecuteW 失败 ret={ret}")); return Err("打开系统浏览器失败，请重试".to_string());
        }
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("打开系统浏览器失败: {e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("打开系统浏览器失败: {e}"))?;
    }
    Ok(())
}

fn parse_query(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter_map(|pair| {
            let (k, v) = pair.split_once('=')?;
            Some((url_decode(k), url_decode(v)))
        })
        .collect()
}

fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                match u8::from_str_radix(hex, 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 3;
                    }
                    Err(_) => {
                        out.push(bytes[i]);
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 在 loopback 上等 OAuth 回调，校验 state，返回 authorization code。
fn wait_for_callback(expected_state: &str) -> Result<String, String> {
    let listener = TcpListener::bind(("127.0.0.1", CALLBACK_PORT)).map_err(|e| {
        { crate::util::log(&format!("[ducklog] 监听回调端口失败: {e}")); "DuckLog 登录回调端口被占用，请关闭占用程序后重试".to_string() }
    })?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("设置监听失败: {e}"))?;
    let deadline = Instant::now() + LOGIN_TIMEOUT;
    loop {
        if Instant::now() > deadline {
            return Err("DuckLog 登录超时（5 分钟内未完成授权），请重试".to_string());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).into_owned();
                // 请求行: GET /callback?code=...&state=... HTTP/1.1
                let target = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("")
                    .to_string();
                let (path, query) = match target.split_once('?') {
                    Some((p, q)) => (p.to_string(), q.to_string()),
                    None => (target.clone(), String::new()),
                };
                if path != "/callback" {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    continue;
                }
                let params = parse_query(&query);
                let get = |key: &str| {
                    params
                        .iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, v)| v.clone())
                };
                let respond = |stream: &mut std::net::TcpStream, ok: bool, msg: &str| {
                    let body = format!(
                        "<!DOCTYPE html><html lang=\"zh\"><head><meta charset=\"utf-8\">\
                         <title>壹Emby</title></head>\
                         <body style=\"font-family:sans-serif;text-align:center;padding-top:15vh\">\
                         <h2>{}</h2><p>{msg}</p></body></html>",
                        if ok { "DuckLog 登录成功" } else { "DuckLog 登录失败" }
                    );
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes());
                };
                if let Some(err) = get("error") {
                    respond(&mut stream, false, "授权被拒绝或出错，请回到应用重试。");
                    return Err(format!("DuckLog 授权失败: {err}"));
                }
                if get("state").as_deref() != Some(expected_state) {
                    respond(&mut stream, false, "state 校验失败，请回到应用重试。");
                    return Err("DuckLog 登录 state 校验失败，已中止".to_string());
                }
                match get("code") {
                    Some(code) if !code.is_empty() => {
                        respond(&mut stream, true, "可以关闭此页面，回到 壹Emby。");
                        return Ok(code);
                    }
                    _ => {
                        respond(&mut stream, false, "回调缺少 code，请回到应用重试。");
                        return Err("DuckLog 回调缺少 authorization code".to_string());
                    }
                }
            }
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => return Err(format!("等待 DuckLog 回调失败: {e}")),
        }
    }
}

fn fetch_username(client_id: &str, access_token: &str) -> Option<String> {
    // Trakt 兼容：GET /users/settings -> { user: { username } }
    let resp = agent()
        .get(&format!("{API_BASE}/users/settings"))
        .set("trakt-api-key", client_id)
        .set("trakt-api-version", "2")
        .set("Authorization", &format!("Bearer {access_token}"))
        .call()
        .ok()?;
    let v: Value = resp.into_json().ok()?;
    v.get("user")
        .and_then(|u| u.get("username"))
        .and_then(|x| x.as_str())
        .map(|x| x.to_string())
        .or_else(|| {
            v.get("username")
                .and_then(|x| x.as_str())
                .map(|x| x.to_string())
        })
}

/// DuckLog OAuth authorize URL（参数与文档一致）：
/// response_type=code / client_id / redirect_uri（loopback 28822）/
/// state / code_challenge / code_challenge_method=S256。
fn build_authorize_url(client_id: &str, state: &str, code_challenge: &str) -> String {
    format!(
        "{AUTH_BASE}/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        crate::emby::url_encode(client_id),
        crate::emby::url_encode(REDIRECT_URI),
        crate::emby::url_encode(state),
        crate::emby::url_encode(code_challenge),
    )
}

/// 完整登录流程（阻塞，命令层放 spawn_blocking）。返回用户名（取不到时用占位）。
pub fn login(
    config: &Arc<Mutex<Config>>,
    config_path: &std::path::Path,
) -> Result<String, String> {
    let client_id = {
        let cfg = config.lock().unwrap();
        cfg.effective_ducklog_client_id()
    };
    if client_id.is_empty() {
        return Err(
            "未填写 DuckLog client_id：请先在设置里填入你在 DuckLog 注册应用得到的 client_id"
                .to_string(),
        );
    }
    // PKCE: verifier 48 随机字节 -> 64 字符 base64url；challenge = S256(verifier)
    let code_verifier = util::base64url(&util::random_bytes(48));
    let code_challenge = util::sha256_base64url(&code_verifier);
    let state = util::random_hex(16);

    let authorize_url = build_authorize_url(&client_id, &state, &code_challenge);
    open_system_browser(&authorize_url)?;
    let code = wait_for_callback(&state)?;

    // code 换 token（PKCE 公共客户端，无 client_secret）
    let resp = agent()
        .post(&format!("{AUTH_BASE}/oauth/token"))
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .send_json(json!({
            "code": code,
            "client_id": client_id,
            "redirect_uri": REDIRECT_URI,
            "grant_type": "authorization_code",
            "code_verifier": code_verifier,
        }))
        .map_err(|e| match e {
            ureq::Error::Status(code, r) => {
                let body = r.into_string().unwrap_or_default();
                crate::util::log(&format!("[ducklog] 换取 token 失败 HTTP {code} {}", util::truncate(body.trim(), 200)));
                "DuckLog 授权失败，请重试".to_string()
            }
            ureq::Error::Transport(t) => { crate::util::log(&format!("[ducklog] 换取 token 失败: {t}")); "DuckLog 连接超时，请重试".to_string() }
        })?;
    let v: Value = resp
        .into_json()
        .map_err(|e| { crate::util::log(&format!("[ducklog] token 响应无效: {e}")); "DuckLog 响应异常，请重试".to_string() })?;
    let access_token = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or("DuckLog token 响应缺少 access_token")?
        .to_string();
    let refresh_token = v
        .get("refresh_token")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let expires_in = v.get("expires_in").and_then(|x| x.as_i64()).unwrap_or(0);
    let username = fetch_username(&client_id, &access_token);
    save_tokens(
        config,
        config_path,
        DucklogTokens {
            access_token,
            refresh_token,
            expires_at: if expires_in > 0 {
                util::now_unix() + expires_in
            } else {
                0
            },
            username: username.clone(),
        },
    );
    Ok(username.unwrap_or_else(|| "DuckLog 用户".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movie_payload() {
        let p = build_scrobble_payload(false, Some(603), None, None, 42.5).unwrap();
        assert_eq!(p["movie"]["ids"]["trakt"], json!(603));
        assert_eq!(p["progress"], json!(42.5));
        assert!(p.get("show").is_none());
    }

    #[test]
    fn episode_payload() {
        let p = build_scrobble_payload(true, Some(1399), Some(2), Some(5), 90.0).unwrap();
        assert_eq!(p["show"]["ids"]["trakt"], json!(1399));
        assert_eq!(p["episode"]["season"], json!(2));
        assert_eq!(p["episode"]["number"], json!(5));
        assert_eq!(p["progress"], json!(90.0));
    }

    #[test]
    fn payload_skips_without_tmdb() {
        assert!(build_scrobble_payload(false, None, None, None, 10.0).is_none());
        assert!(build_scrobble_payload(false, Some(0), None, None, 10.0).is_none());
        // episode 缺季/集号也跳过
        assert!(build_scrobble_payload(true, Some(1), None, Some(1), 10.0).is_none());
        assert!(build_scrobble_payload(true, Some(1), Some(1), None, 10.0).is_none());
        assert!(build_scrobble_payload(true, Some(1), Some(-1), Some(1), 10.0).is_none());
        assert!(build_scrobble_payload(true, Some(1), Some(1), Some(0), 10.0).is_none());
        assert!(build_scrobble_payload(true, Some(1), Some(0), Some(1), 10.0).is_some());
        assert_eq!(build_favorite_payload(true, Some(1399)).unwrap()["shows"][0]["ids"]["trakt"], 1399);
        assert_eq!(build_favorite_payload(false, Some(603)).unwrap()["movies"][0]["ids"]["trakt"], 603);
        assert!(build_favorite_payload(false, None).is_none());
    }

    #[test]
    fn progress_clamped() {
        let p = build_scrobble_payload(false, Some(1), None, None, 150.0).unwrap();
        assert_eq!(p["progress"], json!(100.0));
        let p = build_scrobble_payload(false, Some(1), None, None, -5.0).unwrap();
        assert_eq!(p["progress"], json!(0.0));
    }

    #[test]
    fn authorize_url_params_complete() {
        // 防回归：参数缺一服务端就报「应用未登记」；& 必须原样保留在 URL 里
        // （打开方式已改 ShellExecuteW，不再被 cmd 截断）。
        let url = build_authorize_url("cid123", "state456", "chal789");
        assert!(url.starts_with("https://ducklog.feifeiduck.cn/oauth/authorize?"));
        for kv in [
            "response_type=code",
            "client_id=cid123",
            "redirect_uri=http%3A%2F%2F127.0.0.1%3A28822%2Fcallback",
            "state=state456",
            "code_challenge=chal789",
            "code_challenge_method=S256",
        ] {
            assert!(url.contains(kv), "missing {kv} in {url}");
        }
        assert_eq!(url.matches('&').count(), 5);
    }

    #[test]
    fn parse_watched_shows_tolerant() {
        let v: Value = serde_json::from_str(r#"[
          {"plays":5,"show":{"title":"A","ids":{"trakt":1399,"tmdb":1399}},
           "seasons":[{"number":1,"episodes":[{"number":2,"plays":1},{"number":1,"plays":1},{"number":3,"plays":0}]},
                      {"number":2,"episodes":[{"number":1}]}]},
          {"show":{"ids":{"trakt":555}},"seasons":[{"number":1,"episodes":[{"number":1,"plays":2}]}]},
          {"show":{"ids":{}},"seasons":[]},
          {"show":{"ids":{"tmdb":"777"}},"seasons":[{"number":0,"episodes":[{"number":1}]}]}
        ]"#).unwrap();
        let map = parse_watched_shows(&v);
        assert_eq!(map.get(&1399).unwrap(), &vec![(1, 1), (1, 2), (2, 1)]);
        assert_eq!(map.get(&555).unwrap(), &vec![(1, 1)]);
        assert_eq!(map.get(&777).unwrap(), &vec![(0, 1)]);
        assert_eq!(map.len(), 3);
        assert!(parse_watched_shows(&json!({"x":1})).is_empty());
    }

    #[test]
    fn to_wide_nul_terminated() {
        assert_eq!(to_wide("open"), vec![111, 112, 101, 110, 0]);
        assert_eq!(to_wide(""), vec![0]);
    }
}
