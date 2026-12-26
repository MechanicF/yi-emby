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

fn server_custom_name(server: &StoredServer) -> Option<String> {
    emby::legacy_custom_name(
        server.custom_name.as_deref(),
        &server.name,
        server.server_name.as_deref(),
        &server.username,
        &server.address,
    )
}

fn server_display_name(server: &StoredServer) -> String {
    emby::stored_server_display_name(
        server.custom_name.as_deref(),
        &server.name,
        server.server_name.as_deref(),
        &server.username,
        &server.address,
    )
}

fn server_dto(server: &StoredServer, active: bool) -> ServerDto {
    let display_name = server_display_name(server);
    ServerDto {
        id: server.id.clone(),
        name: display_name.clone(),
        custom_name: server_custom_name(server),
        display_name,
        server_name: emby::clean_display_name(server.server_name.as_deref()),
        address: server.address.clone(),
        username: server.username.clone(),
        active,
    }
}

#[tauri::command]
pub fn list_servers(state: State<'_, AppState>) -> Vec<ServerDto> {
    let st = state.inner().clone();
    let (servers, active_id) = {
        let cfg = st.config.lock().unwrap();
        (cfg.servers.clone(), cfg.active_server_id.clone())
    };
    // 非当前服以前从不补 ServerName，版本列表只能落到旧 name。
    // 列表返回不等待网络，后台并行补齐并落盘；本次显示先用主机名兜底。
    let missing: Vec<_> = servers
        .iter()
        .filter(|s| emby::clean_display_name(s.server_name.as_deref()).is_none())
        .cloned()
        .collect();
    if !missing.is_empty() {
        std::thread::spawn(move || {
            for server in missing {
                // DS P2：前端多次 listServers 不重复打 /System/Info
                static BACKFILLING: std::sync::OnceLock<
                    std::sync::Mutex<std::collections::HashSet<String>>,
                > = std::sync::OnceLock::new();
                let set = BACKFILLING.get_or_init(Default::default);
                if !set.lock().unwrap().insert(server.id.clone()) {
                    continue;
                }
                let client = EmbyClient::from_server(&server, &st.device_id());
                backfill_server_name_for(&st, &server.id, &client);
                set.lock().unwrap().remove(&server.id);
            }
        });
    }
    servers
        .iter()
        .map(|s| server_dto(s, active_id.as_deref() == Some(s.id.as_str())))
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
        // 命名优先级：用户自定义 > ServerName > 主机名。
        // 地址形态的 name 是旧前端误传，绝不算自定义名。
        let requested_custom = emby::clean_display_name(Some(&name));
        let server_id = {
            let mut cfg = st.config.lock().unwrap();
            // 同地址+同用户已存在则更新 token/名称，不重复添加
            if let Some(existing) = cfg
                .servers
                .iter_mut()
                .find(|s| s.address == normalized && s.username == username)
            {
                if requested_custom.is_some() {
                    existing.custom_name = requested_custom.clone();
                } else if existing.custom_name.is_none() {
                    // 把旧 name 里的真备注迁移到 custom_name；URL 自动名丢弃
                    existing.custom_name = server_custom_name(existing);
                }
                existing.token = token;
                existing.user_id = user_id;
                if fetched_server_name.is_some() {
                    existing.server_name = fetched_server_name.clone();
                }
                existing.name = server_display_name(existing);
                existing.id.clone()
            } else {
                let id = util::random_hex(8);
                let mut server = StoredServer {
                    id: id.clone(),
                    name: String::new(),
                    address: normalized.clone(),
                    username: username.clone(),
                    user_id,
                    token,
                    server_name: fetched_server_name.clone(),
                    custom_name: requested_custom.clone(),
                };
                server.name = server_display_name(&server);
                cfg.servers.push(server);
                id
            }
        };
        let dto = {
            let mut cfg = st.config.lock().unwrap();
            cfg.active_server_id = Some(server_id.clone());
            cfg.servers
                .iter()
                .find(|s| s.id == server_id)
                .map(|s| server_dto(s, true))
                .ok_or_else(|| "服务器不存在".to_string())?
        };
        st.save_config();
        Ok(dto)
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

/// 修改服务器显示名。空字符串 = 清除自定义名，回到 ServerName/主机名。
#[tauri::command]
pub fn rename_server(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> Result<ServerDto, String> {
    let trimmed = name.trim();
    if trimmed.chars().count() > 64 {
        return Err("显示名太长了，最多 64 个字".to_string());
    }
    if emby::is_url_like_name(trimmed) {
        return Err("显示名不能填网址，填个好认的名字就行".to_string());
    }
    let dto = {
        let mut cfg = state.config.lock().unwrap();
        let active = cfg.active_server_id.as_deref() == Some(id.as_str());
        let server = cfg
            .servers
            .iter_mut()
            .find(|s| s.id == id)
            .ok_or_else(|| "服务器不存在".to_string())?;
        server.custom_name = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
        server.name = server_display_name(server);
        server_dto(server, active)
    };
    state.save_config();
    Ok(dto)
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

fn backfill_server_name_for(st: &AppState, server_id: &str, client: &EmbyClient) -> Option<String> {
    static BACKFILLING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    let set = BACKFILLING.get_or_init(Default::default);
    if !set.lock().unwrap().insert(server_id.to_string()) {
        return None;
    }
    struct Claim<'a>(&'a std::sync::Mutex<std::collections::HashSet<String>>, String);
    impl Drop for Claim<'_> {
        fn drop(&mut self) { self.0.lock().unwrap().remove(&self.1); }
    }
    let _claim = Claim(set, server_id.to_string());
    let needs = {
        let cfg = st.config.lock().unwrap();
        cfg.servers
            .iter()
            .find(|s| s.id == server_id)
            .map(|s| emby::clean_display_name(s.server_name.as_deref()).is_none())
            .unwrap_or(false)
    };
    if !needs {
        return None;
    }
    let server_name = emby::clean_display_name(client.server_name().as_deref())?;
    let mut changed = false;
    {
        let mut cfg = st.config.lock().unwrap();
        if let Some(srv) = cfg.servers.iter_mut().find(|s| s.id == server_id) {
            if emby::clean_display_name(srv.server_name.as_deref()).is_none() {
                util::log(&format!(
                    "[server] 自动补名：{} -> {server_name}",
                    server_display_name(srv)
                ));
                srv.server_name = Some(server_name.clone());
                if srv.custom_name.is_none() {
                    srv.custom_name = server_custom_name(srv);
                }
                srv.name = server_display_name(srv);
                changed = true;
            }
        }
    }
    if changed {
        st.save_config();
    }
    Some(server_name)
}

fn backfill_server_name(st: &AppState, client: &EmbyClient) {
    if let Ok(server) = st.active_server() {
        backfill_server_name_for(st, &server.id, client);
    }
}

/// 查询某台非当前服前确保 ServerName 已补齐，并返回统一显示名。
/// 只在缺失时多发一次 /System/Info，成功后落盘，后续零额外请求。
fn ensure_server_display_name(
    st: &AppState,
    server: &mut StoredServer,
    client: &EmbyClient,
) -> String {
    if emby::clean_display_name(server.server_name.as_deref()).is_none() {
        if let Some(name) = backfill_server_name_for(st, &server.id, client) {
            server.server_name = Some(name);
        }
    }
    server_display_name(server)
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
        for mut server in ordered {
            let device_id = device_id.clone();
            let is_active = Some(&server.id) == active_id.as_ref();
            let tx = tx.clone();
            let st = st.clone();
            std::thread::spawn(move || {
                let client = EmbyClient::from_server(&server, &device_id);
                let name = ensure_server_display_name(&st, &mut server, &client);
                let mut home = client.home();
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
        let mut server = {
            let cfg = st.config.lock().unwrap();
            cfg.servers.iter().find(|sv| sv.id == server_id).cloned()
                .ok_or_else(|| "服务器不存在".to_string())?
        };
        let client = EmbyClient::from_server(&server, &st.device_id());
        let display = ensure_server_display_name(&st, &mut server, &client);
        let mut items = client.search(&query)?;
        for it in &mut items {
            it.server_id = Some(server.id.clone());
            it.server_name = Some(display.clone());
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

#[derive(Serialize)]
pub struct ResumeAllDto {
    pub items: Vec<ItemDto>,
    /// 单服失败/超时标注（显示名，不露地址）；前端小字提示不整页报错
    pub warnings: Vec<String>,
}

/// 继续观看多服聚合（beta.4）：所有已登录服务器并行拉 Resume，
/// 按 LastPlayedDate 倒序合并，标注来源；单服失败/超时跳过并标注。
/// 去重与跨服借图在前端 resumeAggregate 纯逻辑做（保留最近播放一条，
/// 缺图从被去重条目借 cover/backdrop）；这里多留余量再截断，
/// 免得去重前截断把独有条目挤掉。
#[tauri::command]
pub async fn get_resume_all(state: State<'_, AppState>) -> Result<ResumeAllDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let servers = { st.config.lock().unwrap().servers.clone() };
        if servers.is_empty() { return Err("尚未添加服务器".to_string()); }
        let device_id = st.device_id();
        let total = servers.len();
        let (tx, rx) = std::sync::mpsc::channel();
        for mut server in servers {
            let device_id = device_id.clone();
            let st = st.clone();
            let tx = tx.clone();
            std::thread::spawn(move || {
                let client = EmbyClient::from_server(&server, &device_id);
                let name = ensure_server_display_name(&st, &mut server, &client);
                let result = client.resume().map(|mut items| {
                    for it in &mut items {
                        it.server_id = Some(server.id.clone());
                        it.server_name = Some(name.clone());
                    }
                    items
                });
                let _ = tx.send((name, result));
            });
        }
        drop(tx);
        // 整体截止 12s：慢服超时跳过标注，不拖列表（同 home-all 口径）
        let mut all: Vec<ItemDto> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut received = 0usize;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        while received < total {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() { break; }
            match rx.recv_timeout(remain) {
                Ok((name, Ok(items))) => { received += 1; all.extend(items); let _ = name; }
                Ok((name, Err(e))) => {
                    received += 1;
                    util::log(&format!("[resume-all] {name} 拉取失败，跳过: {e}"));
                    warnings.push(format!("{name} 加载失败，已跳过"));
                }
                Err(_) => break,
            }
        }
        if received < total {
            warnings.push(format!("{} 台服务器响应超时，已跳过", total - received));
        }
        all.sort_by(|a, b| b.last_played_date.cmp(&a.last_played_date));
        all.truncate(180);
        util::log(&format!(
            "[resume-all] servers={total} received={received} items={} warnings={}",
            all.len(), warnings.len()
        ));
        Ok(ResumeAllDto { items: all, warnings })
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
    if dir.is_symlink() {
        return Err("缓存目录不安全，已拒绝清理".to_string());
    }
    let canon = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let comps: Vec<String> = canon.components()
        .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
        .collect();
    let bad = ["windows", "program files", "program files (x86)", "system32"];
    let user_bad = ["documents", "desktop", "downloads", "pictures", "music", "videos"];
    let has_cache_marker = comps.iter().any(|c| {
        c.contains("cache") || c.contains("yiemby") || c.contains("screenshot") || c == "temp" || c == "tmp"
    });
    if comps.len() < 3
        || comps.iter().any(|c| bad.contains(&c.as_str()))
        || (comps.iter().any(|c| user_bad.contains(&c.as_str())) && !has_cache_marker)
    {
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

#[derive(Serialize)]
pub struct FailedServerDto {
    pub server_name: String,
    pub reason: String,
}

#[derive(Serialize)]
pub struct OtherVersionsDto {
    pub versions: Vec<emby::OtherVersionDto>,
    pub failed: Vec<FailedServerDto>,
}

/// 其他服务器版本（0.6.10）：跨已添加服务器找同一资源，详情页右侧列表。
/// 全服并行、总截止 9s；慢服/失败降级进 failed 标注，不拖详情首屏
/// （前端异步调用）。当前服不在结果里（前端自己拼当前行高亮）。
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn get_other_versions(
    state: State<'_, AppState>,
    name: String,
    series_name: Option<String>,
    item_type: String,
    year: Option<i64>,
    tmdb_id: Option<i64>,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    current_server_id: Option<String>,
) -> Result<OtherVersionsDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let (servers, active_id) = {
            let cfg = st.config.lock().unwrap();
            (cfg.servers.clone(), cfg.active_server_id.clone())
        };
        let identity = emby::VersionIdentity {
            name,
            series_name,
            item_type,
            year,
            tmdb_id,
            season_number,
            episode_number,
        };
        // DS P3：按详情页所在服过滤（深链/返回时可能非 active），缺省回退 active
        let exclude_id = current_server_id.filter(|x| !x.is_empty()).or(active_id);
        let others: Vec<_> = servers
            .into_iter()
            .filter(|s| Some(s.id.as_str()) != exclude_id.as_deref())
            .collect();
        if others.is_empty() {
            return Ok(OtherVersionsDto { versions: Vec::new(), failed: Vec::new() });
        }
        let device_id = st.device_id();
        let (tx, rx) = std::sync::mpsc::channel();
        for server in &others {
            let tx = tx.clone();
            let mut server = server.clone();
            let identity = identity.clone();
            let device_id = device_id.clone();
            let st = st.clone();
            std::thread::spawn(move || {
                // 显示名全站统一：自定义 > ServerName > 主机名。
                // 非当前服缺 ServerName 时先补齐再查版本，旧 URL name 不再冒充备注。
                let client = EmbyClient::from_server(&server, &device_id);
                let display = ensure_server_display_name(&st, &mut server, &client);
                let r = client.other_versions(&server.id, &display, &identity);
                // DS P2：回传 server.id 去重，重名服不互相吞降级标注
                let _ = tx.send((server.id.clone(), display, r));
            });
        }
        drop(tx);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(9);
        let mut versions = Vec::new();
        let mut failed = Vec::new();
        let mut answered: Vec<String> = Vec::new();
        while answered.len() < others.len() {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() {
                break;
            }
            match rx.recv_timeout(remain) {
                Ok((sid, _display, Ok(mut vs))) => {
                    answered.push(sid);
                    versions.append(&mut vs);
                }
                Ok((sid, display, Err(e))) => {
                    util::log(&format!("[versions] {display} 查询失败，跳过: {e}"));
                    answered.push(sid);
                    failed.push(FailedServerDto {
                        server_name: display,
                        reason: if e.contains("超时") {
                            "响应超时，已跳过".to_string()
                        } else {
                            "查询失败，已跳过".to_string()
                        },
                    });
                }
                Err(_) => break,
            }
        }
        for server in &others {
            if !answered.contains(&server.id) {
                // 超时服可能已在线程里补到 ServerName，优先读最新配置
                let latest = {
                    let cfg = st.config.lock().unwrap();
                    cfg.servers.iter().find(|s| s.id == server.id).cloned()
                };
                let display = latest
                    .as_ref()
                    .map(server_display_name)
                    .unwrap_or_else(|| server_display_name(server));
                util::log(&format!("[versions] {display} 超过总截止，已跳过"));
                failed.push(FailedServerDto {
                    server_name: display,
                    reason: "响应超时，已跳过".to_string(),
                });
            }
        }
        // TMDB 精确在前，其次分辨率/码率高的在前
        versions.sort_by(|a, b| {
            let rank = |v: &emby::OtherVersionDto| if v.match_kind == "tmdb" { 0 } else { 1 };
            let best = |v: &emby::OtherVersionDto| {
                v.sources
                    .iter()
                    .map(|s| (s.height.unwrap_or(0), s.bitrate.unwrap_or(0)))
                    .max()
                    .unwrap_or((0, 0))
            };
            rank(a).cmp(&rank(b)).then(best(b).cmp(&best(a)))
        });
        util::log(&format!(
            "[versions] {} 个版本，{} 台服降级",
            versions.len(),
            failed.len()
        ));
        Ok(OtherVersionsDto { versions, failed })
    })
    .await
}

#[derive(Serialize)]
pub struct SyncProgressDto {
    /// "synced" 已写入 | "kept_target" 目标更新/更靠后保留 |
    /// "nothing" 无可同步 | "failed" 同步失败（不阻塞切换）
    pub status: String,
    pub message: String,
}

/// 切服版本同步播放进度/已观看标记（0.6.17）：详情页点「其他服务器
/// 版本」切换前调用。双服都新鲜拉 UserData 再按 decide_sync「只进
/// 不退」决策写入目标服；任何失败只回 failed 状态，前端照常切换。
#[tauri::command]
pub async fn sync_version_progress(
    state: State<'_, AppState>,
    from_server_id: String,
    from_item_id: String,
    to_server_id: String,
    to_item_id: String,
) -> Result<SyncProgressDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let find = |id: &str| {
            st.config
                .lock()
                .unwrap()
                .servers
                .iter()
                .find(|sv| sv.id == id)
                .cloned()
        };
        let (Some(from_sv), Some(to_sv)) = (find(&from_server_id), find(&to_server_id)) else {
            return Ok(SyncProgressDto {
                status: "failed".into(),
                message: "进度同步失败，不影响切换".into(),
            });
        };
        if from_item_id.trim().is_empty() || to_item_id.trim().is_empty() {
            return Ok(SyncProgressDto {
                status: "nothing".into(),
                message: String::new(),
            });
        }
        if from_server_id == to_server_id {
            return Ok(SyncProgressDto {
                status: "nothing".into(),
                message: String::new(),
            });
        }
        let device_id = st.device_id();
        let from_client = EmbyClient::from_server(&from_sv, &device_id);
        let to_client = EmbyClient::from_server(&to_sv, &device_id);
        // 双服并行拉取：慢服时切换等待封顶单服超时（5s），不串行叠加
        let (src_r, tgt_r) = std::thread::scope(|scope| {
            let a = scope.spawn(|| from_client.watch_state(&from_item_id));
            let b = scope.spawn(|| to_client.watch_state(&to_item_id));
            (
                a.join().unwrap_or_else(|_| Err("拉取线程异常".into())),
                b.join().unwrap_or_else(|_| Err("拉取线程异常".into())),
            )
        });
        let src = match src_r {
            Ok(v) => v,
            Err(e) => {
                util::log(&format!("[sync] 当前服进度拉取失败，跳过同步: {e}"));
                return Ok(SyncProgressDto {
                    status: "failed".into(),
                    message: "进度同步失败，不影响切换".into(),
                });
            }
        };
        let tgt = match tgt_r {
            Ok(v) => v,
            Err(e) => {
                util::log(&format!("[sync] 目标服进度拉取失败，跳过同步: {e}"));
                return Ok(SyncProgressDto {
                    status: "failed".into(),
                    message: "进度同步失败，不影响切换".into(),
                });
            }
        };
        match emby::decide_sync(&src, &tgt) {
            emby::SyncDecision::Write(pos, played, pct) => {
                match to_client.write_watch_state(&to_item_id, pos, played, pct) {
                    Ok(()) => {
                        util::log(&format!(
                            "[sync] 已同步到目标服 pos={}s played={played}",
                            pos / 10_000_000
                        ));
                        Ok(SyncProgressDto {
                            status: "synced".into(),
                            message: if played {
                                "已观看标记已同步".into()
                            } else {
                                "播放进度已同步".into()
                            },
                        })
                    }
                    Err(e) => {
                        util::log(&format!("[sync] 目标服写入失败: {e}"));
                        Ok(SyncProgressDto {
                            status: "failed".into(),
                            message: "进度同步失败，不影响切换".into(),
                        })
                    }
                }
            }
            emby::SyncDecision::KeepTarget => {
                util::log("[sync] 目标服进度更新/更靠后，保留不回退");
                Ok(SyncProgressDto {
                    status: "kept_target".into(),
                    message: "该服进度更新，已保留".into(),
                })
            }
            emby::SyncDecision::Nothing => Ok(SyncProgressDto {
                status: "nothing".into(),
                message: String::new(),
            }),
        }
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

#[derive(Serialize)]
pub struct FavoriteResultDto {
    pub item_id: String,
    pub is_favorite: bool,
    pub ducklog_status: String,
    pub ducklog_message: String,
}

/// 收藏 / 取消收藏：真实写 Emby 后回读确认，再同步 DuckLog 收藏。
#[tauri::command]
pub async fn set_favorite(
    state: State<'_, AppState>,
    item_id: String,
    favorite: bool,
) -> Result<FavoriteResultDto, String> {
    let st = state.inner().clone();
    blocking(move || {
        let client = active_client(&st)?;
        let identity = client.favorite_identity(&item_id).unwrap_or((false, None));
        let actual = client.set_favorite_verified(&item_id, favorite)?;
        let (ducklog_status, ducklog_message) = ducklog::sync_favorite(
            &st.config,
            &st.config_path,
            actual,
            identity.0,
            identity.1,
        );
        Ok(FavoriteResultDto {
            item_id,
            is_favorite: actual,
            ducklog_status,
            ducklog_message,
        })
    }).await
}

/// 继续观看独立页列表。
#[tauri::command]
pub async fn get_resume(state: State<'_, AppState>) -> Result<Vec<ItemDto>, String> {
    let st = state.inner().clone();
    blocking(move || active_client(&st)?.resume()).await
}

/// 移除一条继续观看记录。聚合列表条目带 server_id 时在所属服移除，
/// 不切换当前服；不带则按当前服（旧调用兼容）。
#[tauri::command]
pub async fn remove_resume(
    state: State<'_, AppState>,
    item_id: String,
    server_id: Option<String>,
) -> Result<(), String> {
    let st = state.inner().clone();
    blocking(move || {
        let client = match server_id.filter(|x| !x.trim().is_empty()) {
            Some(sid) => {
                let server = {
                    let cfg = st.config.lock().unwrap();
                    cfg.servers.iter().find(|sv| sv.id == sid).cloned()
                        .ok_or_else(|| "服务器不存在".to_string())?
                };
                EmbyClient::from_server(&server, &st.device_id())
            }
            None => active_client(&st)?,
        };
        client.remove_resume(&item_id)
    }).await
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
    /// "texture" | "wid"（0.7.0-beta.1，渲染层据此显隐 canvas）
    pub engine: String,
    /// 内部计划（候选 URL 链等）：Electron 主进程拦截 play 后剥离，
    /// 绝不下发渲染层。wid 模式为 None 且不序列化。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub __texture_plan: Option<Value>,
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
        // 0.6.21 取消代次：加载期用户关闭会 stop 自增代次，
        // 本 play 各阶段核对，取消后不再建 mpv 子窗盖详情页。
        let epoch = mpv::begin_play(&st);
        let cancelled = |stage: &str| -> Option<String> {
            if mpv::play_cancelled(&st, epoch) {
                util::log(&format!("[mpv] play 在{stage}已被关闭取消，中止"));
                Some("播放已取消".to_string())
            } else { None }
        };
        // 新媒体重置弹幕仲裁状态（DS P2）：旧集的副字幕选择/弹幕轨
        // 不带到新集，前端 applyTrackChoices 会下发本集的选择
        {
            let mut p = st.player.lock().unwrap();
            p.desired_secondary = -1;
            p.danmu_wanted = false;
            p.danmu_track_id = None;
        }

        let server = st.active_server()?;
        let client = EmbyClient::from_server(&server, &st.device_id());

        // 条目信息（标题/类型/tmdb/is_anime/季集号）
        // PLAY_FIELDS 已含 Chapters,Trickplay，章节/缩略图直接从 raw 解析，
        // 不为播放页再多发一次详情请求。
        let raw = client.play_item_raw(&item_id)?;
        if let Some(e) = cancelled("拉详情后") { return Err(e); }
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
        if let Some(e) = cancelled("PlaybackInfo 后") { return Err(e); }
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
            // DuckLog/Emby 进度同口径：优先条目精确 RunTimeTicks，
            // runtime_min 是截断分钟，只作最后兜底。
            duration_sec = raw.get("RunTimeTicks").and_then(|v| v.as_i64())
                .filter(|t| *t > 0)
                .map(|t| t as f64 / 10_000_000.0)
                .unwrap_or_else(|| item.runtime_min.unwrap_or(0) as f64 * 60.0);
        }
        if is_episode && (tmdb_id.is_none() || item.season_number.is_none() || item.episode_number.is_none()) {
            util::log(&format!(
                "[ducklog] 本集跳过同步：show_tmdb={tmdb_id:?} season={:?} episode={:?}",
                item.season_number, item.episode_number
            ));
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
            engine: "wid".to_string(),
        };
        let start_sec = (start_ticks.max(0) as f64) / 10_000_000.0;
        let engine = {
            let cfg = st.config.lock().unwrap();
            crate::config::validate_enum(&cfg.settings.playback_engine, &["texture", "wid"], "texture")
        };
        let req = mpv::PlayRequest {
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
        };
        // 纹理引擎：Rust 建会话/上报，计划交主进程 libmpv 执行；
        // wid：旧 mpv --wid 子窗口（回退路径原样保留）。
        let (outcome, texture_plan) = if engine == "texture" {
            let (o, plan) = mpv::start_texture(&app, &st, session, req, epoch)?;
            (o, Some(plan))
        } else {
            (mpv::start(&app, &st, session, req, epoch)?, None)
        };
        // 启动期间被关闭：会话刚装上 stop 可能已错过，这里兜底销毁
        if let Some(e) = cancelled("mpv 启动后") {
            mpv::finalize_session(&st, Some(&app), Some(generation), None, false);
            return Err(e);
        }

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
            engine,
            __texture_plan: texture_plan,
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

#[tauri::command]
pub async fn player_cmd(
    window: WebviewWindow,
    state: State<'_, AppState>,
    cmd: String,
    value: Value,
    direct: Option<Value>,
) -> Result<Value, String> {
    // 全屏走窗口（wid 子窗口随主窗口全屏；纹理 canvas 同理，前端再上报 rect）
    if cmd == "fullscreen" {
        let fullscreen = value.as_bool().unwrap_or(false);
        return window
            .set_fullscreen(fullscreen)
            .map(|_| Value::Null)
            .map_err(|e| format!("切换全屏失败: {e}"));
    }
    let st = state.inner().clone();
    blocking(move || {
        // 控制直达对账（0.7.4-beta.1）：主进程已先执行 libmpv，这里
        // 只记意图进状态机/上报，不再下发动作（抑制入队防双执行）。
        // seq 去重防重放，generation 不符的旧代对账直接丢弃不串集。
        let direct_applied = direct.as_ref()
            .and_then(|d| d.get("applied")).and_then(|v| v.as_bool()).unwrap_or(false);
        let _suppress_guard = if direct_applied {
            let seq = direct.as_ref().and_then(|d| d.get("seq")).and_then(|v| v.as_u64()).unwrap_or(0);
            let gen = direct.as_ref().and_then(|d| d.get("generation")).and_then(|v| v.as_u64()).unwrap_or(0);
            {
                let mut p = st.player.lock().unwrap();
                if seq == 0 || seq <= p.last_direct_seq {
                    crate::util::log(&format!("[direct] 对账重放丢弃 seq={seq} cmd={cmd} last={}", p.last_direct_seq));
                    return Ok(Value::Null);
                }
                // 旧代丢弃也推进序号：同 seq 重放不再重复处理；
                // 主进程对账串行且 seq 单调，不会误杀后续合法对账
                p.last_direct_seq = seq;
                let cur_gen = p.session.as_ref().map(|s| s.generation);
                if cur_gen != Some(gen) {
                    crate::util::log(&format!("[direct] 对账旧代丢弃 seq={seq} cmd={cmd} gen={gen} cur={cur_gen:?}"));
                    return Ok(Value::Null);
                }
            }
            crate::util::log(&format!("[direct] 对账 seq={seq} cmd={cmd} gen={gen}"));
            Some(mpv::suppress_texture_actions_guard())
        } else { None };
        match cmd.as_str() {
            "ui_log" => {
                // 前端关键操作落日志（0.6.4 暂停逐环定位）：只记短文本
                let msg = value.as_str().unwrap_or("");
                crate::util::log(&format!("[ui] {}", &msg.chars().take(200).collect::<String>()));
            }
            // 暂停/恢复/toggle/seek（0.6.6 状态机）：命令只记意图并
            // 发 mpv，paused/position 快照等 mpv property-change 回来
            // 才改（单一事实源）；上报由状态机节流+trailing 补报，
            // 在 mpv.rs 的 PauseChanged 处触发（含 input.conf 按键）。
            "pause" | "resume" | "toggle" => {
                crate::util::log(&format!("[pause] 收到 {cmd} 命令"));
                let Some(gen) = mpv::current_generation(&st) else {
                    return Err("播放器未运行".to_string());
                };
                let target = if cmd == "toggle" {
                    let t = {
                        let mut p = st.player.lock().unwrap();
                        let t = p.machine.toggle_intent(gen, crate::playstate::now_ms());
                        p.sync_snapshot();
                        t
                    };
                    match t {
                        Some(t) => t,
                        None => {
                            crate::util::log("[pause] toggle 被状态机拒绝（终态）");
                            return Ok(Value::Null);
                        }
                    }
                } else {
                    let t = cmd == "pause";
                    let out = mpv::apply_event(
                        &st, gen, crate::playstate::Event::PauseIntent(t));
                    if out.rejected {
                        crate::util::log("[pause] 意图被状态机拒绝（终态）");
                        return Ok(Value::Null);
                    }
                    t
                };
                crate::util::log(&format!("[pause] {cmd} -> mpv set pause={target}"));
                mpv::set_property(&st, "pause", json!(target))?;
                crate::util::log(&format!("[pause] mpv pause={target} 已发送"));
            }
            "seek_to" | "seek_by" => {
                let Some(gen) = mpv::current_generation(&st) else {
                    return Err("播放器未运行".to_string());
                };
                let v = value_f64(&value).ok_or("seek 需要秒数")?;
                let target = if cmd == "seek_to" {
                    v
                } else {
                    { let m = &st.player.lock().unwrap().machine; m.seek_target.unwrap_or(m.position_sec) + v }
                };
                // SeekIntent 内含钳制/loading 排队/seeking 相位；
                // action=SeekTo 时 apply_event 已落地发 mpv
                let out = mpv::apply_event(
                    &st, gen, crate::playstate::Event::SeekIntent(target));
                if out.rejected {
                    crate::util::log("[seek] 意图被状态机拒绝（终态）");
                    return Ok(Value::Null);
                }
                crate::util::log(&format!("[seek] {cmd} -> target={target:.1}s"));
                // seek 后位置要变：记 pending，节流到期带新位置补报
                st.player.lock().unwrap().machine.request_report_deferred();
            }
            "volume" => {
                let vol = value_f64(&value).ok_or("volume 需要 0-100")?.clamp(0.0, 100.0);
                mpv::set_property(&st, "volume", json!(vol))?;
                if direct_applied {
                    // 直达已执行、动作被抑制：快照同步靠这里，不等轮询
                    let mut p = st.player.lock().unwrap();
                    p.state.volume = vol;
                    p.machine.bump_seq();
                    p.sync_snapshot();
                }
            }
            "speed" => {
                let speed = value_f64(&value).ok_or("speed 需要倍速数值")?.clamp(0.25, 4.0);
                mpv::set_property(&st, "speed", json!(speed))?;
                if direct_applied {
                    let mut p = st.player.lock().unwrap();
                    p.state.speed = speed;
                    p.machine.bump_seq();
                    p.sync_snapshot();
                }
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
                let _danmu_lock = st.player.lock().unwrap().danmu_lock.clone();
                let _danmu_guard = _danmu_lock.lock().unwrap();
                // 双字幕副轨：mpv secondary-sid，-1 关。0.6.17 仲裁：
                // 弹幕与副字幕共用 secondary-sid 唯一槽位，弹幕开着时
                // 选择只记 desired_secondary 不下发（否则播放开始 900ms
                // 后的轨道重下发会把弹幕冲掉，或选副字幕把弹幕顶掉），
                // 关弹幕时 danmu_clear 自动恢复。
                let index = value_i64(&value)
                    .ok_or("secondary_subtitle_track 需要轨道 index（-1=关）")?;
                let danmu_on = {
                    let mut p = st.player.lock().unwrap();
                    p.desired_secondary = index;
                    p.danmu_wanted
                };
                if danmu_on {
                    crate::util::log(&format!(
                        "[danmu] 副字幕选择 index={index} 已记录，弹幕占用副字幕槽位，关弹幕后恢复"
                    ));
                } else if index < 0 {
                    mpv::set_property(&st, "secondary-sid", json!("no"))?;
                } else {
                    mpv::set_property(&st, "secondary-sid", json!(index))?;
                }
            }
            "danmu_ass" => {
                let _danmu_lock = st.player.lock().unwrap().danmu_lock.clone();
                let _danmu_guard = _danmu_lock.lock().unwrap();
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
                let old_track = {
                    let mut p = st.player.lock().unwrap();
                    p.danmu_wanted = true;
                    p.danmu_track_id.take()
                };
                // 重注入（改设置/换源/开关）先摘旧轨：同名外挂轨叠加时
                // track-list 认领会命中旧轨，改了字号/速度也不生效。
                if let Some(id) = old_track {
                    let _ = mpv::send_command(&st, json!(["sub-remove", id]));
                }
                mpv::send_command(&st, json!(["sub-add", path.to_string_lossy(), "auto", "yiemby-danmu"]))?;
                crate::util::log(&format!("[danmu] ASS 已注入 {} 字节", ass.len()));
            }
            "danmu_clear" => {
                let _danmu_lock = st.player.lock().unwrap().danmu_lock.clone();
                let _danmu_guard = _danmu_lock.lock().unwrap();
                let (track_id, desired) = {
                    let mut p = st.player.lock().unwrap();
                    p.danmu_wanted = false;
                    (p.danmu_track_id.take(), p.desired_secondary)
                };
                // 关弹幕恢复用户选的副字幕（0.6.17 仲裁的另一半）：
                // 先把槽位还给副字幕再摘弹幕轨，避免闪断/摘掉正在用的轨。
                if desired < 0 {
                    let _ = mpv::set_property(&st, "secondary-sid", json!("no"));
                } else {
                    let _ = mpv::set_property(&st, "secondary-sid", json!(desired));
                    crate::util::log(&format!("[danmu] 已关弹幕，恢复副字幕 index={desired}"));
                }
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
        // 纹理模式：动作队列带回主进程执行；wid 队列恒空回 null
        let actions = mpv::drain_texture_actions(&st);
        if actions.is_empty() { Ok(Value::Null) }
        else { Ok(json!({ "__texture_actions": actions })) }
    })
    .await
}

/// 纹理事件入口（主进程转发 libmpv 属性/事件）：喂状态机，
/// 返回待执行动作。仅主进程调用，渲染层不发此命令。
#[tauri::command]
pub async fn texture_event(
    app: AppHandle,
    state: State<'_, AppState>,
    args: Value,
) -> Result<Value, String> {
    let st = state.inner().clone();
    blocking(move || mpv::texture_event(&app, &st, &args)).await
}

/// 纹理初始化失败回退 wid（主进程调用）：同会话同候选链改走
/// mpv --wid 子窗口，位置保当前进度。成功回 {engine:"wid"}，
/// 失败回中文错误（禁静默）。上报不重复（会话已 report_playing）。
#[tauri::command]
pub async fn texture_fallback(
    app: AppHandle,
    window: WebviewWindow,
    state: State<'_, AppState>,
    generation: i64,
    reason: String,
) -> Result<Value, String> {
    let st = state.inner().clone();
    #[cfg(windows)]
    let main_hwnd: isize = window.hwnd().map(|h| h.0 as isize).unwrap_or(0);
    #[cfg(not(windows))]
    let main_hwnd: isize = { let _ = &window; 0 };
    blocking(move || {
        let (mut session, snap, pos) = {
            let mut player = st.player.lock().unwrap();
            let Some(session) = player.session.clone() else {
                return Err("纹理回退失败：当前没有播放会话".to_string());
            };
            if session.generation != generation as u64 || player.engine != "texture" {
                return Err("纹理回退失败：会话已变化".to_string());
            }
            let Some(snap) = player.texture_req.clone() else {
                return Err("纹理回退失败：缺少播放计划".to_string());
            };
            let pos = player.machine.position_sec.max(player.stream_start_sec);
            player.pending_texture_actions.clear();
            (session, snap, pos)
        };
        crate::util::log(&format!(
            "[texture] 初始化/运行失败回退 wid gen={generation} pos={pos:.1}s 原因={}",
            crate::util::truncate(&crate::util::redact_text(&reason), 300),
        ));
        session.engine = "wid".to_string();
        session.intentional_stop = false;
        let epoch = mpv::begin_play(&st);
        let outcome = mpv::start(&app, &st, session, mpv::PlayRequest {
            candidates: snap.candidates,
            title: snap.title,
            start_sec: pos,
            cache_mb: snap.cache_mb,
            glsl_shaders_arg: snap.glsl_shaders_arg,
            anime4k_mode: snap.anime4k_mode,
            video_width: snap.video_width,
            vo_override: snap.vo_override,
            hwdec_override: snap.hwdec_override,
            main_hwnd,
        }, epoch)?;
        Ok(json!({ "engine": "wid", "notice": outcome.notice }))
    }).await
}

/// 截图当前画面到 cache_dir/screenshots/yiemby-{timestamp}.png，
/// 返回文件路径字符串。mpv 未播放时给人话错误。
/// screenshot-to-file 是异步落盘，发命令后短暂轮询文件出现再返回，
/// 免得前端拿到路径时文件还没写好。
#[tauri::command]
pub async fn player_screenshot(state: State<'_, AppState>) -> Result<Value, String> {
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
        // 纹理模式：动作交主进程执行并等文件，Rust 不阻塞等（会死锁）
        if mpv::current_engine(&st) == "texture" {
            mpv::send_command(&st, json!(["screenshot-to-file", path_str.clone(), "subtitles"]))?;
            let actions = mpv::drain_texture_actions(&st);
            return Ok(json!({ "__texture_actions": actions, "path": path_str }));
        }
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
                        return Ok(Value::String(path_str));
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
    if mpv::current_engine(&st) == "texture" {
        return Ok(()); // 纹理模式未加载 thumbfast，时轴预览走 Trickplay/时间气泡
    }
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
        // 保留播放缓存关：停播后清理 mpv 缓存目录（0.5.10 接通，原为摆设）。
        // 0.6.21 清理挪后台：删大缓存目录可耗时数秒，不能拖住
        // stop 返回（前端关闭等它，黑层多盖一会儿）。
        let keep = st.config.lock().unwrap().settings.play_cache_keep;
        if !keep {
            let st_bg = st.clone();
            std::thread::spawn(move || {
                let st = st_bg;
            if let Some((_, dir)) = cache_dirs(&st).into_iter().find(|(n, _)| *n == "play") {
                if ensure_safe_cache_dir(&dir).is_err() {
                    crate::util::log("[cache] 播放缓存目录不安全，跳过停播清理");
                } else {
                let _ = std::fs::remove_dir_all(&dir);
                let _ = std::fs::create_dir_all(&dir);
                crate::util::log("[cache] 停播后已清理播放缓存（保留开关关）");
                }
            }
            });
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
// 原生标题栏颜色：DWM caption color 跟随背景，
// 唯一浅色 L 冷灰 #eef1f5 / 播放页影院黑 #000000，必须显式设色。
// ---------------------------------------------------------------------------

/// mode -> (caption COLORREF, text COLORREF)，COLORREF = 0x00BBGGRR。
pub fn caption_colors(mode: &str) -> (u32, u32) {
    match mode {
        "player" => (0x0000_0000, 0x00f2_f2f2), // 纯黑 / 近白字
        _ => (0x00f5_f1_ee, 0x0027_1811),        // #eef1f5 / 墨字 #111827
    }
}

pub fn apply_caption_color(window: &WebviewWindow, mode: &str) {
    let theme = if mode == "player" { tauri::Theme::Dark } else { tauri::Theme::Light };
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

/// 前端进出播放页时同步标题栏颜色（light|player）。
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
    // 标题栏恒浅色冷灰；失败不拦保存，下次启动 lib.rs 再 set 一次。
    apply_caption_color(&window, "light");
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

#[derive(Serialize)]
pub struct DucklogWatchedDto {
    pub tmdb_id: i64,
    /// [[season, episode], ...] 已排序
    pub watched: Vec<(i64, i64)>,
    pub watched_count: usize,
    pub last_season: Option<i64>,
    pub last_episode: Option<i64>,
}

/// DuckLog 已看记录（0.6.19 续播校准源）：只读。
/// 未登录/无记录/拉取失败返回 None，前端静默用 Emby 进度；
/// 永不回写 Emby 服务端进度。
#[tauri::command]
pub async fn get_ducklog_watched(
    state: State<'_, AppState>,
    tmdb_id: i64,
    item_id: Option<String>,
) -> Result<Option<DucklogWatchedDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        // 单集详情的 tmdb_id 是单集自身编号，必须解析成剧集 TMDB；
        // 解析失败退回传入值（剧集详情传的就是剧集 TMDB）。
        let tmdb_id = match item_id.filter(|x| !x.trim().is_empty()) {
            Some(id) => active_client(&st)
                .ok()
                .and_then(|c| c.favorite_identity(&id).ok())
                .and_then(|(_, t)| t)
                .unwrap_or(tmdb_id),
            None => tmdb_id,
        };
        let Some(watched) = ducklog::watched_for_show(&st.config, &st.config_path, tmdb_id)
        else {
            return Ok(None);
        };
        if watched.is_empty() {
            return Ok(None);
        }
        let (last_season, last_episode) = watched
            .last()
            .map(|(s, e)| (Some(*s), Some(*e)))
            .unwrap_or((None, None));
        Ok(Some(DucklogWatchedDto {
            tmdb_id,
            watched_count: watched.len(),
            watched,
            last_season,
            last_episode,
        }))
    })
    .await
}

#[derive(Serialize)]
pub struct ResumeCalibrationDto {
    pub item_id: String,
    /// 条目所属服务器（聚合列表同 id 跨服不串）；旧调用不带为 None
    pub server_id: Option<String>,
    /// DuckLog 已看到的最后一集（季/集）
    pub watched_season: i64,
    pub watched_episode: i64,
    /// 按 DuckLog 应续播的下一集（已看集之后紧邻的未看集号，
    /// 跨季时为下一季第 1 集的推测由前端详情页按实际季表定位，
    /// 这里只给同季下一集；本季已看完时 next_episode=None）
    pub next_season: Option<i64>,
    pub next_episode: Option<i64>,
    /// DuckLog 明显领先于该继续观看条目（已看集 >= 当前集）
    pub ahead: bool,
}

/// DuckLog 校准纯判定：已看集达到/超过当前续播集才算领先；
/// Emby 更靠前不回退、不提示。下一集为同季紧邻未看集号
/// （跨季集表无法确认时由详情页按实际季表定位）。
/// 返回 (watched_season, watched_episode, next)。
pub fn calibration_for(
    watched: &[(i64, i64)],
    season: i64,
    episode: i64,
) -> Option<(i64, i64, Option<(i64, i64)>)> {
    let &(ws, we) = watched.last()?;
    if (ws, we) < (season, episode) {
        return None;
    }
    let watched_set: std::collections::HashSet<(i64, i64)> = watched.iter().copied().collect();
    let mut next = None;
    let mut probe = we + 1;
    while probe <= we + 200 {
        if !watched_set.contains(&(ws, probe)) {
            next = Some((ws, probe));
            break;
        }
        probe += 1;
    }
    Some((ws, we, next))
}

/// 继续观看校准（0.6.19，beta.4 聚合扩展）：入参为继续观看条目
/// [{id, server_id, series_id, season_number, episode_number}]（单集），
/// 按条目所属服务器解析剧集 TMDB 后对照 DuckLog 已看，
/// 只回不一致/领先的条目。未登录/无记录/解析失败一律回空表，
/// 静默用 Emby，不阻塞列表；永不回写 Emby 进度。
#[tauri::command]
pub async fn calibrate_resume(
    state: State<'_, AppState>,
    items: Vec<Value>,
) -> Result<Vec<ResumeCalibrationDto>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let Some(watched_map) = ducklog::watched_shows(&st.config, &st.config_path) else {
            return Ok(Vec::new());
        };
        if watched_map.is_empty() || items.is_empty() {
            return Ok(Vec::new());
        }
        let servers = { st.config.lock().unwrap().servers.clone() };
        let active_id = { st.config.lock().unwrap().active_server_id.clone() };
        // distinct (server_id, series_id) -> tmdb；server_id 缺失/未知退当前服
        let mut series_tmdb: std::collections::HashMap<(Option<String>, String), Option<i64>> =
            Default::default();
        for it in items.iter().take(200) {
            if let Some(sid) = gv(it, "series_id") {
                series_tmdb.entry((gv(it, "server_id"), sid)).or_insert(None);
            }
        }
        let keys: Vec<_> = series_tmdb.keys().cloned().collect();
        let mut handles = Vec::new();
        for (server_id, sid) in keys {
            let server = servers
                .iter()
                .find(|sv| Some(&sv.id) == server_id.as_ref())
                .or_else(|| servers.iter().find(|sv| Some(&sv.id) == active_id.as_ref()))
                .cloned();
            let Some(server) = server else { continue };
            let device_id = st.device_id();
            handles.push(std::thread::spawn(move || {
                let client = EmbyClient::from_server(&server, &device_id);
                let tmdb = client.favorite_identity(&sid).ok().and_then(|(_, t)| t);
                ((server_id, sid), tmdb)
            }));
        }
        for h in handles {
            if let Ok((key, tmdb)) = h.join() {
                series_tmdb.insert(key, tmdb);
            }
        }
        let mut out = Vec::new();
        for it in items.iter().take(200) {
            let (Some(item_id), Some(sid)) = (gv(it, "id"), gv(it, "series_id")) else {
                continue;
            };
            let server_id = gv(it, "server_id");
            let season = it.get("season_number").and_then(|x| x.as_i64());
            let episode = it.get("episode_number").and_then(|x| x.as_i64());
            let (Some(season), Some(episode)) = (season, episode) else {
                continue;
            };
            let Some(Some(tmdb)) = series_tmdb.get(&(server_id.clone(), sid)) else {
                continue;
            };
            let Some(watched) = watched_map.get(tmdb) else {
                continue;
            };
            let Some((ws, we, next)) = calibration_for(watched, season, episode) else {
                continue;
            };
            out.push(ResumeCalibrationDto {
                item_id,
                server_id,
                watched_season: ws,
                watched_episode: we,
                next_season: next.map(|(s, _)| s),
                next_episode: next.map(|(_, e)| e),
                ahead: true,
            });
        }
        if !out.is_empty() {
            util::log(&format!("[ducklog] 继续观看校准 {} 条领先", out.len()));
        }
        Ok(out)
    })
    .await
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
    ducklog::clear_watched_cache();
    state.save_config();
    Ok(())
}

// ---------------------------------------------------------------------------
// 弹幕（0.6.7 Batch2 候选版）：弹弹play 兼容 API，内置默认地址不写明
// （设置留空=内置、填了=自定义；UI/README/日志均无明文）。
// 候选匹配逻辑在 crate::danmaku（借 dd-danmaku/uosc_danmaku 流程思路
// Rust 重写）：规范化/别名/季集解析/评分/错源识别/去重。
// 网络独立于图片代理：独立超时（搜索 9s 不重试、评论 15s 重试一次）、
// 变体并发上限 3、候选/评论内存缓存（TTL+容量上限）。
// danmu_enabled 开关由前端决定调不调命令；关时播放路径零弹幕请求。
// ---------------------------------------------------------------------------

pub use crate::danmaku::DanmuMatch;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DanmuComment {
    pub time_sec: f64,
    pub text: String,
    pub color: i64,
    pub mode: i64,
}

fn danmu_base_url(st: &AppState) -> Result<String, String> {
    let raw = st.config.lock().unwrap().settings.danmu_api_url.clone();
    let base = crate::config::normalize_danmu_api_url(&raw);
    let lower = base.to_ascii_lowercase();
    if !lower.starts_with("http://") && !lower.starts_with("https://") {
        util::log("[danmu] 自定义接口地址 scheme 不合法");
        return Err("弹幕接口地址不正确（需以 http:// 或 https:// 开头），请在设置里检查".to_string());
    }
    Ok(base)
}

/// 日志只记动作/状态/耗时，绝不记接口地址（内置或自定义都不进日志）。
fn danmu_get_json(url: &str, action: &str, timeout_secs: u64, retry: bool) -> Result<Value, String> {
    match danmu_get_json_once(url, action, timeout_secs) {
        Ok(v) => Ok(v),
        Err(e) if retry => {
            util::log(&format!("[danmu] {action} 首次失败，重试一次"));
            danmu_get_json_once(url, action, timeout_secs).map_err(|_| e)
        }
        Err(e) => Err(e),
    }
}
fn danmu_get_json_once(url: &str, action: &str, timeout_secs: u64) -> Result<Value, String> {
    let agent = crate::util::with_current_proxy(
        ureq::AgentBuilder::new()
            .timeout(std::time::Duration::from_secs(timeout_secs))
            .timeout_connect(std::time::Duration::from_secs(6))
            .timeout_read(std::time::Duration::from_secs(timeout_secs)),
    )
    .build();
    let started = std::time::Instant::now();
    let result = agent
        .get(url)
        .set("Accept", "application/json")
        .set("User-Agent", &format!("YiEmby/{}", env!("CARGO_PKG_VERSION")))
        .call();
    let ms = started.elapsed().as_millis();
    match result {
        Ok(resp) => {
            let status = resp.status();
            match resp.into_json::<Value>() {
                Ok(v) => {
                    util::log(&format!("[danmu] {action} HTTP {status} {ms}ms"));
                    Ok(v)
                }
                Err(_) => {
                    util::log(&format!("[danmu] {action} HTTP {status} {ms}ms JSON 解析失败"));
                    Err(format!("{action}失败：弹幕服务响应异常，请稍后重试"))
                }
            }
        }
        Err(ureq::Error::Status(code, _)) => {
            util::log(&format!("[danmu] {action} HTTP {code} {ms}ms"));
            Err(format!("{action}失败：弹幕服务返回 HTTP {code}"))
        }
        Err(ureq::Error::Transport(t)) => {
            util::log(&format!("[danmu] {action} 传输失败 {ms}ms"));
            let detail = t.to_string().to_ascii_lowercase();
            if detail.contains("timed out") || detail.contains("timeout") {
                Err(format!("{action}失败：请求弹幕服务超时，请检查网络或设置里的弹幕接口"))
            } else {
                Err(format!("{action}失败：无法连接弹幕服务，请检查网络或设置里的弹幕接口"))
            }
        }
    }
}

// ---- 候选/评论缓存（独立于图片代理，TTL+容量上限，键为哈希不落地址）----
struct CacheEntry<T> {
    value: T,
    expires: std::time::Instant,
    inserted: std::time::Instant,
}
fn cache_get<T: Clone>(
    cache: &std::sync::Mutex<std::collections::HashMap<u64, CacheEntry<T>>>,
    key: u64,
) -> Option<T> {
    let mut map = cache.lock().unwrap();
    match map.get(&key) {
        Some(e) if e.expires > std::time::Instant::now() => Some(e.value.clone()),
        Some(_) => {
            map.remove(&key);
            None
        }
        None => None,
    }
}
fn cache_put<T>(
    cache: &std::sync::Mutex<std::collections::HashMap<u64, CacheEntry<T>>>,
    key: u64,
    value: T,
    ttl: std::time::Duration,
    cap: usize,
) {
    let mut map = cache.lock().unwrap();
    let now = std::time::Instant::now();
    map.retain(|_, e| e.expires > now);
    while map.len() >= cap {
        if let Some(oldest) = map.iter().min_by_key(|(_, e)| e.inserted).map(|(k, _)| *k) {
            map.remove(&oldest);
        } else {
            break;
        }
    }
    map.insert(key, CacheEntry { value, expires: now + ttl, inserted: now });
}
fn hash_key(parts: &[&str]) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
    }
    h.finish()
}
fn candidate_cache() -> &'static std::sync::Mutex<std::collections::HashMap<u64, CacheEntry<Vec<DanmuMatch>>>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, CacheEntry<Vec<DanmuMatch>>>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}
fn comment_cache() -> &'static std::sync::Mutex<std::collections::HashMap<u64, CacheEntry<Vec<DanmuComment>>>> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<u64, CacheEntry<Vec<DanmuComment>>>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// 多变体并发搜索（上限 3 线程）+ 合并评分。首轮带集号参数，
/// 无候选时换口径兜底（去集号 / 电影带 episode=1）。
fn search_candidates(base: &str, title: &str, episode: Option<i64>) -> Result<Vec<DanmuMatch>, String> {
    let mut variants = crate::danmaku::query_variants(title); variants.truncate(6);
    if variants.is_empty() {
        return Ok(Vec::new());
    }
    let fetch = |variant: &str, ep: Option<i64>| -> Result<Value, String> {
        let mut url = format!("{base}/api/v2/search/episodes?anime={}", emby::url_encode(variant));
        if let Some(n) = ep {
            url.push_str(&format!("&episode={n}"));
        }
        danmu_get_json(&url, "搜索弹幕", 9, false)
    };
    let run_round = |ep: Option<i64>| -> (Vec<Value>, Option<String>) {
        let mut resps = Vec::new();
        let mut last_err = None;
        let started = std::time::Instant::now();
        for chunk in variants.chunks(3) {
            if started.elapsed() > std::time::Duration::from_secs(10) { break; }
            let handles: Vec<_> = chunk
                .iter()
                .map(|v| {
                    let v = v.clone();
                    let base = base.to_string();
                    std::thread::spawn(move || {
                        let mut url = format!("{base}/api/v2/search/episodes?anime={}", emby::url_encode(&v));
                        if let Some(n) = ep {
                            url.push_str(&format!("&episode={n}"));
                        }
                        danmu_get_json(&url, "搜索弹幕", 9, false)
                    })
                })
                .collect();
            for h in handles {
                match h.join() {
                    Ok(Ok(resp)) => resps.push(resp),
                    Ok(Err(e)) => last_err = Some(e),
                    Err(_) => last_err = Some("搜索弹幕失败：后台线程异常".to_string()),
                }
            }
        }
        (resps, last_err)
    };
    let (resps, err) = run_round(episode);
    let mut out = crate::danmaku::pick_candidates(&resps, title, episode);
    if out.is_empty() {
        // 换集号口径兜底（绝对集号 vs 季内集号 / 电影单集）
        let fallback_ep = match episode {
            Some(_) => None,
            None => Some(1),
        };
        if let Ok(resp) = fetch(&variants[0], fallback_ep) {
            out = crate::danmaku::pick_candidates(&[resp], title, episode);
        }
    }
    if out.is_empty() {
        if resps.is_empty() {
            if let Some(e) = err {
                return Err(e);
            }
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn danmu_match_candidates(
    state: State<'_, AppState>,
    title: String,
    episode: Option<i64>,
    force: Option<bool>,
) -> Result<Vec<DanmuMatch>, String> {
    let st = state.inner().clone();
    blocking(move || {
        let title = title.trim().to_string();
        if title.is_empty() {
            return Ok(Vec::new());
        }
        let base = danmu_base_url(&st)?;
        let episode = episode.filter(|n| *n > 0);
        let key = hash_key(&[&base, &crate::danmaku::normalize_key(&title), &episode.map(|n| n.to_string()).unwrap_or_default()]);
        if force != Some(true) {
            if let Some(hit) = cache_get(candidate_cache(), key) {
                util::log(&format!("[danmu] 候选缓存命中 {} 个 title={title:?} episode={episode:?}", hit.len()));
                return Ok(hit);
            }
        }
        let out = search_candidates(&base, &title, episode)?;
        let ttl = if out.is_empty() {
            std::time::Duration::from_secs(300)
        } else {
            std::time::Duration::from_secs(1800)
        };
        cache_put(candidate_cache(), key, out.clone(), ttl, 128);
        util::log(&format!(
            "[danmu] 候选 {} 个 title={title:?} episode={episode:?} 首选分={}",
            out.len(),
            out.first().map(|m| m.score.to_string()).unwrap_or_else(|| "-".into())
        ));
        Ok(out)
    })
    .await
}

#[tauri::command]
pub async fn danmu_match(
    state: State<'_, AppState>,
    title: String,
    episode: Option<i64>,
) -> Result<Option<DanmuMatch>, String> {
    let list = danmu_match_candidates(state, title, episode, None).await?;
    Ok(list.into_iter().next())
}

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
    Some(DanmuComment { time_sec, text, color, mode })
}

/// 解析评论响应：坏条目跳过、按时间升序、关联源重复去重
/// （同文本 1.5 秒桶内只留一条，防 ASS 堆墙）。
fn parse_danmu_comments(resp: &Value) -> Vec<DanmuComment> {
    let mut out: Vec<DanmuComment> = resp
        .get("comments")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| parse_danmu_comment(item.get("p")?.as_str()?, item.get("m")?.as_str()?))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.time_sec.partial_cmp(&b.time_sec).unwrap_or(std::cmp::Ordering::Equal));
    let mut last_seen: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
    out.retain(|c| {
        let key = crate::danmaku::normalize_key(&c.text);
        match last_seen.get(&key) {
            Some(t) if c.time_sec - t < 1.5 => false,
            _ => {
                last_seen.insert(key, c.time_sec);
                true
            }
        }
    });
    out
}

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
        let key = hash_key(&[&base, &episode_id.to_string()]);
        if let Some(hit) = cache_get(comment_cache(), key) {
            util::log(&format!("[danmu] 评论缓存命中 episode_id={episode_id} {} 条", hit.len()));
            return Ok(hit);
        }
        let url = format!("{base}/api/v2/comment/{episode_id}?withRelated=true");
        let resp = danmu_get_json(&url, "加载弹幕", 15, true)?;
        let comments = parse_danmu_comments(&resp);
        util::log(&format!("[danmu] episode_id={episode_id} 弹幕 {} 条（去重后）", comments.len()));
        // 空结果短缓存（60s）防连环换源反复打同一空源，又不挡源站补数据太久
        let ttl = if comments.is_empty() {
            std::time::Duration::from_secs(60)
        } else {
            std::time::Duration::from_secs(1800)
        };
        if comments.len() <= 30_000 {
            cache_put(comment_cache(), key, comments.clone(), ttl, 16);
        }
        Ok(comments)
    })
    .await
}

#[cfg(test)]
mod calibration_tests {
    use super::calibration_for;

    #[test]
    fn ducklog_ahead_annotates_next_episode() {
        let watched: Vec<(i64, i64)> = (1..=20).map(|e| (1, e)).collect();
        assert_eq!(calibration_for(&watched, 1, 18), Some((1, 20, Some((1, 21)))));
    }

    #[test]
    fn emby_ahead_never_rolls_back() {
        let watched: Vec<(i64, i64)> = (1..=10).map(|e| (1, e)).collect();
        assert_eq!(calibration_for(&watched, 1, 18), None);
        assert_eq!(calibration_for(&[], 1, 18), None);
    }

    #[test]
    fn watched_hole_next_is_first_unwatched_after_last() {
        // 已看到 S01E20 但 E21 也有记录（空洞在前不倒退找）
        let mut watched: Vec<(i64, i64)> = (1..=20).map(|e| (1, e)).collect();
        watched.push((1, 22));
        assert_eq!(calibration_for(&watched, 1, 18), Some((1, 22, Some((1, 23)))));
    }
}

mod danmu_tests {
    use super::*;
    fn title_match_score(q: &str, c: &str) -> f64 {
        crate::danmaku::title_score(&crate::danmaku::parse_title(q), &crate::danmaku::parse_title(c)).0
    }
    fn episode_number_from_title(t: &str) -> Option<i64> {
        crate::danmaku::episode_number_from_title(t)
    }
    fn pick_danmu_match(resp: &Value, title: &str, episode: Option<i64>) -> Option<DanmuMatch> {
        crate::danmaku::pick_candidates(std::slice::from_ref(resp), title, episode).into_iter().next()
    }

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
        // 关联源重复：同文本近时间只留一条
        let dup = json!({"comments": [
            {"p": "10.0,1,16777215,a", "m": "前方高能"},
            {"p": "10.5,1,16777215,b", "m": "前方高能！"},
            {"p": "30.0,1,16777215,c", "m": "前方高能"}
        ]});
        assert_eq!(parse_danmu_comments(&dup).len(), 2);
    }

    #[test]
    fn title_score_ordering() {
        assert_eq!(title_match_score("葬送的芙莉莲", "葬送的芙莉莲"), 100.0);
        // 标点/空格差异不影响相等
        assert_eq!(title_match_score("Re:从零开始", "Re 从零开始"), 100.0);
        // 季名后缀剥离后 core 相等（季差异在候选总分里另算）
        assert_eq!(title_match_score("葬送的芙莉莲", "葬送的芙莉莲 第二季"), 100.0);
        let contains = title_match_score("芙莉莲", "葬送的芙莉莲");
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
        // 实测标题形态（2026-12-22 探活）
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
