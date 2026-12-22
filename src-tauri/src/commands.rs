//! Tauri 命令层（契约见 CONTRACT.md）。
//! - 参数名 snake_case（rename_all = "snake_case"），与契约的 {parent_id} 等写法一致
//! - 网络/阻塞操作一律 spawn_blocking，不堵 UI 线程
//! - 失败返回 Err(String) 中文可读信息

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, State, WebviewWindow};

use crate::anime4k;
use crate::config::{SettingsDto, StoredServer};
use crate::ducklog;
use crate::emby::{self, DetailDto, EmbyClient, ItemDto, ServerDto};
use crate::mpv;
use crate::state::{AppState, CachedPlayback, SessionInfo, VideoRect};
use crate::util;

async fn blocking<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| format!("后台任务异常: {e}"))?
}

fn gv(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|x| x.to_string())
        .filter(|x| !x.is_empty())
}

// ---------------------------------------------------------------------------
// 服务器管理
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn list_servers(state: State<'_, AppState>) -> Vec<ServerDto> {
    let cfg = state.config.lock().unwrap();
    let active_id = cfg.active_server_id.clone();
    cfg.servers
        .iter()
        .map(|s| ServerDto {
            id: s.id.clone(),
            name: s.name.clone(),
            server_name: s.server_name.clone(),
            address: s.address.clone(),
            username: s.username.clone(),
            active: active_id.as_deref() == Some(s.id.as_str()),
        })
        .collect()
}

#[tauri::command]
pub async fn add_server(
    state: State<'_, AppState>,
    name: String,
    address: String,
    username: String,
    password: String,
) -> Result<ServerDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        // 地址校验（规范化只做格式检查）；实际基地址由登录探测决定
        // （带 /emby 与不带两种都试，命中哪个存哪个）
        let _ = emby::normalize_address(&address)?;
        let username = username.trim().to_string();
        if username.is_empty() {
            return Err("用户名不能为空".to_string());
        }
        // 登录验证；密码只在此处内存中使用，绝不落盘
        let (token, user_id, normalized) =
            EmbyClient::login(&address, &username, &password, &st.device_id())?;
        drop(password);

        // 自动获取 Emby 服务器自报名字（取不到不影响添加）
        let fetched_server_name = EmbyClient::new(
            normalized.clone(),
            token.clone(),
            user_id.clone(),
            st.device_id(),
        )
        .server_name();
        let host = normalized
            .split("://")
            .nth(1)
            .unwrap_or(&normalized)
            .split('/')
            .next()
            .unwrap_or(&normalized)
            .to_string();
        // 命名优先级：用户填写 > ServerName > 用户名 @ 主机
        let display_name = emby::resolve_display_name(
            &name,
            fetched_server_name.as_deref(),
            &format!("{username} @ {host}"),
        );

        let server_id = {
            let mut cfg = st.config.lock().unwrap();
            // 同地址+同用户已存在则更新 token/名称，不重复添加
            if let Some(existing) = cfg
                .servers
                .iter_mut()
                .find(|s| s.address == normalized && s.username == username)
            {
                existing.name = display_name.clone();
                existing.token = token;
                existing.user_id = user_id;
                if fetched_server_name.is_some() {
                    existing.server_name = fetched_server_name.clone();
                }
                existing.id.clone()
            } else {
                let id = util::random_hex(8);
                cfg.servers.push(StoredServer {
                    id: id.clone(),
                    name: display_name.clone(),
                    address: normalized.clone(),
                    username: username.clone(),
                    user_id,
                    token,
                    server_name: fetched_server_name.clone(),
                });
                id
            }
        };
        {
            let mut cfg = st.config.lock().unwrap();
            cfg.active_server_id = Some(server_id.clone());
        }
        st.save_config();
        Ok(ServerDto {
            id: server_id,
            name: display_name,
            server_name: fetched_server_name,
            address: normalized,
            username,
            active: true,
        })
    })
    .await
}

#[tauri::command]
pub fn remove_server(state: State<'_, AppState>, id: String) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        let before = cfg.servers.len();
        cfg.servers.retain(|s| s.id != id);
        if cfg.servers.len() == before {
            return Err("服务器不存在".to_string());
        }
        if cfg.active_server_id.as_deref() == Some(id.as_str()) {
            cfg.active_server_id = cfg.servers.first().map(|s| s.id.clone());
        }
    }
    state.save_config();
    Ok(())
}

#[tauri::command]
pub fn set_active_server(state: State<'_, AppState>, id: String) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        if !cfg.servers.iter().any(|s| s.id == id) {
            return Err("服务器不存在".to_string());
        }
        cfg.active_server_id = Some(id);
    }
    state.save_config();
    Ok(())
}

// ---------------------------------------------------------------------------
// 浏览
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct HomeDto {
    pub views: Vec<ItemDto>,
    /// 当前服务器媒体库（分类页用；聚合首页 views 为全服合并）
    pub active_views: Vec<ItemDto>,
    pub resume: Vec<ItemDto>,
    pub latest: Vec<ItemDto>,
    /// 我的收藏（失败降级为空，不进 warnings）
    pub favorites: Vec<ItemDto>,
    /// 即将播出（旧服务器无此接口时降级为空，不进 warnings）
    pub upcoming: Vec<ItemDto>,
    /// 核心子请求（views/resume/latest）失败时的降级警告
    /// （前端显示 + 重试）；五请求全无结果则整体 Err
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct ItemsPageDto {
    pub items: Vec<ItemDto>,
    pub total: i64,
}

fn active_client(st: &AppState) -> Result<EmbyClient, String> {
    let server = st.active_server()?;
    Ok(EmbyClient::from_server(&server, &st.device_id()))
}

fn backfill_server_name(st: &AppState, client: &EmbyClient) {
    let needs = {
        let cfg = st.config.lock().unwrap();
        cfg.active_server()
            .map(|s| s.server_name.is_none())
            .unwrap_or(false)
    };
    if !needs {
        return;
    }
    let Some(server_name) = client.server_name() else {
        return;
    };
    let mut changed = false;
    {
        let mut cfg = st.config.lock().unwrap();
        if let Some(active_id) = cfg.active_server_id.clone() {
            if let Some(srv) = cfg.servers.iter_mut().find(|s| s.id == active_id) {
                if emby::is_auto_generated_name(&srv.name, &srv.username, &srv.address) {
                    util::log(&format!("[server] 自动补名：{} -> {server_name}", srv.name));
                    srv.name = server_name.clone();
                }
                srv.server_name = Some(server_name);
                changed = true;
            }
        }
    }
    if changed {
        st.save_config();
    }
}

#[tauri::command]
pub async fn get_home(state: State<'_, AppState>) -> Result<HomeDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let client = active_client(&st)?;
        let started = std::time::Instant::now();
        // 五请求并行、独立降级（见 EmbyClient::home）；总超时 15s 兜底不无限转圈。
        // warnings 只含核心三请求失败，favorites/upcoming 失败只记日志。
        let home = client.home();
        util::log(&format!(
            "[home] views={} resume={} latest={} favorites={} upcoming={} warnings={} {}ms",
            home.views.len(),
            home.resume.len(),
            home.latest.len(),
            home.favorites.len(),
            home.upcoming.len(),
            home.warnings.len(),
            started.elapsed().as_millis()
        ));
        // 全败判断：核心三请求全挂（warnings>=3）且收藏/即将播出也
        // 无内容可显示时才整体 Err；只要还有区块有内容就降级展示。
        // （旧服务器 upcoming 404 不进 warnings，不会误触发。）
        if home.warnings.len() >= 3 && home.favorites.is_empty() && home.upcoming.is_empty() {
            return Err(format!(
                "首页加载失败：{}",
                home.warnings.join("；")
            ));
        }
        // 旧服务器自动补名后台线程做，不阻塞首页返回（DS P2-4）；
        // 显示名是自动生成的才覆盖，用户改过的名字不动。
        {
            let st2 = st.clone();
            let client2 = client.clone();
            std::thread::spawn(move || backfill_server_name(&st2, &client2));
        }
        Ok(HomeDto {
            active_views: home.views.clone(),
            views: home.views,
            resume: home.resume,
            latest: home.latest,
            favorites: home.favorites,
            upcoming: home.upcoming,
            warnings: home.warnings,
        })
    })
    .await
}

/// 首页全聚合（0.5.10）：所有已登录服务器并行拉 home，栏目合并标注来源，
/// 点选条目时前端切到来源服；views 为全服媒体库，active_views 只含当前服
/// （切服只影响媒体库/分类页，首页不分服）。单服慢/失败降级跳过不拖整页
/// （每服 home() 自带 11s 截止）。
#[tauri::command]
pub async fn get_home_all(state: State<'_, AppState>) -> Result<HomeDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let (servers, active_id) = {
            let cfg = st.config.lock().unwrap();
            (cfg.servers.clone(), cfg.active_server_id.clone())
        };
        if servers.is_empty() { return Err("尚未添加服务器".to_string()); }
        let device_id = st.device_id();
        // 当前服排第一（合并轮转优先），其余保持添加顺序
        let mut ordered = servers.clone();
        ordered.sort_by_key(|sv| if Some(&sv.id) == active_id.as_ref() { 0 } else { 1 });
        let (tx, rx) = std::sync::mpsc::channel();
        let total_servers = ordered.len();
        for server in ordered {
            let device_id = device_id.clone();
            let is_active = Some(&server.id) == active_id.as_ref();
            let tx = tx.clone();
            std::thread::spawn(move || {
                let name = server.server_name.clone().unwrap_or_else(|| server.name.clone());
                let mut home = EmbyClient::from_server(&server, &device_id).home();
                for list in [&mut home.views, &mut home.resume, &mut home.latest,
                             &mut home.favorites, &mut home.upcoming] {
                    for it in list.iter_mut() {
                        it.server_id = Some(server.id.clone());
                        it.server_name = Some(name.clone());
                    }
                }
                let _ = tx.send((name, is_active, home));
            });
        }
        drop(tx);
        // 整体截止 12s（DS P1）：慢服超时跳过，不拖整页
        let mut per_server: Vec<_> = Vec::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while per_server.len() < total_servers {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() { break; }
            match rx.recv_timeout(remain) {
                Ok(v) => per_server.push(v),
                Err(_) => break,
            }
        }
        // 当前服优先排前（轮转合并配额）
        per_server.sort_by_key(|(_, is_active, _)| if *is_active { 0 } else { 1 });
        // 轮转合并：各服轮流取一条，避免一台服刷满栏目
        fn interleave(lists: Vec<Vec<ItemDto>>, cap: usize) -> Vec<ItemDto> {
            let mut out = Vec::new();
            let mut idx = vec![0usize; lists.len()];
            loop {
                let mut progressed = false;
                for (li, list) in lists.iter().enumerate() {
                    if out.len() >= cap { return out; }
                    if idx[li] < list.len() {
                        out.push(list[idx[li]].clone());
                        idx[li] += 1;
                        progressed = true;
                    }
                }
                if !progressed { return out; }
            }
        }
        let mut warnings = Vec::new();
        let mut active_views = Vec::new();
        for (name, is_active, home) in &per_server {
            if *is_active { active_views = home.views.clone(); }
            // 只报整服核心全挂；单区块失败静默降级（栏目自动少一块）
            if home.warnings.len() >= 3 && home.favorites.is_empty() {
                warnings.push(format!("{name} 加载失败，已跳过"));
            }
        }
        let mut resume: Vec<ItemDto> = per_server.iter()
            .flat_map(|(_, _, h)| h.resume.clone()).collect();
        resume.sort_by(|a, b| b.last_played_date.cmp(&a.last_played_date));
        resume.truncate(60);
        let dto = HomeDto {
            views: interleave(per_server.iter().map(|(_, _, h)| h.views.clone()).collect(), 60),
            active_views,
            resume,
            latest: interleave(per_server.iter().map(|(_, _, h)| h.latest.clone()).collect(), 48),
            favorites: interleave(per_server.iter().map(|(_, _, h)| h.favorites.clone()).collect(), 48),
            upcoming: interleave(per_server.iter().map(|(_, _, h)| h.upcoming.clone()).collect(), 24),
            warnings,
        };
        util::log(&format!(
            "[home-all] servers={} views={} resume={} latest={} favorites={} warnings={}",
            per_server.len(), dto.views.len(), dto.resume.len(),
            dto.latest.len(), dto.favorites.len(), dto.warnings.len()
        ));
        if dto.views.is_empty() && dto.resume.is_empty() && dto.latest.is_empty()
            && dto.favorites.is_empty() && dto.upcoming.is_empty() {
            return Err("首页加载失败：所有服务器均无响应".to_string());
        }
        Ok(dto)
    }).await
}

#[tauri::command]
pub async fn get_items(
    state: State<'_, AppState>,
    parent_id: String,
    start: i64,
    limit: i64,
    sort: Option<String>,
    collection_type: Option<String>,
) -> Result<ItemsPageDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let client = active_client(&st)?;
        // 库名提示（is_anime 判断）+ CollectionType 分流（playlists 等）；
        // 前端传了 collection_type 就不再多发 views 请求
        let (library_hint, kind) = if collection_type.is_some() {
            (None, collection_type.clone())
        } else {
            match client.views().ok()
                .and_then(|views| views.into_iter().find(|v| v.id == parent_id)) {
                Some(v) => (Some(v.name), v.collection_type),
                None => (None, None),
            }
        };
        let (items, total) = client.items(
            &parent_id,
            start,
            limit,
            sort.as_deref(),
            library_hint.as_deref(),
            kind.as_deref(),
        )?;
        Ok(ItemsPageDto { items, total })
    })
    .await
}

#[tauri::command]
pub async fn search_items(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let query = query.trim().to_string();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        active_client(&st)?.search(&query)
    })
    .await
}

/// 聚合搜索单服查询（0.5.7）：前端对每台服务器并行调用，渐进出结果。
#[tauri::command]
pub async fn search_server(
    state: State<'_, AppState>,
    server_id: String,
    query: String,
) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let query = query.trim().to_string();
        if query.is_empty() { return Ok(Vec::new()); }
        let server = {
            let cfg = st.config.lock().unwrap();
            cfg.servers.iter().find(|sv| sv.id == server_id).cloned()
                .ok_or_else(|| "服务器不存在".to_string())?
        };
        let mut items = EmbyClient::from_server(&server, &st.device_id()).search(&query)?;
        for it in &mut items {
            it.server_id = Some(server.id.clone());
            it.server_name = Some(server.server_name.clone().unwrap_or_else(|| server.name.clone()));
        }
        Ok(items)
    }).await
}

#[derive(serde::Serialize)]
pub struct TmdbItemDto {
    pub tmdb_id: i64, pub name: String, pub year: Option<i64>,
    pub overview: Option<String>, pub poster_url: Option<String>,
    pub backdrop_url: Option<String>, pub rating: Option<f64>,
    pub media_type: String,
}

include!(concat!(env!("OUT_DIR"), "/tmdb_default.rs"));

/// 内置默认 TMDB Key（0.5.8，Simon 授权默认使用其 Key）：
/// 构建时由环境注入并 XOR 编码，源码/开源仓无明文，界面不显示；
/// 设置里填自定义 Key 时优先用自定义，留空用默认。
fn tmdb_default_key() -> String {
    TMDB_DEFAULT_ENCODED.iter().map(|b| (b ^ 0x5A) as char).collect()
}

/// TMDB 热门 hero：自定义 Key 优先，留空用内置默认；
/// 两者皆无返回空，前端兜底服务器热门。
#[tauri::command]
pub async fn tmdb_trending(state: State<'_, AppState>) -> Result<Vec<TmdbItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let custom = { st.config.lock().unwrap().settings.tmdb_api_key.clone() };
        let key = if custom.trim().is_empty() { tmdb_default_key() } else { custom };
        if key.trim().is_empty() { return Ok(Vec::new()); }
        let url = format!("https://api.themoviedb.org/3/trending/all/day?language=zh-CN&api_key={}", emby::url_encode(key.trim()));
        let agent = crate::emby::make_agent_pub();
        let resp = agent.get(&url).call().map_err(|e| format!("TMDB 请求失败: {e}"))?;
        let v: serde_json::Value = resp.into_json().map_err(|e| format!("TMDB 解析失败: {e}"))?;
        let mut out = Vec::new();
        if let Some(arr) = v.get("results").and_then(|r| r.as_array()) {
            for r in arr.iter().take(12) {
                let name = r.get("title").or_else(|| r.get("name")).and_then(|x| x.as_str()).unwrap_or_default().to_string();
                if name.is_empty() { continue; }
                let date = r.get("release_date").or_else(|| r.get("first_air_date")).and_then(|x| x.as_str()).unwrap_or("");
                out.push(TmdbItemDto {
                    tmdb_id: r.get("id").and_then(|x| x.as_i64()).unwrap_or(0),
                    name,
                    year: date.get(0..4).and_then(|y| y.parse().ok()),
                    overview: r.get("overview").and_then(|x| x.as_str()).map(|x| x.to_string()),
                    poster_url: r.get("poster_path").and_then(|x| x.as_str()).map(|x| crate::imgproxy::rewrite(&format!("https://image.tmdb.org/t/p/w500{x}"))),
                    backdrop_url: r.get("backdrop_path").and_then(|x| x.as_str()).map(|x| crate::imgproxy::rewrite(&format!("https://image.tmdb.org/t/p/w1280{x}"))),
                    rating: r.get("vote_average").and_then(|x| x.as_f64()),
                    media_type: r.get("media_type").and_then(|x| x.as_str()).unwrap_or("movie").to_string(),
                });
            }
        }
        Ok(out)
    }).await
}

/// 首页继续观看聚合（0.5.7）：所有已登录服务器并行拉 Resume，
/// 按 LastPlayedDate 倒序合并，标注来源；单服失败只记日志跳过。
#[tauri::command]
pub async fn get_resume_all(state: State<'_, AppState>) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let servers = { st.config.lock().unwrap().servers.clone() };
        let device_id = st.device_id();
        let mut handles = Vec::new();
        for server in servers {
            let device_id = device_id.clone();
            handles.push(std::thread::spawn(move || {
                let name = server.server_name.clone().unwrap_or_else(|| server.name.clone());
                match EmbyClient::from_server(&server, &device_id).resume() {
                    Ok(mut items) => {
                        for it in &mut items {
                            it.server_id = Some(server.id.clone());
                            it.server_name = Some(name.clone());
                        }
                        items
                    }
                    Err(e) => {
                        util::log(&format!("[resume-all] {name} 拉取失败，跳过: {e}"));
                        Vec::new()
                    }
                }
            }));
        }
        let mut all: Vec<ItemDto> = handles.into_iter()
            .flat_map(|h| h.join().unwrap_or_default()).collect();
        all.sort_by(|a, b| b.last_played_date.cmp(&a.last_played_date));
        all.truncate(60);
        Ok(all)
    }).await
}

fn dir_bytes(path: &std::path::Path) -> u64 {
    let mut total = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for e in entries.flatten() {
            if let Ok(meta) = e.metadata() {
                if meta.is_dir() { total += dir_bytes(&e.path()); }
                else { total += meta.len(); }
            }
        }
    } else if let Ok(meta) = std::fs::metadata(path) {
        total = meta.len();
    }
    total
}

fn cache_dirs(st: &AppState) -> Vec<(&'static str, std::path::PathBuf)> {
    let play_dir = {
        let cfg = st.config.lock().unwrap();
        let custom = cfg.settings.play_cache_dir.trim().to_string();
        if custom.is_empty() { st.cache_dir.join("mpv-cache") } else { std::path::PathBuf::from(custom) }
    };
    let shot_dir = {
        let cfg = st.config.lock().unwrap();
        let custom = cfg.settings.screenshot_dir.trim().to_string();
        if custom.is_empty() { st.cache_dir.join("screenshots") } else { std::path::PathBuf::from(custom) }
    };
    vec![
        ("metadata", st.logs_dir()),
        ("image", st.cache_dir.join("images")),
        ("danmu", st.cache_dir.join("danmu")),
        ("play", play_dir),
        ("screenshot", shot_dir),
    ]
}

#[derive(Serialize)]
pub struct CacheStatsDto {
    pub metadata_bytes: u64,
    pub image_bytes: u64,
    pub danmu_bytes: u64,
    pub play_bytes: u64,
    pub screenshot_bytes: u64,
}

/// 储存与缓存真实占用（0.5.7）：逐目录统计字节数。
#[tauri::command]
pub async fn cache_stats(state: State<'_, AppState>) -> Result<CacheStatsDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let get = |k: &str| cache_dirs(&st).into_iter().find(|(n, _)| *n == k)
            .map(|(_, p)| dir_bytes(&p)).unwrap_or(0);
        Ok(CacheStatsDto {
            metadata_bytes: get("metadata"),
            image_bytes: get("image"),
            danmu_bytes: get("danmu"),
            play_bytes: get("play"),
            screenshot_bytes: get("screenshot"),
        })
    }).await
}

/// 缓存目录安全校验（全量 DS P1/P2）：拒绝根/过浅/系统/用户文档等目录。
pub fn ensure_safe_cache_dir(dir: &std::path::Path) -> Result<(), String> {
    let comps = dir.components().count();
    let lower = dir.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    let bad = ["\\windows", "\\program files", "\\users\\public", "\\documents", "\\desktop", "\\downloads", "\\pictures", "\\music", "\\videos"];
    if comps < 3 || lower.ends_with(":\\") || bad.iter().any(|b| lower.contains(b) && !lower.contains("cache")) {
        return Err("缓存目录不安全，已拒绝清理".to_string());
    }
    Ok(())
}

/// 手动清理某类缓存（metadata 只清日志，不动 config.json）。
#[tauri::command]
pub async fn clear_cache(state: State<'_, AppState>, kind: String) -> Result<u64, String> {
    let st = state.inner().clone();
    blocking(move || {
        let dir = cache_dirs(&st).into_iter().find(|(n, _)| *n == kind)
            .map(|(_, p)| p).ok_or_else(|| "未知缓存类型".to_string())?;
        ensure_safe_cache_dir(&dir)?;
        let before = dir_bytes(&dir);
        if kind == "metadata" {
            for name in ["yiemby.log", "yiemby.log.1", "yiemby.log.2", "mpv.log"] {
                let _ = std::fs::remove_file(dir.join(name));
            }
        } else if dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for e in entries.flatten() {
                    let path = e.path();
                    if kind == "screenshot" {
                        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
                        if ["png","jpg","jpeg","webp"].contains(&ext.as_str()) { let _ = std::fs::remove_file(&path); }
                    } else if path.is_dir() && !path.is_symlink() { let _ = std::fs::remove_dir_all(&path); }
                    else { let _ = std::fs::remove_file(&path); }
                }
            }
        }
        util::log(&format!("[cache] 清理 {kind} 释放 {before} B"));
        Ok(before)
    }).await
}

#[tauri::command]
pub async fn get_detail(
    state: State<'_, AppState>,
    item_id: String,
) -> Result<DetailDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let client = active_client(&st)?;
        let raw = client.detail_raw(&item_id)?;
        Ok(client.map_detail(&raw))
    })
    .await
}

#[tauri::command]
pub async fn get_seasons(
    state: State<'_, AppState>,
    series_id: String,
) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || active_client(&st)?.seasons(&series_id)).await
}

#[tauri::command]
pub async fn get_episodes(
    state: State<'_, AppState>,
    series_id: String,
    season_id: String,
) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let client = active_client(&st)?;
        let raw = client.episodes_raw(&series_id, &season_id)?;
        Ok(raw.iter().map(|v| client.map_item(v, None)).collect())
    })
    .await
}

/// 收藏 / 取消收藏（POST/DELETE /Users/{uid}/FavoriteItems/{itemId}）。
#[tauri::command]
pub async fn set_favorite(
    state: State<'_, AppState>,
    item_id: String,
    favorite: bool,
) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || active_client(&st)?.set_favorite(&item_id, favorite)).await
}

/// 继续观看独立页列表。
#[tauri::command]
pub async fn get_resume(state: State<'_, AppState>) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || active_client(&st)?.resume()).await
}

/// 移除一条继续观看记录。
#[tauri::command]
pub async fn remove_resume(state: State<'_, AppState>, item_id: String) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || active_client(&st)?.remove_resume(&item_id)).await
}

/// 我的收藏列表（与首页 favorites 区块同一查询）。
#[tauri::command]
pub async fn get_favorites(state: State<'_, AppState>) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || active_client(&st)?.favorites()).await
}

// ---------------------------------------------------------------------------
// 播放
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct PlayResultDto {
    pub title: String,
    pub duration_sec: f64,
    /// 选中媒体源（音轨/字幕菜单用）：随 play 返回，播放页不再
    /// 并发重复拉一次详情（慢服务器上两请求互抢带宽/连接）。
    pub media_source: Option<emby::MediaSourceDto>,
    /// 章节（播放页章节跳转；无章节为空数组）
    pub chapters: Vec<emby::ChapterDto>,
    /// 进度条缩略图（tiles 瓦片或 bif 入口；不可播放/无数据为 None）
    pub trickplay: Option<emby::TrickplayDto>,
    /// "DirectPlay" | "DirectStream" | "Transcode"（播放信息浮层显示）
    pub play_method: String,
    /// 降级提示（如嵌入失败改独立窗口）；正常嵌入播放为 None。
    /// 前端可 toast 展示，忽略也不影响播放。
    pub notice: Option<String>,
}

#[tauri::command]
pub async fn play(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    item_id: String,
    media_source_id: Option<String>,
    start_ticks: i64,
    anime4k: String,
    vo_override: Option<String>,
    hwdec_override: Option<String>,
) -> Result<PlayResultDto, String> {
    let st = state.inner().clone();
    #[cfg(windows)]
    let main_hwnd: isize = window
        .hwnd()
        .map(|h| h.0 as isize)
        .map_err(|e| format!("获取主窗口句柄失败: {e}"))?;
    #[cfg(not(windows))]
    let main_hwnd: isize = {
        let _ = &window;
        0
    };

    blocking(move || {
        // 换集/重播：先停掉旧播放（上报 Stopped + DuckLog stop）
        mpv::stop_current(&st, Some(&app));

        let server = st.active_server()?;
        let client = EmbyClient::from_server(&server, &st.device_id());

        // 条目信息（标题/类型/tmdb/is_anime/季集号）
        // PLAY_FIELDS 已含 Chapters,Trickplay，章节/缩略图直接从 raw 解析，
        // 不为播放页再多发一次详情请求。
        let raw = client.play_item_raw(&item_id)?;
        let item = client.map_item(&raw, None);
        let chapters = client.map_chapters(&raw);
        let trickplay = client.map_trickplay(&raw);
        let is_episode = item.item_type == "Episode";
        let series_id = gv(&raw, "SeriesId");
        let season_id = gv(&raw, "SeasonId");

        // 单集的 tmdb/genres 以剧集为准（DuckLog episode 需要 show 的 tmdb id）
        let (tmdb_id, is_anime) = if is_episode {
            match &series_id {
                Some(sid) => match client.play_item_raw(sid) {
                    Ok(series_raw) => {
                        let series = client.map_item(&series_raw, None);
                        (series.tmdb_id, series.is_anime || item.is_anime)
                    }
                    Err(e) => {
                        util::log(&format!("[emby] 获取剧集信息失败（DuckLog 可能跳过）: {e}"));
                        (None, item.is_anime)
                    }
                },
                None => (None, item.is_anime),
            }
        } else {
            (item.tmdb_id, item.is_anime)
        };

        // PlaybackInfo：优先用下一集预取缓存（10 分钟内、未指定媒体源时）
        let info = {
            let cached = {
                let mut cache = st.next_cache.lock().unwrap();
                match cache.take() {
                    Some(c)
                        if c.item_id == item_id
                            && media_source_id.is_none()
                            && util::now_unix() - c.fetched_at < 600 =>
                    {
                        Some(c.playback_info)
                    }
                    other => {
                        *cache = other;
                        None
                    }
                }
            };
            match cached {
                Some(info) => info,
                None => client.playback_info(&item_id, media_source_id.as_deref(), start_ticks)?,
            }
        };
        let play_session_id = gv(&info, "PlaySessionId");
        // 候选链：DirectStreamUrl > TranscodingUrl > Path > 自拼，
        // mpv 打开 404/403 时按序换形态（见 emby::resolve_stream）
        let resolved =
            client.resolve_stream(&item_id, &info, media_source_id.as_deref())?;
        let candidates = resolved.candidates;
        if candidates.is_empty() {
            return Err("无法解析任何可播放的媒体流".to_string());
        }
        let play_method = candidates[0].play_method.clone();
        let chosen_ms_id = resolved.media_source_id;
        let mut duration_sec = resolved.duration_sec;
        let video_width = resolved.video_width;
        if duration_sec <= 0.0 {
            duration_sec = item.runtime_min.unwrap_or(0) as f64 * 60.0;
        }

        let (settings_default, cache_mb, a4k_restore, a4k_enhance) = {
            let cfg = st.config.lock().unwrap();
            (
                cfg.settings.anime4k_default.clone(),
                cfg.settings.cache_mb,
                cfg.settings.anime4k_restore,
                cfg.settings.anime4k_enhance,
            )
        };
        let anime4k_mode = anime4k::resolve_mode(&anime4k, is_anime, &settings_default);
        let glsl_arg = anime4k::build_glsl_shaders_arg_opts(
            &anime4k_mode,
            video_width,
            st.resource_dir.as_deref(),
            a4k_restore,
            a4k_enhance,
        );

        let generation = {
            let mut player = st.player.lock().unwrap();
            player.generation += 1;
            player.generation
        };
        let session = SessionInfo {
            generation,
            item_id: item_id.clone(),
            title: item.name.clone(),
            server: server.clone(),
            media_source_id: chosen_ms_id.clone(),
            play_session_id: play_session_id.clone(),
            play_method: play_method.clone(),
            duration_sec,
            is_episode,
            tmdb_id,
            season_number: item.season_number,
            episode_number: item.episode_number,
            stopped_reported: false,
            intentional_stop: false,
        };
        let start_sec = (start_ticks.max(0) as f64) / 10_000_000.0;
        let outcome = mpv::start(
            &app,
            &st,
            session,
            mpv::PlayRequest {
                candidates,
                title: item.name.clone(),
                start_sec,
                cache_mb,
                glsl_shaders_arg: glsl_arg,
                anime4k_mode,
                video_width,
                vo_override: vo_override.filter(|v| ["gpu", "gpu-next"].contains(&v.as_str())),
                hwdec_override: hwdec_override.filter(|v| ["auto", "d3d11-copy", "d3d11", "no"].contains(&v.as_str())),
                main_hwnd,
            },
        )?;

        // 上报播放开始（Emby + DuckLog）
        client.report_playing(
            &item_id,
            chosen_ms_id.as_deref(),
            play_session_id.as_deref(),
            &play_method,
            start_ticks,
        );
        let start_pct = if duration_sec > 0.0 {
            (start_sec / duration_sec * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        ducklog::scrobble(
            &st.config,
            &st.config_path,
            "start",
            is_episode,
            tmdb_id,
            item.season_number,
            item.episode_number,
            start_pct,
        );

        // 下一集预加载（简单实现）：后台预取下一集 PlaybackInfo 并缓存，
        // 前端播完决定切集时 play 可直接命中缓存，省一次往返。
        // 注意：PlaySessionId 可能有时效，缓存 10 分钟过期（见上方取用处）。
        if is_episode {
            if let (Some(sid), Some(season)) = (series_id.clone(), season_id.clone()) {
                let st2 = st.clone();
                let current_id = item_id.clone();
                std::thread::spawn(move || {
                    prefetch_next_episode(&st2, &sid, &season, &current_id);
                });
            }
        }

        let media_source = info
            .get("MediaSources")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter().find(|ms| {
                    chosen_ms_id.is_some()
                        && ms.get("Id").and_then(|x| x.as_str()) == chosen_ms_id.as_deref()
                })
                .or_else(|| arr.first())
            })
            .map(|ms| emby::map_media_source(ms));
        Ok(PlayResultDto {
            title: item.name,
            duration_sec,
            media_source,
            chapters,
            trickplay,
            play_method,
            notice: outcome.notice,
        })
    })
    .await
}

fn prefetch_next_episode(st: &AppState, series_id: &str, season_id: &str, current_item_id: &str) {
    let Ok(server) = st.active_server() else {
        return;
    };
    let client = EmbyClient::from_server(&server, &st.device_id());
    let Ok(episodes) = client.episodes_raw(series_id, season_id) else {
        return;
    };
    let Some(pos) = episodes
        .iter()
        .position(|ep| gv(ep, "Id").as_deref() == Some(current_item_id))
    else {
        return;
    };
    let Some(next) = episodes.get(pos + 1) else {
        return; // 本季最后一集，不预取（跨季由前端处理）
    };
    let Some(next_id) = gv(next, "Id") else {
        return;
    };
    match client.playback_info(&next_id, None, 0) {
        Ok(info) => {
            *st.next_cache.lock().unwrap() = Some(CachedPlayback {
                item_id: next_id,
                playback_info: info,
                fetched_at: util::now_unix(),
            });
        }
        Err(e) => eprintln!("[emby] 下一集预取失败（不影响播放）: {e}"),
    }
}

fn value_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.parse::<f64>().ok()))
}

fn value_i64(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|f| f as i64))
        .or_else(|| value.as_str().and_then(|s| s.parse::<i64>().ok()))
}

/// 暂停/恢复连带上报：后台线程 + 3 秒合并节流（0.6.3）。
/// 旧版在 player_cmd 内同步 HTTP ~1s，连点暂停/恢复 Progress 洪水
/// 触发 429 且命令排队，用户感「暂停后不能继续」。
static LAST_PAUSE_REPORT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
fn report_pause_change(st: &AppState, paused: bool) {
    {
        let mut last = LAST_PAUSE_REPORT.lock().unwrap();
        if last.map(|t| t.elapsed() < std::time::Duration::from_secs(3)).unwrap_or(false) {
            return;
        }
        *last = Some(std::time::Instant::now());
    }
    let st = st.clone();
    std::thread::spawn(move || report_pause_change_inner(&st, paused));
}
fn report_pause_change_inner(st: &AppState, paused: bool) {
    let snapshot = {
        let player = st.player.lock().unwrap();
        player
            .session
            .clone()
            .map(|s| (s, player.state.position_sec))
    };
    let Some((session, position_sec)) = snapshot else {
        return;
    };
    let client = EmbyClient::from_server(&session.server, &st.device_id());
    client.report_progress(
        &session.item_id,
        session.media_source_id.as_deref(),
        session.play_session_id.as_deref(),
        &session.play_method,
        (position_sec * 10_000_000.0) as i64,
        paused,
    );
    let pct = if session.duration_sec > 0.0 {
        (position_sec / session.duration_sec * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    };
    ducklog::scrobble(
        &st.config,
        &st.config_path,
        if paused { "pause" } else { "start" },
        session.is_episode,
        session.tmdb_id,
        session.season_number,
        session.episode_number,
        pct,
    );
}

#[tauri::command]
pub async fn player_cmd(
    window: WebviewWindow,
    state: State<'_, AppState>,
    cmd: String,
    value: Value,
) -> Result<(), String> {
    // 全屏走 Tauri 窗口（mpv 是子窗口，随主窗口一起全屏，前端再上报 rect）
    if cmd == "fullscreen" {
        let fullscreen = value.as_bool().unwrap_or(false);
        return window
            .set_fullscreen(fullscreen)
            .map_err(|e| format!("切换全屏失败: {e}"));
    }
    let st = state.inner().clone();
    blocking(move || {
        match cmd.as_str() {
            "ui_log" => {
                // 前端关键操作落日志（0.6.4 暂停逐环定位）：只记短文本
                let msg = value.as_str().unwrap_or("");
                crate::util::log(&format!("[ui] {}", &msg.chars().take(200).collect::<String>()));
            }
            "pause" => {
                crate::util::log("[pause] 收到 pause 命令 -> mpv set pause=true");
                mpv::set_property(&st, "pause", json!(true))?;
                crate::util::log("[pause] mpv pause=true 已发送");
                report_pause_change(&st, true);
            }
            "resume" => {
                crate::util::log("[pause] 收到 resume 命令 -> mpv set pause=false");
                mpv::set_property(&st, "pause", json!(false))?;
                crate::util::log("[pause] mpv pause=false 已发送");
                report_pause_change(&st, false);
            }
            "toggle" => {
                // mpv cycle avoids acting on a stale observed paused value;
                // flip local state optimistically for progress reporting.
                let new_paused = {
                    let mut p = st.player.lock().unwrap();
                    p.state.paused = !p.state.paused;
                    p.state.paused
                };
                mpv::send_command(&st, json!(["cycle", "pause"]))?;
                report_pause_change(&st, new_paused);
            }
            "seek_to" => {
                let sec = value_f64(&value).ok_or("seek_to 需要秒数")?;
                mpv::send_command(&st, json!(["seek", sec.max(0.0), "absolute"]))?;
            }
            "seek_by" => {
                let sec = value_f64(&value).ok_or("seek_by 需要秒数")?;
                mpv::send_command(&st, json!(["seek", sec, "relative"]))?;
            }
            "volume" => {
                let vol = value_f64(&value).ok_or("volume 需要 0-100")?;
                mpv::set_property(&st, "volume", json!(vol.clamp(0.0, 100.0)))?;
            }
            "speed" => {
                let speed = value_f64(&value).ok_or("speed 需要倍速数值")?;
                mpv::set_property(&st, "speed", json!(speed.clamp(0.25, 4.0)))?;
            }
            "audio_track" => {
                let index = value_i64(&value).ok_or("audio_track 需要轨道 index")?;
                if index < 0 {
                    mpv::set_property(&st, "aid", json!("no"))?;
                } else {
                    mpv::set_property(&st, "aid", json!(index))?;
                }
            }
            "subtitle_track" => {
                let index = value_i64(&value).ok_or("subtitle_track 需要轨道 index（-1=关）")?;
                if index < 0 {
                    mpv::set_property(&st, "sid", json!("no"))?;
                } else {
                    mpv::set_property(&st, "sid", json!(index))?;
                }
            }
            "secondary_subtitle_track" => {
                // 双字幕副轨：mpv secondary-sid，-1 关
                let index = value_i64(&value)
                    .ok_or("secondary_subtitle_track 需要轨道 index（-1=关）")?;
                if index < 0 {
                    mpv::set_property(&st, "secondary-sid", json!("no"))?;
                } else {
                    mpv::set_property(&st, "secondary-sid", json!(index))?;
                }
            }
            "danmu_ass" => {
                // 弹幕 ASS 注入（0.6.2）：前端生成 ASS 全文，写临时文件
                // sub-add 为外挂轨，track-list 认领后设 secondary-sid。
                let ass = value.as_str().ok_or("danmu_ass 需要 ASS 文本")?;
                if ass.len() > 8 * 1024 * 1024 {
                    return Err("弹幕 ASS 过大".into());
                }
                // 0.6.4：danmu.ass 移缓存目录 cache/danmu/ 管理，
                // 旧位置 config 根目录残留顺手清理。
                let dir = st.cache_dir.join("danmu");
                let _ = std::fs::create_dir_all(&dir);
                let path = dir.join("danmu.ass");
                std::fs::write(&path, ass).map_err(|e| format!("写弹幕文件失败: {e}"))?;
                let _ = std::fs::remove_file(st.config_dir.join("danmu.ass"));
                // 二次保险：已运行 mpv 上也关 secondary ASS strip
                let _ = mpv::set_property(&st, "secondary-sub-ass-override", json!("no"));
                {
                    let mut p = st.player.lock().unwrap();
                    p.danmu_wanted = true;
                    p.danmu_track_id = None;
                }
                mpv::send_command(&st, json!(["sub-add", path.to_string_lossy(), "auto", "yiemby-danmu"]))?;
                crate::util::log(&format!("[danmu] ASS 已注入 {} 字节", ass.len()));
            }
            "danmu_clear" => {
                let track_id = {
                    let mut p = st.player.lock().unwrap();
                    p.danmu_wanted = false;
                    p.danmu_track_id.take()
                };
                let _ = mpv::set_property(&st, "secondary-sid", json!("no"));
                if let Some(id) = track_id {
                    let _ = mpv::send_command(&st, json!(["sub-remove", id]));
                }
            }
            "anime4k" | "anime4k_restore" | "anime4k_enhance" => {
                // 播放中热切换模式/Restore/增强：重算链 IPC set glsl-shaders；
                // 手动选择记住（写 settings 默认，下次播放/详情预选沿用）。
                let cur_mode = st.player.lock().unwrap().anime4k_mode.clone();
                let mode = if cmd == "anime4k" {
                    let m = value.as_str().ok_or("anime4k 需要模式 id")?;
                    anime4k::normalize_mode(m)
                        .ok_or_else(|| format!("未知 Anime4K 档位: {m}"))?
                        .to_string()
                } else {
                    cur_mode
                };
                {
                    let mut cfg = st.config.lock().unwrap();
                    if cmd == "anime4k" {
                        cfg.settings.anime4k_default = mode.clone();
                    } else if cmd == "anime4k_restore" {
                        cfg.settings.anime4k_restore = value.as_bool().unwrap_or(true);
                    } else {
                        cfg.settings.anime4k_enhance = value.as_bool().unwrap_or(false);
                    }
                    let _ = cfg.save(&st.config_path);
                }
                let (restore, enhance) = {
                    let cfg = st.config.lock().unwrap();
                    (cfg.settings.anime4k_restore, cfg.settings.anime4k_enhance)
                };
                let video_width = st.player.lock().unwrap().video_width;
                let glsl_arg = anime4k::build_glsl_shaders_arg_opts(
                    &mode,
                    video_width,
                    st.resource_dir.as_deref(),
                    restore,
                    enhance,
                );
                mpv::set_property(&st, "glsl-shaders", json!(glsl_arg))?;
                st.player.lock().unwrap().anime4k_mode = mode;
            }
            other => return Err(format!("未知播放命令: {other}")),
        }
        Ok(())
    })
    .await
}

/// 截图当前画面到 cache_dir/screenshots/yiemby-{timestamp}.png，
/// 返回文件路径字符串。mpv 未播放时给人话错误。
/// screenshot-to-file 是异步落盘，发命令后短暂轮询文件出现再返回，
/// 免得前端拿到路径时文件还没写好。
#[tauri::command]
pub async fn player_screenshot(state: State<'_, AppState>) -> Result<String, String> {
    let st = state.inner().clone();
    blocking(move || {
        let playing = st.player.lock().unwrap().session.is_some();
        if !playing {
            return Err("当前没有正在播放的视频，无法截图".to_string());
        }
        // 0.5.5：设置里 dialog 选的截图目录优先，空/不可用回默认
        let custom = st.config.lock().unwrap().settings.screenshot_dir.trim().to_string();
        let dir = if custom.is_empty() {
            st.cache_dir.join("screenshots")
        } else {
            std::path::PathBuf::from(custom)
        };
        std::fs::create_dir_all(&dir).map_err(|e| {
            util::log(&format!("[screenshot] 创建截图目录失败: {e}"));
            "截图失败：无法创建截图目录".to_string()
        })?;
        // 毫秒级时间戳：同秒连截不互相覆盖
        let timestamp = util::now_nanos() / 1_000_000;
        let path = dir.join(format!("yiemby-{timestamp}.png"));
        let path_str = path.to_string_lossy().to_string();
        // "subtitles" = 画面 + 当前字幕（mpv screenshot 默认口径）
        mpv::send_command(
            &st,
            json!(["screenshot-to-file", path_str.clone(), "subtitles"]),
        )
            .map_err(|e| {
                util::log(&format!("[screenshot] 发送截图命令失败: {e}"));
                "截图失败：播放器未响应，请重试".to_string()
            })?;
        // 真机实测 mpv 约 5 秒才写完（高码率帧编码慢），等满 10 秒；
        // 文件出现后等大小稳定再返回，避免拿到半截 PNG。
        let mut last_len = 0u64;
        for _ in 0..100 {
            if let Ok(m) = std::fs::metadata(&path) {
                if m.is_file() && m.len() > 0 {
                    if m.len() == last_len {
                        util::log(&format!("[screenshot] 已保存 {path_str}"));
                        return Ok(path_str);
                    }
                    last_len = m.len();
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        util::log(&format!("[screenshot] 10 秒内未生成文件 {path_str}"));
        Err("截图失败：播放器未生成图片文件，请重试".to_string())
    })
    .await
}

/// thumbfast 时轴预览（0.5.5）：time<0 清除；坐标为 mpv 窗口物理像素。
/// 失败静默（脚本未加载/未播放时前端只显时间气泡）。
#[tauri::command]
pub fn player_thumb(state: State<'_, AppState>, time_sec: f64, x: i64, y: i64) -> Result<(), String> {
    let st = state.inner().clone();
    let _ = mpv::send_command(&st, mpv::thumbfast_command(time_sec, x, y));
    Ok(())
}

#[tauri::command]
pub async fn stop_player(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        mpv::stop_current(&st, Some(&app));
        // 保留播放缓存关：停播后清理 mpv 缓存目录（0.5.10 接通，原为摆设）
        let keep = st.config.lock().unwrap().settings.play_cache_keep;
        if !keep {
            if let Some((_, dir)) = cache_dirs(&st).into_iter().find(|(n, _)| *n == "play") {
                if ensure_safe_cache_dir(&dir).is_err() {
                    crate::util::log("[cache] 播放缓存目录不安全，跳过停播清理");
                } else {
                let _ = std::fs::remove_dir_all(&dir);
                let _ = std::fs::create_dir_all(&dir);
                crate::util::log("[cache] 停播后已清理播放缓存（保留开关关）");
                }
            }
        }
        Ok(())
    })
    .await
}

/// 自绘关闭按钮关窗前先调此命令置位（0.5.6）：区分用户真关窗与
/// mpv 异常退出向父窗口发的 WM_CLOSE，后者在播放中一律拦截。
#[tauri::command]
pub fn request_close(state: State<'_, AppState>) {
    *state.user_close_requested.lock().unwrap() = true;
}

#[tauri::command]
pub fn set_video_rect(
    window: WebviewWindow,
    state: State<'_, AppState>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    let scale = window.scale_factor().unwrap_or(1.0);
    #[cfg(windows)]
    if let Ok(hwnd) = window.hwnd() {
        state.player.lock().unwrap().main_hwnd = Some(hwnd.0 as isize);
    }
    mpv::set_video_rect(
        &state,
        VideoRect {
            x,
            y,
            width,
            height,
        },
        scale,
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 设置 / DuckLog
// ---------------------------------------------------------------------------


// ---------------------------------------------------------------------------
// 原生标题栏颜色（0.5.1）：DWM caption color 跟随主题背景，
// 浅色暖纸白 #f6f3ec / 深色近黑 #0b0b0c / 播放页影院黑 #000000。
// set_theme 只切明暗，标题栏是系统蓝灰与纸白割裂，必须显式设色。
// ---------------------------------------------------------------------------

/// mode -> (caption COLORREF, text COLORREF)，COLORREF = 0x00BBGGRR。
pub fn caption_colors(mode: &str) -> (u32, u32) {
    match mode {
        "dark" => (0x000c_0b0b, 0x00e6_e2da),   // #0b0b0c / 暖白字
        "player" => (0x0000_0000, 0x00f2_f2f2), // 纯黑 / 近白字
        _ => (0x00ec_f3f6, 0x0020_262a),        // #f6f3ec / 墨字 #2a2620
    }
}

pub fn apply_caption_color(window: &WebviewWindow, mode: &str) {
    let theme = if mode == "light" { tauri::Theme::Light } else { tauri::Theme::Dark };
    let _ = window.set_theme(Some(theme));
    #[cfg(windows)]
    {
        if let Ok(hwnd) = window.hwnd() {
            let (caption, text) = caption_colors(mode);
            // DWMWA_CAPTION_COLOR=35, DWMWA_TEXT_COLOR=36 (Win11 22000+；
            // 旧系统返回错误码，忽略即可，退回 set_theme 明暗)
            #[link(name = "dwmapi")]
            extern "system" {
                fn DwmSetWindowAttribute(
                    hwnd: *mut core::ffi::c_void,
                    attr: u32,
                    value: *const core::ffi::c_void,
                    size: u32,
                ) -> i32;
            }
            unsafe {
                let h = hwnd.0 as *mut core::ffi::c_void;
                DwmSetWindowAttribute(h, 35, &caption as *const u32 as *const _, 4);
                DwmSetWindowAttribute(h, 36, &text as *const u32 as *const _, 4);
            }
        }
    }
}

/// 前端主题/进出播放页时同步标题栏颜色（light|dark|player）。
#[tauri::command]
pub fn set_caption_color(window: WebviewWindow, mode: String) {
    apply_caption_color(&window, &mode);
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> SettingsDto {
    state.config.lock().unwrap().settings_dto()
}

#[tauri::command]
pub fn set_settings(
    window: WebviewWindow,
    state: State<'_, AppState>,
    settings: SettingsDto,
) -> Result<SettingsDto, String> {
    let dto = {
        let mut cfg = state.config.lock().unwrap();
        cfg.apply_settings(&settings);
        cfg.settings_dto()
    };
    state.save_config();
    // 代理改后即时生效：写全局当前代理，后续请求/mpv 启动直接读
    {
        let cfg = state.config.lock().unwrap();
        util::set_current_proxy(cfg.effective_proxy());
        util::set_ignore_ssl(cfg.settings.ignore_ssl);
        crate::imgproxy::set_limits(cfg.settings.image_cache_mb, cfg.settings.image_cache_refresh_days);
    }
    // 同步原生标题栏主题（与前端 UI 主题一致）；失败不拦保存，
    // 下次启动 lib.rs 会按 config 再 set 一次。
    apply_caption_color(&window, dto.theme.as_deref().unwrap_or("light"));
    Ok(dto)
}

/// 测试代理连接：用给定地址（前端未保存的输入）或已保存代理，
/// 经代理 GET DuckLog 域名根路径，回报耗时。密码不进日志/报错。
#[tauri::command]
pub async fn test_proxy(
    state: State<'_, AppState>,
    proxy_url: Option<String>,
) -> Result<String, String> {
    let saved = {
        let cfg = state.config.lock().unwrap();
        cfg.settings.proxy_url.clone()
    };
    let raw = proxy_url.unwrap_or(saved);
    let url = util::validate_proxy_url(&raw)?
        .ok_or_else(|| "请先填写代理地址".to_string())?;
    blocking(move || {
        let proxy = ureq::Proxy::new(&url)
            .map_err(|_| "代理地址无法解析，请检查格式".to_string())?;
        let agent = ureq::AgentBuilder::new()
            .proxy(proxy)
            .timeout(std::time::Duration::from_secs(10))
            .timeout_connect(std::time::Duration::from_secs(8))
            .build();
        let started = std::time::Instant::now();
        let result = agent.get("https://ducklog.feifeiduck.cn/").call();
        let ms = started.elapsed().as_millis();
        match result {
            Ok(resp) => {
                util::log(&format!(
                    "[proxy] 测试 {} -> HTTP {} {ms}ms",
                    util::redact_userinfo(&url),
                    resp.status()
                ));
                Ok(format!("代理可用，{ms}ms"))
            }
            Err(ureq::Error::Status(code, _)) => {
                util::log(&format!(
                    "[proxy] 测试 {} -> HTTP {code} {ms}ms",
                    util::redact_userinfo(&url)
                ));
                Ok(format!("代理可用（目标返回 HTTP {code}），{ms}ms"))
            }
            Err(ureq::Error::Transport(t)) => {
                util::log(&format!(
                    "[proxy] 测试 {} 失败 {ms}ms: {}",
                    util::redact_userinfo(&url),
                    util::redact_text(&t.to_string())
                ));
                Err("代理连接失败，请检查地址、端口与账号密码".to_string())
            }
        }
    })
    .await
}

#[derive(Serialize)]
pub struct DucklogLoginDto {
    pub username: String,
}

#[tauri::command]
pub async fn ducklog_login(
    state: State<'_, AppState>,
) -> Result<DucklogLoginDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let username = ducklog::login(&st.config, &st.config_path)?;
        Ok(DucklogLoginDto { username })
    })
    .await
}

#[tauri::command]
pub fn ducklog_logout(state: State<'_, AppState>) -> Result<(), String> {
    {
        let mut cfg = state.config.lock().unwrap();
        cfg.ducklog = None;
    }
    state.save_config();
    Ok(())
}

// ---------------------------------------------------------------------------
// 弹幕（0.4.0）：弹弹play 兼容 API（settings.danmu_api_url，默认 dm.1e.lol，
// 已探活无 token）。匹配与解析都是纯逻辑可单测；网络走 spawn_blocking，
// 超时 15s，错误给人话、细节脱敏进日志。
// danmu_enabled 开关由前端决定调不调命令，后端不拦截。
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct DanmuMatch {
    pub episode_id: i64,
    pub anime_title: String,
    pub episode_title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DanmuComment {
    pub time_sec: f64,
    pub text: String,
    /// 十进制 RGB（如 16777215 = 白色），前端转 CSS 颜色
    pub color: i64,
    /// 1 滚动 / 4 底部 / 5 顶部（其余模式归一为 1，前端只处理这三种）
    pub mode: i64,
}

/// 读并校验弹幕 API 基地址：空 / 非 http(s) 给人话错误（设置里可改）。
fn danmu_base_url(st: &AppState) -> Result<String, String> {
    let raw = st.config.lock().unwrap().settings.danmu_api_url.clone();
    let base = crate::config::normalize_danmu_api_url(&raw);
    if base.is_empty() {
        return Err("弹幕 API 地址未设置，请在设置里填写弹幕接口地址".to_string());
    }
    let lower = base.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        util::log(&format!(
            "[danmu] API 地址 scheme 不合法: {}",
            util::truncate(&util::redact_text(&base), 200)
        ));
        return Err(
            "弹幕 API 地址不正确（需以 http:// 或 https:// 开头），请在设置里检查".to_string(),
        );
    }
    Ok(base)
}

/// GET JSON（超时 20s + 失败重试一次；服务端 search 实测可达 4.5s+，
/// 旧 6s 超时在慢网络全灭）。加载中前端只提示匹配中，不报失败。
fn danmu_get_json(url: &str, action: &str) -> Result<Value, String> {
    match danmu_get_json_once(url, action) {
        Ok(v) => Ok(v),
        Err(e) => {
            util::log(&format!("[danmu] {action} 首次失败，重试一次: {e}"));
            danmu_get_json_once(url, action)
        }
    }
}
fn danmu_get_json_once(url: &str, action: &str) -> Result<Value, String> {
    let agent = crate::util::with_current_proxy(
        ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(20))
            .timeout_connect(std::time::Duration::from_secs(8))
            .timeout_read(std::time::Duration::from_secs(20)),
    )
    .build();
    let started = std::time::Instant::now();
    let result = agent
        .get(url)
        .set("Accept", "application/json")
        .set(
            "User-Agent",
            &format!("YiEmby/{}", env!("CARGO_PKG_VERSION")),
        )
        .call();
    let ms = started.elapsed().as_millis();
    match result {
        Ok(resp) => {
            let status = resp.status();
            match resp.into_json::<Value>() {
                Ok(v) => {
                    util::log(&format!(
                        "[danmu] GET {} -> HTTP {status} {ms}ms",
                        util::truncate(&util::redact_url(url), 300)
                    ));
                    Ok(v)
                }
                Err(e) => {
                    util::log(&format!(
                        "[danmu] GET {} -> HTTP {status} {ms}ms JSON 解析失败: {e}",
                        util::truncate(&util::redact_url(url), 300)
                    ));
                    Err(format!("{action}失败：弹幕服务响应异常，请稍后重试"))
                }
            }
        }
        Err(ureq::Error::Status(code, _)) => {
            util::log(&format!(
                "[danmu] GET {} -> HTTP {code} {ms}ms",
                util::truncate(&util::redact_url(url), 300)
            ));
            Err(format!("{action}失败：弹幕服务返回 HTTP {code}"))
        }
        Err(ureq::Error::Transport(t)) => {
            let detail = t.to_string();
            util::log(&format!(
                "[danmu] GET {} -> 传输失败 {ms}ms: {}",
                util::truncate(&util::redact_url(url), 300),
                util::truncate(&util::redact_text(&detail), 300)
            ));
            let lower = detail.to_ascii_lowercase();
            if lower.contains("timed out") || lower.contains("timeout") {
                Err(format!(
                    "{action}失败：请求弹幕服务超时，请检查网络或设置里的弹幕接口地址"
                ))
            } else {
                Err(format!(
                    "{action}失败：无法连接弹幕服务，请检查网络或设置里的弹幕接口地址"
                ))
            }
        }
    }
}

/// 标题规范化（打分用）：只留字母数字（含 CJK），英文转小写，
/// 空格/标点/全半角符号差异不影响匹配。
fn normalize_title(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// 标题相似度打分（纯逻辑，可单测）：完全相等 100；一方包含另一方
/// 70–100（按长度比，季名后缀类差异走这里）；否则字符二元组 Dice ×60。
fn title_match_score(query: &str, candidate: &str) -> f64 {
    let q = normalize_title(query);
    let c = normalize_title(candidate);
    if q.is_empty() || c.is_empty() {
        return 0.0;
    }
    if q == c {
        return 100.0;
    }
    if c.contains(&q) || q.contains(&c) {
        let (short, long) = if q.chars().count() <= c.chars().count() {
            (q.chars().count(), c.chars().count())
        } else {
            (c.chars().count(), q.chars().count())
        };
        return 70.0 + 30.0 * (short as f64 / long as f64);
    }
    let bigrams = |s: &str| -> Vec<(char, char)> {
        let chars: Vec<char> = s.chars().collect();
        chars.windows(2).map(|w| (w[0], w[1])).collect()
    };
    let qb = bigrams(&q);
    let cb = bigrams(&c);
    if qb.is_empty() || cb.is_empty() {
        return 0.0;
    }
    let mut cb_rest = cb.clone();
    let mut hits = 0usize;
    for gram in &qb {
        if let Some(pos) = cb_rest.iter().position(|g| g == gram) {
            cb_rest.remove(pos);
            hits += 1;
        }
    }
    60.0 * (2.0 * hits as f64 / (qb.len() + cb.len()) as f64)
}

/// 从集标题里抠集号（纯逻辑，可单测）。dm.1e.lol 实测标题形态：
/// 「【bilibili1】 第1话 冒险的结束」「【qq】 第1季[普通话版] 第12话」
/// 「【migu】 《葬送的芙莉莲》01冒险的结束」「【qq】 铃芽之旅（原声版）」。
/// 优先级：第N话/集/回（取最后一个）> EPn > 最后一个 <=999 的数字串
/// （年份 2023 这类四位数不算集号）；都没有 -> None。
fn episode_number_from_title(title: &str) -> Option<i64> {
    let chars: Vec<char> = title.chars().collect();
    let mut found: Option<i64> = None;
    for i in 0..chars.len() {
        if chars[i] == '第' {
            let mut j = i + 1;
            let mut num = String::new();
            while j < chars.len() && chars[j].is_ascii_digit() {
                num.push(chars[j]);
                j += 1;
            }
            if !num.is_empty()
                && j < chars.len()
                && matches!(chars[j], '话' | '話' | '集' | '回' | '期')
            {
                found = num.parse::<i64>().ok().or(found);
            }
        }
    }
    if let Some(n) = found.filter(|n| *n > 0) {
        return Some(n);
    }
    // EPn（大小写不敏感；"episode" 的 ep 后跟字母不算）
    let lower = title.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == b'e' && bytes[i + 1] == b'p' {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let start = j;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > start {
                if let Ok(n) = lower[start..j].parse::<i64>() {
                    if n > 0 {
                        return Some(n);
                    }
                }
            }
        }
        i += 1;
    }
    // 兜底：最后一个 <=999 的数字串（源站前缀 bilibili1 的 1 也会命中，
    // 电影条目当第 1 集处理无害；年份被排除）
    let mut current = String::new();
    let mut last: Option<i64> = None;
    for ch in title.chars() {
        if ch.is_ascii_digit() {
            current.push(ch);
        } else if !current.is_empty() {
            if let Ok(n) = current.parse::<i64>() {
                if (1..=999).contains(&n) {
                    last = Some(n);
                }
            }
            current.clear();
        }
    }
    if !current.is_empty() {
        if let Ok(n) = current.parse::<i64>() {
            if (1..=999).contains(&n) {
                last = Some(n);
            }
        }
    }
    last
}

/// 从搜索响应里选最匹配的一集（纯逻辑，可单测）。
/// 响应形状：{animes:[{animeId,animeTitle,episodes:[{episodeId,episodeTitle}]}]}
/// 评分 = 标题分 + 集数分：集号对上 +50；API 已按 episode 过滤到单集
/// （集标题抠不出号）+20；集号明确不对上直接排除。电影（episode=None）
/// 偏好单集条目/第 1 集。多个候选时标题分 <30 视为没匹配上（宁缺毋滥，
/// 挂错弹幕比没弹幕更难受）；只有一个候选时信任服务端搜索结果。
fn pick_danmu_matches(resp: &Value, title: &str, episode: Option<i64>) -> Vec<DanmuMatch> {
    let Some(animes) = resp.get("animes").and_then(|v| v.as_array()) else { return Vec::new() };
    let mut scored: Vec<(f64, DanmuMatch)> = Vec::new();
    for anime in animes {
        let anime_title = anime
            .get("animeTitle")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let title_score = title_match_score(title, &anime_title);
        if animes.len() > 1 && title_score < 30.0 {
            continue;
        }
        let Some(episodes) = anime.get("episodes").and_then(|v| v.as_array()) else {
            continue;
        };
        for ep in episodes {
            let episode_id = ep
                .get("episodeId")
                .and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
                })
                .filter(|id| *id > 0);
            let Some(episode_id) = episode_id else {
                continue;
            };
            let episode_title = ep
                .get("episodeTitle")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let parsed = episode_number_from_title(&episode_title);
            let episode_score = match episode {
                Some(want) => match parsed {
                    Some(n) if n == want => 50.0,
                    Some(_) => continue, // 集号明确不对，排除
                    None if episodes.len() == 1 => 20.0,
                    None => 0.0,
                },
                None => {
                    let mut score = 0.0;
                    if episodes.len() == 1 {
                        score += 10.0; // 电影通常单集条目
                    }
                    match parsed {
                        Some(1) => score += 10.0,
                        None => score += 5.0, // 「剧场版」类无集号标题
                        Some(_) => {}
                    }
                    score
                }
            };
            let total = title_score + episode_score;
            scored.push((total, DanmuMatch {
                episode_id,
                anime_title: anime_title.clone(),
                episode_title,
            }));
        }
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut seen = std::collections::HashSet::new();
    scored.into_iter().map(|(_, m)| m)
        .filter(|m| seen.insert(m.episode_id)).take(8).collect()
}

fn pick_danmu_match(resp: &Value, title: &str, episode: Option<i64>) -> Option<DanmuMatch> {
    pick_danmu_matches(resp, title, episode).into_iter().next()
}

/// 按标题（+集号）匹配弹幕库条目。没匹配上返回 Ok(None)（前端静默无弹幕），
/// 只有地址没配/网络/服务错误才 Err。
/// 兼容策略：带 episode 参数查不到就去掉参数重查（服务端集号口径可能与
/// Emby 不一致，如绝对集号 vs 季内集号），靠集标题抠号选集；电影
/// （episode=None）先不带参数，查不到再带 episode=1 重查。
#[tauri::command]
pub async fn danmu_match(
    state: State<'_, AppState>,
    title: String,
    episode: Option<i64>,
) -> Result<Option<DanmuMatch>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let title = title.trim().to_string();
        if title.is_empty() {
            return Ok(None);
        }
        let base = danmu_base_url(&st)?;
        let episode = episode.filter(|n| *n > 0);
        let attempts: Vec<Option<i64>> = match episode {
            Some(n) => vec![Some(n), None],
            None => vec![None, Some(1)],
        };
        let last = attempts.len() - 1;
        for (i, attempt_episode) in attempts.into_iter().enumerate() {
            let mut url = format!(
                "{base}/api/v2/search/episodes?anime={}",
                emby::url_encode(&title)
            );
            if let Some(n) = attempt_episode {
                url.push_str(&format!("&episode={n}"));
            }
            match danmu_get_json(&url, "匹配弹幕") {
                Ok(resp) => {
                    let matched = pick_danmu_match(&resp, &title, episode);
                    if matched.is_some() || i == last {
                        match &matched {
                            Some(m) => util::log(&format!(
                                "[danmu] 匹配成功 title={title:?} episode={episode:?} -> episode_id={} anime={:?} ep={:?}",
                                m.episode_id, m.anime_title, m.episode_title
                            )),
                            None => util::log(&format!(
                                "[danmu] 未匹配到弹幕 title={title:?} episode={episode:?}"
                            )),
                        }
                        return Ok(matched);
                    }
                    // 本轮没匹配上，换一种 episode 参数口径再试
                }
                Err(e) => {
                    if i == last {
                        return Err(e);
                    }
                    util::log(&format!(
                        "[danmu] 搜索失败，换 episode 参数口径重试: {e}"
                    ));
                }
            }
        }
        Ok(None)
    })
    .await
}

/// 候选链（0.6.3）：首选源 0 条时前端依次换候选，不再一棵树吊死。
#[tauri::command]
pub async fn danmu_match_candidates(
    state: State<'_, AppState>,
    title: String,
    episode: Option<i64>,
) -> Result<Vec<DanmuMatch>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let title = title.trim().to_string();
        if title.is_empty() { return Ok(Vec::new()); }
        let base = danmu_base_url(&st)?;
        let episode = episode.filter(|n| *n > 0);
        let attempts: Vec<Option<i64>> = match episode {
            Some(n) => vec![Some(n), None],
            None => vec![None, Some(1)],
        };
        let mut out: Vec<DanmuMatch> = Vec::new();
        let mut last_err: Option<String> = None;
        for attempt_episode in attempts {
            let mut url = format!("{base}/api/v2/search/episodes?anime={}", emby::url_encode(&title));
            if let Some(n) = attempt_episode { url.push_str(&format!("&episode={n}")); }
            match danmu_get_json(&url, "匹配弹幕") {
                Ok(resp) => {
                    for m in pick_danmu_matches(&resp, &title, episode) {
                        if !out.iter().any(|x| x.episode_id == m.episode_id) { out.push(m); }
                    }
                    if out.len() >= 5 { break; }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if out.is_empty() {
            if let Some(e) = last_err { return Err(e); }
        }
        util::log(&format!("[danmu] 候选 {} 个 title={title:?} episode={episode:?}", out.len()));
        Ok(out.into_iter().take(8).collect())
    }).await
}

/// 解析单条弹幕的 p 字段（纯逻辑，可单测）：
/// p = "time,mode,color,uid"（弹弹play 格式），m = 文本。
/// 容错：time 解析不出/为负/文本为空 -> None（跳过该条）；
/// mode 解析不出或非 1/4/5 -> 1 滚动；color 解析不出/越界 -> 白色。
fn parse_danmu_comment(p: &str, m: &str) -> Option<DanmuComment> {
    let text = m.trim().to_string();
    if text.is_empty() {
        return None;
    }
    let mut fields = p.split(',');
    let time_sec: f64 = fields.next()?.trim().parse().ok()?;
    if !time_sec.is_finite() || time_sec < 0.0 {
        return None;
    }
    let mode_raw: i64 = fields
        .next()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .map(|f| f as i64)
        .unwrap_or(1);
    let mode = match mode_raw {
        4 => 4,
        5 => 5,
        _ => 1,
    };
    let color: i64 = fields
        .next()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .filter(|c| (0..=0xFF_FFFF).contains(c))
        .unwrap_or(0xFF_FFFF);
    Some(DanmuComment {
        time_sec,
        text,
        color,
        mode,
    })
}

/// 解析评论响应（纯逻辑，可单测）：
/// {count, comments:[{p:"time,mode,color,uid", m:"text"}]}，
/// 坏条目跳过，结果按 time_sec 升序（前端播放时顺序消费）。
fn parse_danmu_comments(resp: &Value) -> Vec<DanmuComment> {
    let mut out: Vec<DanmuComment> = resp
        .get("comments")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let p = item.get("p")?.as_str()?;
                    let m = item.get("m")?.as_str()?;
                    parse_danmu_comment(p, m)
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| {
        a.time_sec
            .partial_cmp(&b.time_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// 拉取某集全部弹幕（含关联源 withRelated=true）。
#[tauri::command]
pub async fn danmu_comments(
    state: State<'_, AppState>,
    episode_id: i64,
) -> Result<Vec<DanmuComment>, String> {
    let st = state.inner().clone();
    blocking(move || {
        if episode_id <= 0 {
            return Err("弹幕条目 id 不正确，请重新匹配弹幕".to_string());
        }
        let base = danmu_base_url(&st)?;
        let url = format!("{base}/api/v2/comment/{episode_id}?withRelated=true");
        let resp = danmu_get_json(&url, "加载弹幕")?;
        let comments = parse_danmu_comments(&resp);
        util::log(&format!(
            "[danmu] episode_id={episode_id} 弹幕 {} 条",
            comments.len()
        ));
        Ok(comments)
    })
    .await
}

#[cfg(test)]
mod danmu_tests {
    use super::*;

    #[test]
    fn parse_p_field_modes_and_colors() {
        // 滚动 / 底部 / 顶部
        let c = parse_danmu_comment("12.5,1,16777215,uid123", "前方高能").unwrap();
        assert_eq!(c.time_sec, 12.5);
        assert_eq!(c.mode, 1);
        assert_eq!(c.color, 16777215);
        assert_eq!(c.text, "前方高能");
        assert_eq!(parse_danmu_comment("3,4,16711680,u", "底部").unwrap().mode, 4);
        assert_eq!(parse_danmu_comment("3,5,255,u", "顶部").unwrap().mode, 5);
        // 未知模式（6 逆向/7 精准等）归一滚动
        assert_eq!(parse_danmu_comment("3,6,255,u", "逆向").unwrap().mode, 1);
        assert_eq!(parse_danmu_comment("3,7,255,u", "精准").unwrap().mode, 1);
        // color 坏值/越界回退白色，mode 坏值回退滚动，条目保留
        let c = parse_danmu_comment("1.0,abc,notacolor,u", "容错").unwrap();
        assert_eq!(c.mode, 1);
        assert_eq!(c.color, 16777215);
        assert_eq!(
            parse_danmu_comment("1.0,1,99999999,u", "越界色").unwrap().color,
            16777215
        );
        // 只有 time,mode 两段也能解析
        assert!(parse_danmu_comment("2.0,1", "短 p").is_some());
    }

    #[test]
    fn parse_p_field_rejects_unplaceable() {
        // time 坏/负/空文本 -> 跳过
        assert!(parse_danmu_comment("abc,1,16777215,u", "x").is_none());
        assert!(parse_danmu_comment("-1,1,16777215,u", "x").is_none());
        assert!(parse_danmu_comment("", "x").is_none());
        assert!(parse_danmu_comment("1,1,16777215,u", "   ").is_none());
        assert!(parse_danmu_comment("1,1,16777215,u", "").is_none());
    }

    #[test]
    fn parse_comments_skips_bad_and_sorts() {
        let resp = json!({
            "count": 4,
            "comments": [
                {"p": "30.0,1,16777215,u1", "m": "后"},
                {"p": "bad,1,16777215,u2", "m": "坏时间"},
                {"p": "5.0,5,16711680,u3", "m": "先"},
                {"m": "缺 p"},
                {"p": "10.0,4,255,u4"}
            ]
        });
        let comments = parse_danmu_comments(&resp);
        assert_eq!(comments.len(), 2);
        assert_eq!(comments[0].text, "先");
        assert_eq!(comments[0].mode, 5);
        assert_eq!(comments[1].text, "后");
        // 响应形状不对 -> 空，不 panic
        assert!(parse_danmu_comments(&json!({})).is_empty());
        assert!(parse_danmu_comments(&json!({"comments": "nope"})).is_empty());
    }

    #[test]
    fn title_score_ordering() {
        assert_eq!(title_match_score("葬送的芙莉莲", "葬送的芙莉莲"), 100.0);
        // 标点/空格差异不影响相等
        assert_eq!(title_match_score("Re:从零开始", "Re 从零开始"), 100.0);
        // 包含（季名后缀）高分但低于相等
        let contains = title_match_score("葬送的芙莉莲", "葬送的芙莉莲 第二季");
        assert!(contains > 70.0 && contains < 100.0, "{contains}");
        // 无关标题低分
        assert!(title_match_score("葬送的芙莉莲", "进击的巨人") < 30.0);
        assert_eq!(title_match_score("", "任意"), 0.0);
    }

    #[test]
    fn episode_number_extraction() {
        assert_eq!(episode_number_from_title("第12话"), Some(12));
        assert_eq!(episode_number_from_title("第2季 第12话"), Some(12));
        assert_eq!(episode_number_from_title("EP03 开始"), Some(3));
        assert_eq!(episode_number_from_title("剧场版"), None);
        assert_eq!(episode_number_from_title(""), None);
        // dm.1e.lol 实测标题形态（2026-12-22 探活）
        assert_eq!(
            episode_number_from_title("【bilibili1】 第1话 冒险的结束"),
            Some(1)
        );
        assert_eq!(
            episode_number_from_title("【qq】 第1季[普通话版] 第12话"),
            Some(12)
        );
        assert_eq!(
            episode_number_from_title("【migu】 《葬送的芙莉莲》01冒险的结束"),
            Some(1)
        );
        assert_eq!(episode_number_from_title("【qq】 铃芽之旅（原声版）"), None);
        // 集号后的年份不抢集号
        assert_eq!(episode_number_from_title("第12话 2023年的回忆"), Some(12));
        assert_eq!(episode_number_from_title("铃芽之旅(2022)"), None);
    }

    #[test]
    fn pick_match_prefers_exact_title_and_episode() {
        let resp = json!({
            "animes": [
                {"animeId": 1, "animeTitle": "葬送的芙莉莲 第二季", "episodes": [
                    {"episodeId": 101, "episodeTitle": "第1话"},
                    {"episodeId": 112, "episodeTitle": "第12话"}
                ]},
                {"animeId": 2, "animeTitle": "葬送的芙莉莲", "episodes": [
                    {"episodeId": 201, "episodeTitle": "第1话"},
                    {"episodeId": 212, "episodeTitle": "第12话"}
                ]},
                {"animeId": 3, "animeTitle": "进击的巨人", "episodes": [
                    {"episodeId": 312, "episodeTitle": "第12话"}
                ]}
            ]
        });
        let m = pick_danmu_match(&resp, "葬送的芙莉莲", Some(12)).unwrap();
        assert_eq!(m.episode_id, 212);
        assert_eq!(m.anime_title, "葬送的芙莉莲");
        assert_eq!(m.episode_title, "第12话");
        // 集号对不上任何条目 -> None（不拿错集弹幕凑数）
        assert!(pick_danmu_match(&resp, "葬送的芙莉莲", Some(99)).is_none());
        // 标题完全无关且多候选 -> None
        assert!(pick_danmu_match(&resp, "不存在的番剧xyz", Some(1)).is_none());
    }

    #[test]
    fn pick_match_movie_and_filtered_single() {
        // 电影：episode=None，单集无集号条目胜出
        let resp = json!({
            "animes": [
                {"animeId": 1, "animeTitle": "铃芽之旅", "episodes": [
                    {"episodeId": 11, "episodeTitle": "剧场版"}
                ]},
                {"animeId": 2, "animeTitle": "铃芽之旅 特典", "episodes": [
                    {"episodeId": 21, "episodeTitle": "第1话"},
                    {"episodeId": 22, "episodeTitle": "第2话"}
                ]}
            ]
        });
        let m = pick_danmu_match(&resp, "铃芽之旅", None).unwrap();
        assert_eq!(m.episode_id, 11);
        // API 已按 episode 过滤到单集、集标题无号：接受，id 字符串也认
        let resp = json!({
            "animes": [
                {"animeId": 1, "animeTitle": "某番", "episodes": [
                    {"episodeId": "555", "episodeTitle": "开始的故事"}
                ]}
            ]
        });
        let m = pick_danmu_match(&resp, "某番", Some(1)).unwrap();
        assert_eq!(m.episode_id, 555);
        // 空响应 -> None
        assert!(pick_danmu_match(&json!({"animes": []}), "某番", Some(1)).is_none());
        assert!(pick_danmu_match(&json!({}), "某番", None).is_none());
    }
}

// ---------------------------------------------------------------------------
// 热更新（Tauri updater + GitHub Releases latest.json，签名校验）
// ---------------------------------------------------------------------------

#[derive(Serialize)]
pub struct UpdateInfoDto {
    pub version: String,
    pub notes: Option<String>,
}

fn proxied_updater(app: &AppHandle) -> Result<tauri_plugin_updater::Updater, String> {
    use tauri_plugin_updater::UpdaterExt;
    let mut builder = app.updater_builder();
    // 热更新也走全局代理（0.5.10，无直连例外）
    if let Some(proxy) = crate::util::current_proxy() {
        if let Ok(url) = url::Url::parse(&proxy) {
            crate::util::log(&format!("[proxy] 热更新走代理 {}", crate::util::redact_userinfo(&proxy)));
            builder = builder.proxy(url);
        }
    }
    builder.build().map_err(|e| format!("更新器不可用：{e}"))
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<Option<UpdateInfoDto>, String> {
    let updater = proxied_updater(&app)?;
    match updater.check().await {
        Ok(Some(u)) => Ok(Some(UpdateInfoDto { version: u.version.clone(), notes: u.body.clone() })),
        Ok(None) => Ok(None),
        Err(e) => Err(format!("检查更新失败：{e}")),
    }
}

#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let updater = proxied_updater(&app)?;
    let update = updater.check().await
        .map_err(|e| format!("检查更新失败：{e}"))?
        .ok_or_else(|| "已是最新版本".to_string())?;
    crate::util::log(&format!("[updater] 下载安装 {}", update.version));
    update.download_and_install(|_, _| {}, || {}).await
        .map_err(|e| format!("下载安装更新失败：{e}"))?;
    app.restart();
}
