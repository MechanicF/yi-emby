//! Emby API 客户端（ureq blocking；命令层用 spawn_blocking 包裹，避免堵 UI 线程）。
//!
//! 客户端身份用自己的名字（协议层 ASCII 名 "YiEmby"，显示名「壹Emby」），不冒充任何其他客户端。
//! 日志脱敏：不打印 token / 密码 / 完整带 api_key 的 URL（见 util::redact_url）。

use serde::Serialize;
use serde_json::{json, Value};
use std::time::Duration;

use crate::config::StoredServer;
use crate::util;

// 协议层客户端标识：会进 X-Emby-Authorization HTTP header，header 值不允许非 ASCII，
// 故用纯 ASCII "YiEmby"（产品显示名/窗口标题/安装包名仍是「壹Emby」）。
// 2026-12-22 真机 bug：曾用 "壹Emby" 导致登录 Bad Header。勿改回中文。
pub const CLIENT_NAME: &str = "YiEmby";
pub const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

// ---------------------------------------------------------------------------
// 地址规范化
// ---------------------------------------------------------------------------

/// 规范化用户填写的服务器地址为 API 基地址：
/// - 无 scheme 时：公网域名补 https://，局域网 IP/localhost/.local 补 http://
/// - 去尾斜杠、去首尾空白
/// - 保留反代路径（如 https://host/emby-proxy）
/// - 智能补 /emby：路径已以 /emby 结尾则不重复补，否则在路径后追加 /emby
///
/// 例：
/// - "192.168.1.10:8096"            -> "http://192.168.1.10:8096/emby"
/// - "https://emby.example.com/"    -> "https://emby.example.com/emby"
/// - "https://host/emby"            -> "https://host/emby"
/// - "https://host/proxy/emby/"     -> "https://host/proxy/emby"
/// - "https://host/my-emby"         -> "https://host/my-emby/emby"
/// 局域网主机判定：私有/回环 IP、localhost、.local、单段主机名（无点）
/// 默认 http（局域网 Emby 多为 http:8096，https 反而连不上）。
fn is_lan_host(raw: &str) -> bool {
    let host = raw.split('/').next().unwrap_or(raw);
    let host = host.rsplit('@').next().unwrap_or(host);
    let host = host.trim_start_matches('[');
    let host = host.split([':', ']']).next().unwrap_or(host).to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".local") || !host.contains('.') {
        return true;
    }
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        return ip.is_private() || ip.is_loopback() || ip.is_link_local();
    }
    host == "::1"
}

pub fn normalize_address(input: &str) -> Result<String, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("服务器地址不能为空".to_string());
    }
    let with_scheme = if raw.contains("://") {
        raw.to_string()
    } else if is_lan_host(raw) {
        format!("http://{raw}")
    } else {
        format!("https://{raw}")
    };
    // 拆 scheme 与其余部分
    let (scheme, rest) = with_scheme
        .split_once("://")
        .ok_or_else(|| "服务器地址格式不正确".to_string())?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return Err(format!("不支持的协议: {scheme}（只支持 http/https）"));
    }
    // rest = host[:port][/path]，去掉 query/fragment（地址里不该有）
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (host, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if host.trim().is_empty() {
        return Err("服务器地址缺少主机名".to_string());
    }
    let path = path.trim_end_matches('/');
    let full_path = if path == "/emby" || path.ends_with("/emby") {
        path.to_string()
    } else {
        format!("{path}/emby")
    };
    Ok(format!("{scheme}://{host}{full_path}"))
}

/// 把 Emby 返回的相对 URL（DirectStreamUrl / TranscodingUrl）拼成绝对 URL。
/// 登录探测候选地址：带 /emby 与不带两种（0.5.1）。
/// 有些服 API 在根路径（如 plusjp1.younoyes.com:443），强制补 /emby
/// 会 404 却被误报账号密码错误。顺序：规范化结果（带 /emby）优先，
/// 其次去掉尾部 /emby 的裸基址；用户显式填了其它路径则只试该路径与
/// 其 /emby 变体。
pub fn address_candidates(input: &str) -> Result<Vec<String>, String> {
    let normalized = normalize_address(input)?;
    let bare = normalized
        .strip_suffix("/emby")
        .map(|b| b.to_string())
        .unwrap_or_else(|| normalized.clone());
    let mut out = vec![normalized];
    if bare != out[0] {
        out.push(bare);
    }
    // 用户没填协议时再兜底另一协议（https 优先失败后试 http，反之亦然）
    // DS P1：公网禁止 https->http 自动降级（token 明文），仅局域网兜底另一协议
    if !input.trim().contains("://") && is_lan_host(input.trim()) {
        let alt: Vec<String> = out.iter().map(|u| {
            if let Some(r) = u.strip_prefix("https://") { format!("http://{r}") }
            else if let Some(r) = u.strip_prefix("http://") { format!("https://{r}") }
            else { u.clone() }
        }).collect();
        for u in alt { if !out.contains(&u) { out.push(u); } }
    }
    Ok(out)
}

/// Emby 返回的相对路径通常形如 "/Videos/{id}/stream?..."（相对 /emby 根），
/// 也可能已带 "/emby/..." 前缀；两种都处理，避免拼出双份 /emby。
pub fn join_server_url(base: &str, rel: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_string();
    }
    let rel = if rel.starts_with('/') {
        rel.to_string()
    } else {
        format!("/{rel}")
    };
    // base 形如 https://host[/prefix]/emby，origin = https://host
    let origin_end = base
        .find("://")
        .and_then(|i| base[i + 3..].find('/').map(|j| i + 3 + j))
        .unwrap_or(base.len());
    let origin = &base[..origin_end];
    let base_path = &base[origin_end..]; // 如 /emby 或 /proxy/emby
    if rel == base_path || rel.starts_with(&format!("{base_path}/")) {
        format!("{origin}{rel}")
    } else {
        format!("{base}{rel}")
    }
}

// ---------------------------------------------------------------------------
// 数据形状（契约）
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct ServerDto {
    pub id: String,
    /// 兼容旧前端的显示名（已按自定义 > ServerName > 主机名解析，永不为 URL）
    pub name: String,
    /// 用户自定义显示名；None 表示未设置
    pub custom_name: Option<String>,
    /// 全站统一显示名（自定义 > ServerName > 主机名）
    pub display_name: String,
    /// Emby 服务器自报的名字（/System/Info 的 ServerName），取不到为 None
    pub server_name: Option<String>,
    pub address: String,
    pub username: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemDto {
    pub id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub poster_url: Option<String>,
    /// 统一封面（继续观看封面优先用）：单集=剧集海报（Series Primary），
    /// 其余=自身 Primary。poster_url 对单集仍是分集剧照，不混用。
    pub cover_url: Option<String>,
    pub backdrop_url: Option<String>,
    pub logo_url: Option<String>,
    pub rating: Option<f64>,
    pub runtime_min: Option<i64>,
    pub progress_pct: Option<f64>,
    pub resume_ticks: i64,
    pub series_name: Option<String>,
    pub series_id: Option<String>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub genres: Vec<String>,
    pub is_anime: bool,
    /// UserData.IsFavorite（无 UserData 时 false）
    pub is_favorite: bool,
    /// UserData.Played（无 UserData 时 false）
    pub played: bool,
    /// ChildCount：库内条目数 / 剧集季数 / 季集数（服务器不给时 None）
    pub child_count: Option<i64>,
    /// 剧集总集数：只认 EpisodeCount，或 RecursiveItemCount-SeasonCount；
    /// 只有 ChildCount（季数）时为 None，前端不显示，杜绝假「全 1 集」
    pub episode_count: Option<i64>,
    /// CriticRating（烂番茄等影评人评分，0-100）
    pub critic_rating: Option<f64>,
    /// OfficialRating（如 "PG-13" / "TV-MA"）
    pub official_rating: Option<String>,
    /// CollectionType（媒体库类型：movies/tvshows/...，普通条目为 None）
    pub collection_type: Option<String>,
    /// PremiereDate（ISO 日期时间字符串，前端自行格式化；Upcoming 靠它显示播出日）
    pub premiere_date: Option<String>,
    /// UserData.LastPlayedDate（聚合继续观看按最近播放排序）
    pub last_played_date: Option<String>,
    /// 聚合来源服务器（单服接口为 None）
    pub server_id: Option<String>,
    pub server_name: Option<String>,
}

/// EmbyClient::home 的聚合结果（命令层再映射成 HomeDto）。
/// warnings 只含核心三请求失败；favorites/upcoming 失败只记日志。
pub struct HomeData {
    pub views: Vec<ItemDto>,
    pub resume: Vec<ItemDto>,
    pub latest: Vec<ItemDto>,
    pub favorites: Vec<ItemDto>,
    pub upcoming: Vec<ItemDto>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CastDto {
    pub name: String,
    pub role: Option<String>,
    pub poster_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AudioTrackDto {
    pub index: i64,
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub channels: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SubtitleTrackDto {
    pub index: i64,
    pub language: Option<String>,
    pub title: Option<String>,
    pub codec: Option<String>,
    pub is_external: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaSourceDto {
    pub id: String,
    pub name: Option<String>,
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub hdr: Option<String>,
    pub audio_tracks: Vec<AudioTrackDto>,
    pub subtitle_tracks: Vec<SubtitleTrackDto>,
    /// 只取 Path（无则 Name）的文件名部分，绝不暴露完整服务器路径
    pub file_name: Option<String>,
    /// Size（字节）
    pub size_bytes: Option<i64>,
    /// Bitrate（媒体源整体码率；无则退到视频流 BitRate，单位 bps）
    pub bitrate: Option<i64>,
}

/// 章节（详情页章节条 / 播放页章节跳转共用）。
#[derive(Debug, Clone, Serialize)]
pub struct ChapterDto {
    pub name: Option<String>,
    /// StartPositionTicks 换算的秒数
    pub start_sec: f64,
    /// MarkerType 原样透传（"Chapter" / "IntroStart" / "CreditsStart" 等）
    pub marker_type: Option<String>,
    /// 仅章节带 ImageTag 时给（/Items/{id}/Images/Chapter/{index}）
    pub image_url: Option<String>,
}

/// 进度条缩略图（Trickplay）。
/// - kind="tiles"：Jellyfin 风格瓦片图，tile_url_template 含字面 {index}，
///   前端按 thumbnail_count / tile_width×tile_height 切图。
/// - kind="bif"：Emby BIF 入口，bif_url 指向 index.bif，前端 fetch 解析，
///   失败静默不显示（Rust 不预检，免得为不存在的大文件多一次往返）。
#[derive(Debug, Clone, Serialize)]
pub struct TrickplayDto {
    /// "tiles" | "bif"
    pub kind: String,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub tile_width: Option<i64>,
    pub tile_height: Option<i64>,
    pub thumbnail_count: Option<i64>,
    pub interval_ms: Option<i64>,
    /// 含字面 {index} 占位符的瓦片图 URL 模板（kind="tiles" 时有值）
    pub tile_url_template: Option<String>,
    /// index.bif URL（kind="bif" 时有值）
    pub bif_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DetailDto {
    #[serde(flatten)]
    pub item: ItemDto,
    /// 详情头图：单集优先剧集海报，不用分集剧照；无海报才退剧照/背景
    pub head_poster_url: Option<String>,
    pub cast: Vec<CastDto>,
    pub media_sources: Vec<MediaSourceDto>,
    pub chapters: Vec<ChapterDto>,
    pub trickplay: Option<TrickplayDto>,
}

/// 跨服同资源匹配的身份（前端详情已加载的字段；后端只查已添加服务器）。
#[derive(Debug, Clone, Default)]
pub struct VersionIdentity {
    pub name: String,
    pub series_name: Option<String>,
    pub item_type: String,
    pub year: Option<i64>,
    pub tmdb_id: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
}

/// 另一台服务器上的同一资源版本（详情页右侧列表一行）。
#[derive(Debug, Clone, Serialize)]
pub struct OtherVersionDto {
    pub server_id: String,
    pub server_name: String,
    pub item_id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub item_type: String,
    pub year: Option<i64>,
    /// "tmdb" 精确匹配 | "title" 标题+年份+类型匹配
    pub match_kind: String,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    pub resume_ticks: i64,
    pub progress_pct: Option<f64>,
    /// 该版本（剧集为当前集）是否已看完（0.6.17 切服同步用）
    pub played: bool,
    /// 切服进度同步的目标条目：剧集为当前季集那一集的 id，
    /// 电影/单集即 item_id；剧集找不到当前集时为 None（不乱写到剧集上）
    pub sync_item_id: Option<String>,
    /// 该版本媒体源概要（分辨率/HDR/编码/码率/体积/音轨字幕数都在里面）
    pub sources: Vec<MediaSourceDto>,
    /// 媒体源详情拉取失败（条目仍在，点进去看）
    pub source_error: bool,
}

// ---------------------------------------------------------------------------
// JSON 小助手
// ---------------------------------------------------------------------------

/// 取字段：先精确匹配，再大小写不敏感匹配（个别 Emby/反代会改字段大小写）。
fn get_ci<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    if let Some(x) = v.get(key) {
        return Some(x);
    }
    v.as_object()?
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, x)| x)
}

fn s(v: &Value, key: &str) -> Option<String> {
    get_ci(v, key)
        .and_then(|x| x.as_str())
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
}

fn i(v: &Value, key: &str) -> Option<i64> {
    get_ci(v, key).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
}

fn f(v: &Value, key: &str) -> Option<f64> {
    get_ci(v, key).and_then(|x| x.as_f64())
}

fn b(v: &Value, key: &str) -> bool {
    get_ci(v, key).and_then(|x| x.as_bool()).unwrap_or(false)
}

fn arr<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    get_ci(v, key)
        .and_then(|x| x.as_array())
        .map(|a| a.iter().collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Item 映射
// ---------------------------------------------------------------------------

/// is_anime 判断：genres 含 Animation/Anime，或所在库名含「动画」/anime。
pub fn detect_anime(genres: &[String], library_hint: Option<&str>) -> bool {
    let genre_hit = genres.iter().any(|g| {
        let g = g.to_ascii_lowercase();
        g == "animation" || g == "anime" || g.contains("动画")
    });
    if genre_hit {
        return true;
    }
    match library_hint {
        Some(name) => name.contains("动画") || name.to_ascii_lowercase().contains("anime"),
        None => false,
    }
}

pub struct ImageUrls {
    pub poster: Option<String>,
    pub cover: Option<String>,
    pub backdrop: Option<String>,
    pub logo: Option<String>,
}

impl EmbyClient {
    fn image_url(&self, item_id: &str, kind: &str, max_width: u32, tag: Option<&str>) -> String {
        let mut url = format!(
            "{}/Items/{}/Images/{}?maxWidth={}&quality=85&api_key={}",
            self.base, item_id, kind, max_width, self.token
        );
        if let Some(tag) = tag {
            url.push_str(&format!("&tag={tag}"));
        }
        crate::imgproxy::rewrite(&url)
    }

    fn images_for(&self, v: &Value, item_id: &str) -> ImageUrls {
        let tags = get_ci(v, "ImageTags").cloned().unwrap_or(Value::Null);
        let primary_tag = s(&tags, "Primary");
        let logo_tag = s(&tags, "Logo");
        let backdrop_tag = v
            .get("BackdropImageTags")
            .and_then(|x| x.as_array())
            .and_then(|a| a.first())
            .and_then(|x| x.as_str())
            .map(|x| x.to_string());

        // 海报：优先自身 Primary；剧集单集没有时退到 SeriesPrimaryImageTag
        let poster = if primary_tag.is_some() || s(v, "Type").as_deref() != Some("Episode") {
            Some(self.image_url(item_id, "Primary", 300, primary_tag.as_deref()))
        } else if let (Some(series_id), Some(tag)) = (s(v, "SeriesId"), s(v, "SeriesPrimaryImageTag"))
        {
            Some(self.image_url(&series_id, "Primary", 300, Some(&tag)))
        } else {
            Some(self.image_url(item_id, "Primary", 300, None))
        };
        // 背景：优先自身 Backdrop，退到 ParentBackdrop
        let backdrop = if let Some(tag) = &backdrop_tag {
            Some(self.image_url(item_id, "Backdrop", 1280, Some(tag)))
        } else if let (Some(parent_id), Some(tag)) = (
            s(v, "ParentBackdropItemId"),
            v.get("ParentBackdropImageTags")
                .and_then(|x| x.as_array())
                .and_then(|a| a.first())
                .and_then(|x| x.as_str())
                .map(|x| x.to_string()),
        ) {
            Some(self.image_url(&parent_id, "Backdrop", 1280, Some(&tag)))
        } else {
            None
        };
        let logo = logo_tag.map(|tag| self.image_url(item_id, "Logo", 640, Some(&tag)));
        // 统一封面：单集用剧集海报（无 tag 也试端点，同详情 head_poster
        // 先例，失败前端候选链退 backdrop/剧照）；无 SeriesId 退自身
        // Primary。非单集封面即自身 Primary（与 poster 同源）。
        let cover = if s(v, "Type").as_deref() == Some("Episode") {
            match s(v, "SeriesId") {
                Some(series_id) => Some(self.image_url(
                    &series_id,
                    "Primary",
                    300,
                    s(v, "SeriesPrimaryImageTag").as_deref(),
                )),
                None => poster.clone(),
            }
        } else {
            poster.clone()
        };
        ImageUrls {
            poster,
            cover,
            backdrop,
            logo,
        }
    }

    pub fn map_item(&self, v: &Value, library_hint: Option<&str>) -> ItemDto {
        let id = s(v, "Id").unwrap_or_default();
        let genres: Vec<String> = arr(v, "Genres")
            .iter()
            .filter_map(|g| g.as_str().map(|x| x.to_string()))
            .collect();
        let user_data = get_ci(v, "UserData").cloned().unwrap_or(Value::Null);
        let resume_ticks = i(&user_data, "PlaybackPositionTicks").unwrap_or(0);
        let runtime_ticks = i(v, "RunTimeTicks");
        let progress_pct = f(&user_data, "PlayedPercentage").or_else(|| {
            match (resume_ticks, runtime_ticks) {
                (pos, Some(total)) if pos > 0 && total > 0 => {
                    Some((pos as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
                }
                _ => None,
            }
        });
        let images = self.images_for(v, &id);
        ItemDto {
            id,
            name: s(v, "Name").unwrap_or_default(),
            item_type: s(v, "Type").unwrap_or_default(),
            year: i(v, "ProductionYear"),
            overview: s(v, "Overview"),
            poster_url: images.poster,
            cover_url: images.cover,
            backdrop_url: images.backdrop,
            logo_url: images.logo,
            rating: f(v, "CommunityRating"),
            runtime_min: runtime_ticks.map(|t| (t / 10_000_000 / 60).max(0)),
            progress_pct,
            resume_ticks,
            series_name: s(v, "SeriesName"),
            series_id: s(v, "SeriesId"),
            season_number: i(v, "ParentIndexNumber"),
            episode_number: i(v, "IndexNumber"),
            tmdb_id: get_ci(v, "ProviderIds")
                .and_then(|p| s(p, "Tmdb"))
                .and_then(|x| x.parse::<i64>().ok()),
            is_anime: detect_anime(&genres, library_hint),
            genres,
            is_favorite: b(&user_data, "IsFavorite"),
            played: b(&user_data, "Played"),
            child_count: i(v, "ChildCount"),
            episode_count: if s(v, "Type").as_deref() == Some("Series") {
                i(v, "EpisodeCount").filter(|n| *n > 0).or_else(|| {
                    match (i(v, "RecursiveItemCount"), i(v, "SeasonCount")) {
                        (Some(total), Some(seasons)) if total > seasons && seasons >= 0 => {
                            Some(total - seasons)
                        }
                        _ => None,
                    }
                })
            } else {
                None
            },
            critic_rating: f(v, "CriticRating"),
            official_rating: s(v, "OfficialRating"),
            collection_type: s(v, "CollectionType"),
            premiere_date: s(v, "PremiereDate"),
            last_played_date: s(&user_data, "LastPlayedDate"),
            server_id: None,
            server_name: None,
        }
    }

    /// Chapters 数组 -> ChapterDto。章节图片 index 用数组位置
    /// （Emby /Images/Chapter/{index} 的 index 即章节序号）。
    pub fn map_chapters(&self, v: &Value) -> Vec<ChapterDto> {
        let item_id = s(v, "Id").unwrap_or_default();
        arr(v, "Chapters")
            .iter()
            .enumerate()
            .map(|(idx, ch)| {
                // 接口有图必显：有 ImageTag 带 tag；没 tag 也给章节图端点，
                // 个别服务器不回 tag 但端点有图。真无图时图片代理/前端
                // 加载失败后降级紧凑胶囊，不裂图、不占大块。
                let image_url = if item_id.is_empty() {
                    None
                } else {
                    let tag_part = s(ch, "ImageTag")
                        .map(|tag| format!("&tag={}", url_encode(&tag)))
                        .unwrap_or_default();
                    Some(crate::imgproxy::rewrite(&format!(
                        "{}/Items/{}/Images/Chapter/{}?maxWidth=360&quality=85{}&api_key={}",
                        self.base,
                        url_encode(&item_id),
                        idx,
                        tag_part,
                        self.token
                    )))
                };
                ChapterDto {
                    name: s(ch, "Name"),
                    start_sec: i(ch, "StartPositionTicks").unwrap_or(0).max(0) as f64
                        / 10_000_000.0,
                    marker_type: s(ch, "MarkerType"),
                    image_url,
                }
            })
            .collect()
    }

    /// Trickplay 解析：
    /// - 有 Jellyfin 风格 Trickplay 字段
    ///   {mediaSourceId: {width: {Width,Height,TileWidth,TileHeight,
    ///   ThumbnailCount,Interval}}} -> kind="tiles"，选最接近 320 宽的一档。
    /// - 无该字段（或为空/解析不出）且条目可播放 -> kind="bif"，
    ///   给 Emby index.bif 入口，前端 fetch 解析、失败静默。
    /// - Series/Season/CollectionFolder 等不可播放类型不给 bif（免得前端
    ///   对注定 404 的地址发请求）；tiles 若服务器真给了则照常透传。
    pub fn map_trickplay(&self, v: &Value) -> Option<TrickplayDto> {
        let item_id = s(v, "Id").unwrap_or_default();
        if item_id.is_empty() {
            return None;
        }
        if let Some(tiles) = parse_trickplay_tiles(v) {
            let width = tiles.width.unwrap_or(320);
            return Some(TrickplayDto {
                kind: "tiles".to_string(),
                tile_url_template: Some(format!(
                    "{}/Videos/{}/Trickplay/{}/{{index}}.jpg?api_key={}",
                    self.base,
                    url_encode(&item_id),
                    width,
                    self.token
                )),
                bif_url: None,
                ..tiles
            });
        }
        if is_playable_type(s(v, "Type").as_deref()) {
            return Some(TrickplayDto {
                kind: "bif".to_string(),
                width: None,
                height: None,
                tile_width: None,
                tile_height: None,
                thumbnail_count: None,
                interval_ms: None,
                tile_url_template: None,
                bif_url: Some(format!(
                    "{}/Videos/{}/index.bif?api_key={}",
                    self.base,
                    url_encode(&item_id),
                    self.token
                )),
            });
        }
        None
    }

    pub fn map_detail(&self, v: &Value) -> DetailDto {
        let item = self.map_item(v, None);
        let head_poster_url = if item.item_type == "Episode" {
            match s(v, "SeriesId") {
                // 无 tag 也先试剧集海报端点，失败由前端 FallbackImg 退剧照
                Some(series_id) => Some(self.image_url(
                    &series_id,
                    "Primary",
                    720,
                    s(v, "SeriesPrimaryImageTag").as_deref(),
                )),
                None => item.poster_url.clone().or_else(|| item.backdrop_url.clone()),
            }
        } else {
            item.poster_url.clone().or_else(|| item.backdrop_url.clone())
        };
        let cast = arr(v, "People")
            .iter()
            .filter(|p| matches!(s(p, "Type").as_deref(), Some("Actor") | Some("Director") | None))
            .take(30)
            .map(|p| {
                let person_id = s(p, "Id").unwrap_or_default();
                let tag = s(p, "PrimaryImageTag");
                CastDto {
                    name: s(p, "Name").unwrap_or_default(),
                    role: s(p, "Role").or_else(|| s(p, "Type")),
                    // 无 PrimaryImageTag 的演职员不拼无 tag URL（双服实测全 404），
                    // 回 None 让前端渲染首字占位头像。
                    poster_url: if person_id.is_empty() || tag.is_none() {
                        None
                    } else {
                        Some(self.image_url(&person_id, "Primary", 200, tag.as_deref()))
                    },
                }
            })
            .collect();
        let media_sources = arr(v, "MediaSources")
            .iter()
            .map(|ms| map_media_source(ms))
            .collect();
        DetailDto {
            item,
            head_poster_url,
            cast,
            media_sources,
            chapters: self.map_chapters(v),
            trickplay: self.map_trickplay(v),
        }
    }
}

/// 可播放类型（给 BIF 入口的白名单）；Series/Season/CollectionFolder/
/// BoxSet/Playlist/Person 等容器/聚合类型不在内。
pub fn is_playable_type(item_type: Option<&str>) -> bool {
    matches!(
        item_type,
        Some("Movie" | "Episode" | "Video" | "MusicVideo" | "Trailer")
    )
}

/// 从 Trickplay 字段里挑最接近 320 宽的一档（跨媒体源一起比）。
/// 形状容错：标准 {sourceId:{width:{...}}}；也吃直接 {width:{...}}
/// 或单档 {Width:...,TileWidth:...}。解析不出返回 None（走 BIF 回退）。
fn parse_trickplay_tiles(v: &Value) -> Option<TrickplayDto> {
    let tp = get_ci(v, "Trickplay")?;
    let mut entries: Vec<TrickplayDto> = Vec::new();
    let mut collect = |entry: &Value, width_hint: Option<i64>| {
        // 一档必须至少有 Width（或键名宽度）+ TileWidth/TileHeight，
        // 否则前端没法切图，视为无效档。
        let width = i(entry, "Width").or(width_hint);
        let tile_width = i(entry, "TileWidth");
        let tile_height = i(entry, "TileHeight");
        if width.is_none() || tile_width.is_none() || tile_height.is_none() {
            return;
        }
        entries.push(TrickplayDto {
            kind: "tiles".to_string(),
            width,
            height: i(entry, "Height"),
            tile_width,
            tile_height,
            thumbnail_count: i(entry, "ThumbnailCount"),
            interval_ms: i(entry, "Interval"),
            tile_url_template: None,
            bif_url: None,
        });
    };
    if let Some(obj) = tp.as_object() {
        // 单档直给：{Width:320, TileWidth:10, ...}
        collect(tp, None);
        for (k1, v1) in obj {
            if let Some(inner) = v1.as_object() {
                // {width: {档}}（k1 是宽度键）
                collect(v1, k1.parse::<i64>().ok());
                // {sourceId: {width: {档}}}
                for (k2, v2) in inner {
                    collect(v2, k2.parse::<i64>().ok());
                }
            }
        }
    }
    // 最接近 320 宽；等距时偏向更大的一档（更清晰）
    entries.into_iter().min_by_key(|e| {
        let w = e.width.unwrap_or(320);
        ((w - 320).abs(), -w)
    })
}

/// 取路径/URL 的文件名部分（/ 与 \ 都认，去 query/fragment）。
/// 只回文件名，完整服务器路径绝不外泄到前端。
/// 哈希/随机串文件名没有信息量，详情页不显示。
pub fn is_hash_file_name(name: &str) -> bool {
    let stem = name.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(name).trim();
    let uuid = stem.len() == 36 && stem.chars().enumerate().all(|(i, c)| {
        if matches!(i, 8 | 13 | 18 | 23) { c == '-' } else { c.is_ascii_hexdigit() }
    });
    if uuid { return true; }
    if stem.len() >= 16 && stem.chars().all(|c| c.is_ascii_hexdigit()) { return true; }
    if stem.len() < 12 || !stem.chars().all(|c| c.is_ascii_alphanumeric()) {
        return false;
    }
    // S01E12 类季集标识不是哈希名
    {
        let b = stem.as_bytes();
        if b.len() >= 6 && (b[0] == b'S' || b[0] == b's') {
            if let Some(pos) = stem.find(['E', 'e']) {
                if stem[1..pos].chars().all(|c| c.is_ascii_digit())
                    && stem[pos + 1..].chars().all(|c| c.is_ascii_digit()) {
                    return false;
                }
            }
        }
    }
    // 随机串数字散布多组；SpiderMan2002 这类标题+年份只有一组数字，不误杀
    let digit_groups = stem
        .chars()
        .fold((0usize, false), |(groups, in_digit), c| {
            if c.is_ascii_digit() {
                (groups + usize::from(!in_digit), true)
            } else {
                (groups, false)
            }
        })
        .0;
    let digit_count = stem.chars().filter(|c| c.is_ascii_digit()).count();
    digit_groups >= 3
        || (digit_groups >= 2
            && digit_count >= 3
            && !stem.chars().any(|c| c.is_ascii_uppercase()))
}

pub fn file_name_of(path_or_name: &str) -> Option<String> {
    let trimmed = path_or_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let no_query = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
    let base = no_query
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
    if base.is_empty() || is_hash_file_name(base) {
        None
    } else {
        Some(base.to_string())
    }
}

pub fn map_media_source(ms: &Value) -> MediaSourceDto {
    let mut video_codec = None;
    let mut width = None;
    let mut height = None;
    let mut video_bitrate: Option<i64> = None;
    let mut hdr: Option<String> = None;
    let mut audio_tracks = Vec::new();
    let mut subtitle_tracks = Vec::new();
    for stream in arr(ms, "MediaStreams") {
        match s(stream, "Type").as_deref() {
            Some("Video") => {
                if video_codec.is_none() {
                    video_codec = s(stream, "Codec");
                    width = i(stream, "Width");
                    height = i(stream, "Height");
                    video_bitrate = i(stream, "BitRate").or_else(|| i(stream, "Bitrate"));
                    let range = s(stream, "VideoRangeType")
                        .or_else(|| s(stream, "VideoRange"))
                        .unwrap_or_default();
                    let up = range.to_ascii_uppercase();
                    hdr = if up.contains("DOVI") || up.contains("DOLBY") {
                        Some("Dolby Vision".to_string())
                    } else if up.contains("HDR10PLUS") || up.contains("HDR10+") {
                        Some("HDR10+".to_string())
                    } else if up.contains("HDR") {
                        Some("HDR10".to_string())
                    } else if up.contains("HLG") {
                        Some("HLG".to_string())
                    } else { None };
                }
            }
            Some("Audio") => audio_tracks.push(AudioTrackDto {
                index: i(stream, "Index").unwrap_or(-1),
                language: s(stream, "Language"),
                title: s(stream, "DisplayTitle").or_else(|| s(stream, "Title")),
                codec: s(stream, "Codec"),
                channels: i(stream, "Channels"),
            }),
            Some("Subtitle") => subtitle_tracks.push(SubtitleTrackDto {
                index: i(stream, "Index").unwrap_or(-1),
                language: s(stream, "Language"),
                title: s(stream, "DisplayTitle").or_else(|| s(stream, "Title")),
                codec: s(stream, "Codec"),
                is_external: b(stream, "IsExternal"),
            }),
            _ => {}
        }
    }
    MediaSourceDto {
        id: s(ms, "Id").unwrap_or_default(),
        name: s(ms, "Name"),
        container: s(ms, "Container"),
        video_codec,
        width,
        height,
        hdr,
        audio_tracks,
        subtitle_tracks,
        // Path 优先、Name 兜底，都只取文件名（不暴露服务器目录结构）
        // Path 是哈希名时不回退 Name（多为片名重复显示）；无 Path 才用 Name
        file_name: match s(ms, "Path") {
            Some(path) => file_name_of(&path),
            None => s(ms, "Name").and_then(|n| file_name_of(&n)),
        },
        size_bytes: i(ms, "Size").filter(|n| *n > 0),
        bitrate: i(ms, "Bitrate")
            .or_else(|| i(ms, "BitRate"))
            .filter(|n| *n > 0)
            .or(video_bitrate.filter(|n| *n > 0)),
    }
}

// ---------------------------------------------------------------------------
// 跨服同资源匹配（0.6.10）
// ---------------------------------------------------------------------------

/// 标题规范化：复用弹幕的繁简/全半角/去标点规范化，两边同口径。
pub fn normalize_title(s: &str) -> String {
    crate::danmaku::normalize_key(s)
}

fn year_compatible(a: Option<i64>, b: Option<i64>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x == y,
        _ => true, // 任一缺年份不一票否决，靠标题+类型
    }
}

/// 候选与身份的匹配方式：TMDB 精确优先，其次标题+年份+类型。
/// 剧集身份对 Series 候选、单集身份对 Episode 候选（季集必须对上）。
/// 一条目的观看状态（切服同步的输入；ticks 为 Emby 100ns 单位）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WatchState {
    pub position_ticks: i64,
    pub played: bool,
    pub runtime_ticks: Option<i64>,
    pub last_played_date: Option<String>,
}

pub fn watch_state_from_raw(v: &Value) -> WatchState {
    let user_data = get_ci(v, "UserData").cloned().unwrap_or(Value::Null);
    WatchState {
        position_ticks: i(&user_data, "PlaybackPositionTicks").unwrap_or(0).max(0),
        played: b(&user_data, "Played"),
        runtime_ticks: i(v, "RunTimeTicks").filter(|t| *t > 0),
        last_played_date: s(&user_data, "LastPlayedDate"),
    }
}

/// 切服同步决策（0.6.17 纯函数，单测锁定）。策略「只进不退」：
/// - 目标服最近播放时间比当前服新：视为目标服已有更新的观看活动
///   （哪怕位置更靠前，可能是主动重看），整份保留不覆盖；
/// - 目标已看完、当前没看完：保留目标，不取消已看、不写进度；
/// - 当前已看完、目标没看完：同步已看标记（位置清零，除非当前
///   正在重看且位置比目标靠后，则连重看位置一起带过去）；
/// - 都没看完：仅当当前进度比目标靠后超过 5 秒才写，防抖动回退；
/// - 两服片长不同（不同版本）时位置按片长比例换算，未看完时
///   封顶目标片长 95%，避免写出 99% 被服务器自动标已看。
#[derive(Debug, Clone, PartialEq)]
pub enum SyncDecision {
    /// 写入目标：(position_ticks, played, played_pct)
    Write(i64, bool, Option<f64>),
    /// 目标状态更新/更靠后，保留不动
    KeepTarget,
    /// 当前没有可同步的进度/标记
    Nothing,
}

/// ISO8601 -> epoch 秒（够用版：YYYY-MM-DDTHH:MM:SS[.fff][Z|±HH:MM]）。
/// 切服同步比较 LastPlayedDate 用，不引日期库。
pub fn parse_iso_epoch(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || (b[10] != b'T' && b[10] != b' ') {
        return None;
    }
    let num = |a: usize, n: usize| s.get(a..a + n)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    let (h, mi, sec) = (num(11, 2)?, num(14, 2)?, num(17, 2)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 60 {
        return None;
    }
    // days from civil（Howard Hinnant 算法）
    let yy = if mo <= 2 { y - 1 } else { y };
    let era = if yy >= 0 { yy } else { yy - 399 } / 400;
    let yoe = yy - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut epoch = days * 86400 + h * 3600 + mi * 60 + sec;
    // 时区偏移：尾部 Z 或 ±HH:MM / ±HHMM
    let rest = &s[19..];
    if let Some(pos) = rest.rfind(['+', '-']) {
        let off = &rest[pos..];
        let digits: String = off.chars().filter(|c| c.is_ascii_digit()).collect();
        if digits.len() >= 3 {
            let oh: i64 = digits[..digits.len() - 2].parse().ok()?;
            let om: i64 = digits[digits.len() - 2..].parse().ok()?;
            let delta = oh * 3600 + om * 60;
            epoch += if off.starts_with('+') { -delta } else { delta };
        }
    }
    Some(epoch)
}

pub fn decide_sync(src: &WatchState, tgt: &WatchState) -> SyncDecision {
    if let (Some(sd), Some(td)) = (&src.last_played_date, &tgt.last_played_date) {
        // 解析成 epoch 秒再比（DS P3）：两服格式可能差小数位/时区写法，
        // 字典序会误判；解析失败才退回字典序
        let newer = match (parse_iso_epoch(td), parse_iso_epoch(sd)) {
            (Some(t), Some(s)) => t > s,
            _ => false,
        };
        if newer {
            return SyncDecision::KeepTarget;
        }
    }
    if tgt.played && !src.played {
        return SyncDecision::KeepTarget;
    }
    // 位置换算到目标片长口径
    let scaled = match (src.runtime_ticks, tgt.runtime_ticks) {
        (Some(sr), Some(tr)) if sr > 0 && tr > 0 && (sr - tr).abs() * 50 > sr => {
            (src.position_ticks as f64 * tr as f64 / sr as f64) as i64
        }
        _ => src.position_ticks,
    };
    if src.played && !tgt.played {
        if scaled > tgt.position_ticks + 50_000_000 {
            // 重看位置封顶目标片长（DS P2）：片长差异大时 scaled 可能
            // 超过目标 RunTimeTicks，写出非法位置/pct>100 被服务器拒
            let capped = match tgt.runtime_ticks {
                Some(tr) => scaled.min(tr),
                None => scaled,
            };
            let pct = tgt.runtime_ticks.map(|tr| capped as f64 / tr as f64 * 100.0);
            return SyncDecision::Write(capped, true, pct);
        }
        return SyncDecision::Write(0, true, Some(100.0));
    }
    if src.played && tgt.played {
        return SyncDecision::Nothing;
    }
    if scaled <= 0 {
        return SyncDecision::Nothing;
    }
    if scaled <= tgt.position_ticks + 50_000_000 {
        return SyncDecision::KeepTarget;
    }
    let capped = match tgt.runtime_ticks {
        Some(tr) => scaled.min((tr as f64 * 0.95) as i64),
        None => scaled,
    };
    let pct = tgt
        .runtime_ticks
        .map(|tr| capped as f64 / tr as f64 * 100.0);
    SyncDecision::Write(capped, false, pct)
}

pub fn version_match_kind(id: &VersionIdentity, cand: &ItemDto) -> Option<&'static str> {
    let tmdb_hit = id.tmdb_id.is_some() && id.tmdb_id == cand.tmdb_id;
    match id.item_type.as_str() {
        "Movie" => {
            if cand.item_type != "Movie" {
                return None;
            }
            if tmdb_hit {
                return Some("tmdb");
            }
            (normalize_title(&id.name) == normalize_title(&cand.name)
                && !normalize_title(&id.name).is_empty()
                && year_compatible(id.year, cand.year))
            .then_some("title")
        }
        "Series" => {
            if cand.item_type != "Series" {
                return None;
            }
            if tmdb_hit {
                return Some("tmdb");
            }
            (normalize_title(&id.name) == normalize_title(&cand.name)
                && !normalize_title(&id.name).is_empty()
                && year_compatible(id.year, cand.year))
            .then_some("title")
        }
        "Episode" => {
            if cand.item_type != "Episode" {
                return None;
            }
            if id.season_number.is_none()
                || id.episode_number.is_none()
                || id.season_number != cand.season_number
                || id.episode_number != cand.episode_number
            {
                return None;
            }
            if tmdb_hit {
                return Some("tmdb");
            }
            let want = id.series_name.as_deref().unwrap_or(&id.name);
            let got = cand.series_name.as_deref().unwrap_or(&cand.name);
            (normalize_title(want) == normalize_title(got)
                && !normalize_title(want).is_empty())
            .then_some("title")
        }
        _ => None,
    }
}

/// 剧集身份下，候选单集是否为当前季集（给版本行取媒体源/续播用）。
pub fn episode_matches_identity(id: &VersionIdentity, cand: &ItemDto) -> bool {
    if cand.item_type != "Episode"
        || id.season_number.is_none()
        || id.episode_number.is_none()
        || id.season_number != cand.season_number
        || id.episode_number != cand.episode_number
    {
        return false;
    }
    let got = cand.series_name.as_deref().unwrap_or(&cand.name);
    normalize_title(&id.name) == normalize_title(got) && !normalize_title(&id.name).is_empty()
}

/// 其他服务器版本空壳过滤（0.6.19）：TMDB/标题匹配到条目不等于能看。
/// 剧集必须确认真有集数（episode_total>0，或当前集有媒体源）；
/// 电影/单集必须确认真有媒体源。校验不到（None/拉取失败）一律不显示，
/// 不把用户带到「暂无剧集/暂无媒体源」的空详情页。
pub fn version_is_playable(
    item_type: &str,
    episode_total: Option<i64>,
    current_episode_has_source: bool,
    source_count: usize,
) -> bool {
    match item_type {
        "Series" => episode_total.is_some_and(|n| n > 0) || current_episode_has_source,
        "Movie" | "Episode" => source_count > 0,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 服务器命名
// ---------------------------------------------------------------------------

/// 从服务器地址提取纯主机名：去掉协议、账号、端口、路径。
/// 显示名兜底只允许到这一级，永不把完整 URL 塞进界面。
pub fn hostname_of(address: &str) -> String {
    let mut rest = address.trim();
    if let Some((_, after)) = rest.split_once("://") {
        rest = after;
    }
    rest = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    if let Some((_, after)) = rest.rsplit_once('@') {
        rest = after;
    }
    if let Some(stripped) = rest.strip_prefix('[') {
        if let Some((host, _)) = stripped.split_once(']') {
            return host.to_string();
        }
    }
    rest.split(':').next().unwrap_or(rest).trim().to_string()
}

/// 判断一段文字是不是网址/地址形态。旧版本添加服务器时名称留空，
/// 前端曾把地址当 name 传给后端，存量配置里因此有 URL 冒充备注名。
pub fn is_url_like_name(value: &str) -> bool {
    let v = value.trim();
    let lower = v.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || v.contains("://")
}

/// 清洗候选显示名：空白和网址形态都不算名字。
pub fn clean_display_name(value: Option<&str>) -> Option<String> {
    let v = value?.trim();
    if v.is_empty() || is_url_like_name(v) {
        None
    } else {
        Some(v.to_string())
    }
}

/// 显示名优先级：用户自定义 > 服务器自报 ServerName > 主机名。
/// fallback 即使误传 URL/用户名@主机，也在这里收敛成纯主机名。
pub fn resolve_display_name(
    user_input: &str,
    server_name: Option<&str>,
    fallback: &str,
) -> String {
    if let Some(name) = clean_display_name(Some(user_input)) {
        return name;
    }
    if let Some(name) = clean_display_name(server_name) {
        return name;
    }
    let host = hostname_of(fallback);
    if host.is_empty() {
        "Emby 服务器".to_string()
    } else {
        host
    }
}

/// 旧服务器自动生成名判断：URL、地址、主机、主机:端口、用户名 @ 主机
/// 都不是用户备注名，允许被 ServerName 覆盖；真备注名不动。
pub fn is_auto_generated_name(name: &str, username: &str, address: &str) -> bool {
    let name = name.trim();
    if name.is_empty() || is_url_like_name(name) {
        return true;
    }
    let host = hostname_of(address);
    let authority = address
        .split("://")
        .nth(1)
        .unwrap_or(address)
        .split('/')
        .next()
        .unwrap_or(address);
    name == address
        || name == address.trim_end_matches('/')
        || name == authority
        || name == host
        || name == format!("{username} @ {host}")
        || name == format!("{username} @ {authority}")
}

/// 从存量字段识别真自定义名。新字段优先；旧 name 只有在不是自动名、
/// 不是 ServerName 本身时才算用户备注。
pub fn legacy_custom_name(
    custom_name: Option<&str>,
    legacy_name: &str,
    server_name: Option<&str>,
    username: &str,
    address: &str,
) -> Option<String> {
    if let Some(name) = clean_display_name(custom_name) {
        return Some(name);
    }
    let legacy = clean_display_name(Some(legacy_name))?;
    if is_auto_generated_name(&legacy, username, address) {
        return None;
    }
    if clean_display_name(server_name).as_deref() == Some(legacy.as_str()) {
        return None;
    }
    Some(legacy)
}

/// 已存服务器的全站统一显示名。
pub fn stored_server_display_name(
    custom_name: Option<&str>,
    legacy_name: &str,
    server_name: Option<&str>,
    username: &str,
    address: &str,
) -> String {
    let custom = legacy_custom_name(custom_name, legacy_name, server_name, username, address);
    resolve_display_name(custom.as_deref().unwrap_or(""), server_name, address)
}

// ---------------------------------------------------------------------------
// 客户端
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct EmbyClient {
    pub base: String,
    pub token: String,
    pub user_id: String,
    pub device_id: String,
    agent: ureq::Agent,
}

/// 全局共享 Agent：ureq Agent 克隆共享同一连接池。以前每个 EmbyClient
/// 新建 Agent，命令之间无法复用 keep-alive/TLS，慢服务器上每次都付
/// TCP+TLS 握手（真机点播放详情 10060 的放大因素之一）。
pub fn make_agent_pub() -> ureq::Agent { make_agent() }
fn make_agent() -> ureq::Agent {
    // 连接池共享，但代理/SSL 设置改了要即时生效：按 (代理, ignore_ssl) 缓存。
    static AGENT: std::sync::Mutex<Option<((Option<String>, bool), ureq::Agent)>> =
        std::sync::Mutex::new(None);
    let key = (crate::util::current_proxy(), crate::util::ignore_ssl());
    let mut slot = AGENT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached, agent)) = slot.as_ref() {
        if *cached == key {
            return agent.clone();
        }
    }
    let mut builder = ureq::AgentBuilder::new()
        // 部分 Emby 反代/WAF（如 Cloudflare 前置）拦截 ureq 默认 UA，
        // 用浏览器 UA 试探（0.5.7 plus.younoyes.com 403）
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .timeout(Duration::from_secs(30))
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(10));
    if key.1 {
        builder = builder.tls_config(std::sync::Arc::new(no_verify_tls_config()));
    }
    let agent = crate::util::with_current_proxy(builder).build();
    *slot = Some((key, agent.clone()));
    agent
}

/// 忽略证书校验的 rustls 配置（用户在网络设置显式开启，默认关）。
fn no_verify_tls_config() -> rustls::ClientConfig {
    #[derive(Debug)]
    struct NoVerify;
    impl rustls::client::danger::ServerCertVerifier for NoVerify {
        fn verify_server_cert(
            &self,
            _end_entity: &rustls::pki_types::CertificateDer<'_>,
            _intermediates: &[rustls::pki_types::CertificateDer<'_>],
            _server_name: &rustls::pki_types::ServerName<'_>,
            _ocsp_response: &[u8],
            _now: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _message: &[u8],
            _cert: &rustls::pki_types::CertificateDer<'_>,
            _dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _message: &[u8],
            _cert: &rustls::pki_types::CertificateDer<'_>,
            _dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            rustls::crypto::ring::default_provider()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }
    rustls::ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(NoVerify))
        .with_no_client_auth()
}

/// 请求策略：普通请求总超时 15s；详情/PlaybackInfo 放宽到 30s 并对
/// 连接类错误自动重试 1 次（间隔 1s）。都有上限，不无限等。
#[derive(Clone, Copy)]
struct ReqPolicy {
    timeout: Duration,
    retry_transport: bool,
}
const POLICY_NORMAL: ReqPolicy = ReqPolicy { timeout: Duration::from_secs(15), retry_transport: false };
const POLICY_LONG: ReqPolicy = ReqPolicy { timeout: Duration::from_secs(30), retry_transport: true };
/// 首页锦上添花区块（收藏）：失败只记日志不进 warnings，超时单独收紧，
/// 别让慢服务器（okemby 单请求 6-15s）把首页拖满 15 秒。
const POLICY_OPTIONAL: ReqPolicy = ReqPolicy { timeout: Duration::from_secs(5), retry_transport: false };
/// Upcoming 在 okemby 上必超时：单独 6 秒兜底，失败静默降级为空。
const POLICY_UPCOMING: ReqPolicy = ReqPolicy { timeout: Duration::from_secs(3), retry_transport: false };
/// 首页核心区块专用：10s 上限（普通请求 15s 对切服太慢），配合 home() 总截止。
const POLICY_HOME: ReqPolicy = ReqPolicy { timeout: Duration::from_secs(10), retry_transport: false };

fn auth_header(device_id: &str, token: Option<&str>) -> String {
    let mut header = format!(
        "MediaBrowser Client=\"{CLIENT_NAME}\", Device=\"Windows PC\", DeviceId=\"{device_id}\", Version=\"{CLIENT_VERSION}\""
    );
    if let Some(token) = token {
        if !token.is_empty() {
            header.push_str(&format!(", Token=\"{token}\""));
        }
    }
    header
}

/// ureq 错误拆两份：user 只给人话（绝不含 URL/UserId/状态码/os error，
/// 2026-12-22 真机错误页把完整 URL 裸露给用户），detail 只进 yiemby.log。
struct MappedError {
    user: String,
    detail: String,
    retryable: bool,
    /// HTTP 状态码（传输层错误为 None）。降级决策靠它，如 Latest 的
    /// 422「parentid should not be empty」要逐库带 ParentId 重拉。
    status: Option<u16>,
    /// 403 且响应是网关/WAF 的 HTML 页（nginx/Cloudflare），非 Emby 本身
    /// 的鉴权拒绝。登录文案据此区分「账号密码错误」与「被网关拦截」。
    gateway_block: bool,
}

/// 403 响应体是不是网关/WAF 的 HTML 拦截页（纯逻辑，可单测）。
fn is_gateway_block(code: u16, body: &str) -> bool {
    if code != 403 {
        return false;
    }
    let b = body.to_ascii_lowercase();
    b.contains("<html") || b.contains("nginx") || b.contains("cloudflare")
        || b.contains("just a moment") || b.contains("attention required")
}

fn is_timeout_text(t: &str) -> bool {
    let l = t.to_ascii_lowercase();
    l.contains("timed out") || l.contains("timeout") || l.contains("10060") || t.contains("超时")
}

fn map_ureq_error(err: ureq::Error, action: &str) -> MappedError {
    match err {
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let gateway_block = is_gateway_block(code, &body);
            let user = match code {
                403 if gateway_block => format!(
                    "{action}失败：被服务器网关/WAF 拦截（403），请检查地址与端口是否正确、是否需要开启本地代理，或换网络重试"
                ),
                401 | 403 => format!("{action}失败：登录已失效或无权限，请重新添加服务器"),
                404 => format!("{action}失败：服务器上找不到该内容"),
                500..=599 => format!("{action}失败：服务器繁忙，请稍后重试"),
                _ => format!("{action}失败，请稍后重试"),
            };
            MappedError {
                user,
                detail: format!("HTTP {code} {}", util::truncate(body.trim(), 300)),
                retryable: false,
                status: Some(code),
                gateway_block,
            }
        }
        ureq::Error::Transport(t) => {
            let detail = t.to_string();
            let user = if is_timeout_text(&detail) {
                format!("{action}失败：连接服务器超时，请重试")
            } else {
                format!("{action}失败：无法连接服务器，请检查网络或服务器地址")
            };
            MappedError { user, detail, retryable: true, status: None, gateway_block: false }
        }
    }
}

/// Latest 失败后的降级决策（纯逻辑，可单测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LatestDegrade {
    /// 422 / parentid 相关：逐库带 ParentId 拉
    PerView,
    /// 其他 HTTP 错误：疑似不认 Fields，裸请求小 Limit 重试
    BareRetry,
    /// 超时/连不上/登录失效：不重试
    None,
}

fn latest_degrade(err: &MappedError) -> LatestDegrade {
    match err.status {
        Some(422) => LatestDegrade::PerView,
        Some(401) | Some(403) => LatestDegrade::None,
        Some(_) => {
            if err.detail.to_ascii_lowercase().contains("parentid") {
                LatestDegrade::PerView
            } else {
                LatestDegrade::BareRetry
            }
        }
        None => LatestDegrade::None,
    }
}

/// 逐库 Latest 每库条数（纯逻辑）：库少时每库多拉，库多时收紧，
/// 合并后统一截断 36，避免 10 个库 × 36 条的大响应。
fn latest_per_view_limit(view_count: usize) -> usize {
    if view_count == 0 {
        return 36;
    }
    (72 / view_count).clamp(6, 36)
}

/// 从 Latest 响应里抽原始条目数组（裸数组或 {Items:[...]} 都吃）。
fn raw_items(v: &Value) -> Vec<Value> {
    match v.as_array() {
        Some(a) => a.clone(),
        None => arr(v, "Items").into_iter().cloned().collect(),
    }
}

/// 合并逐库 Latest 原始条目（纯逻辑，可单测）：按 Id 去重（先到为准，
/// 无 Id 的条目保留），按 DateCreated 倒序（ISO 字符串可直接比，
/// 缺失的排最后且保持相对顺序），截断到 limit。
fn merge_latest_raw(items: Vec<Value>, limit: usize) -> Vec<Value> {
    let mut seen = std::collections::HashSet::new();
    let mut deduped: Vec<Value> = Vec::new();
    for item in items {
        match s(&item, "Id") {
            Some(id) if !id.is_empty() => {
                if seen.insert(id) {
                    deduped.push(item);
                }
            }
            _ => deduped.push(item),
        }
    }
    // sort_by 是稳定排序：DateCreated 相同/缺失时保持原相对顺序
    deduped.sort_by(|a, b| {
        let da = s(a, "DateCreated").unwrap_or_default();
        let db = s(b, "DateCreated").unwrap_or_default();
        db.cmp(&da)
    });
    deduped.truncate(limit);
    deduped
}

/// 有界并发池：jobs 按提交顺序被 workers 个线程依次领取执行，
/// 结果按提交顺序返回。慢服务器上限制同时在飞的请求数。
fn run_bounded_pool<T: Send>(
    jobs: Vec<Box<dyn FnOnce() -> T + Send>>,
    workers: usize,
) -> Vec<T> {
    use std::collections::VecDeque;
    use std::sync::Mutex;
    let total = jobs.len();
    if total == 0 {
        return Vec::new();
    }
    let queue: Mutex<VecDeque<(usize, Box<dyn FnOnce() -> T + Send>)>> =
        Mutex::new(jobs.into_iter().enumerate().collect());
    let results: Mutex<Vec<Option<T>>> = Mutex::new((0..total).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..workers.min(total).max(1) {
            scope.spawn(|| loop {
                let job = queue.lock().unwrap().pop_front();
                let Some((idx, job)) = job else { return };
                let value = job();
                results.lock().unwrap()[idx] = Some(value);
            });
        }
    });
    results
        .into_inner()
        .unwrap()
        .into_iter()
        .map(|r| r.expect("bounded pool job missing result"))
        .collect()
}

impl EmbyClient {
    pub fn new(base: String, token: String, user_id: String, device_id: String) -> Self {
        Self { base, token, user_id, device_id, agent: make_agent() }
    }

    pub fn from_server(server: &StoredServer, device_id: &str) -> Self {
        Self {
            base: server.address.clone(),
            token: server.token.clone(),
            user_id: server.user_id.clone(),
            device_id: device_id.to_string(),
            agent: make_agent(),
        }
    }

    fn get_json(&self, path_and_query: &str, action: &str) -> Result<Value, String> {
        self.get_json_policy(path_and_query, action, POLICY_NORMAL)
    }

    fn get_json_long(&self, path_and_query: &str, action: &str) -> Result<Value, String> {
        self.get_json_policy(path_and_query, action, POLICY_LONG)
    }

    fn get_json_policy(
        &self,
        path_and_query: &str,
        action: &str,
        policy: ReqPolicy,
    ) -> Result<Value, String> {
        self.get_json_req(path_and_query, action, policy)
            .map_err(|e| e.user)
    }

    /// 同 get_json_policy，但错误保留状态码/细节供降级决策（Latest 422 等）。
    fn get_json_req(
        &self,
        path_and_query: &str,
        action: &str,
        policy: ReqPolicy,
    ) -> Result<Value, MappedError> {
        let url = format!("{}{}", self.base, path_and_query);
        let mut attempt = 0;
        loop {
            attempt += 1;
            let started = std::time::Instant::now();
            let result = self
                .agent
                .get(&url)
                .timeout(policy.timeout)
                .set("X-Emby-Authorization", &auth_header(&self.device_id, Some(&self.token)))
                .set("Accept", "application/json")
                .call();
            let ms = started.elapsed().as_millis();
            match result {
                Ok(resp) => {
                    let status = resp.status();
                    if !(200..300).contains(&status) {
                        let mapped = map_ureq_error(ureq::Error::Status(status, resp), action);
                        util::log(&format!("GET {} -> HTTP {status} {ms}ms: {}", util::redact_url(&url), mapped.detail));
                        return Err(mapped);
                    }
                    match resp.into_json::<Value>() {
                        Ok(v) => {
                            util::log(&format!("GET {} -> HTTP {status} {ms}ms", util::redact_url(&url)));
                            return Ok(v);
                        }
                        Err(e) => {
                            util::log(&format!(
                                "GET {} -> HTTP {status} {ms}ms JSON 解析失败: {e}",
                                util::redact_url(&url)
                            ));
                            return Err(MappedError {
                                user: format!("{action}失败：服务器响应异常，请重试"),
                                detail: format!("HTTP {status} JSON 解析失败: {e}"),
                                retryable: false,
                                status: Some(status),
                                gateway_block: false,
                            });
                        }
                    }
                }
                Err(e) => {
                    let mapped = map_ureq_error(e, action);
                    util::log(&format!(
                        "GET {} -> 失败(第{attempt}次) {ms}ms: {}",
                        util::redact_url(&url),
                        mapped.detail
                    ));
                    if policy.retry_transport && mapped.retryable && attempt == 1 {
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                    return Err(mapped);
                }
            }
        }
    }

    fn post_json(&self, path_and_query: &str, body: &Value, action: &str) -> Result<Value, String> {
        self.post_json_policy(path_and_query, body, action, POLICY_NORMAL)
    }

    fn post_json_policy(
        &self,
        path_and_query: &str,
        body: &Value,
        action: &str,
        policy: ReqPolicy,
    ) -> Result<Value, String> {
        let url = format!("{}{}", self.base, path_and_query);
        let mut attempt = 0;
        loop {
            attempt += 1;
            let started = std::time::Instant::now();
            match self
                .agent
                .post(&url)
                .timeout(policy.timeout)
                .set("X-Emby-Authorization", &auth_header(&self.device_id, Some(&self.token)))
                .set("Accept", "application/json")
                .send_json(body.clone())
            {
                Ok(resp) => {
                    let status = resp.status();
                    util::log(&format!(
                        "POST {} -> HTTP {status} {}ms",
                        util::redact_url(&url),
                        started.elapsed().as_millis()
                    ));
                    let text = resp.into_string().unwrap_or_default();
                    if text.trim().is_empty() {
                        return Ok(Value::Null);
                    }
                    return serde_json::from_str(&text).map_err(|e| {
                        util::log(&format!("POST {} JSON 解析失败: {e}", util::redact_url(&url)));
                        format!("{action}失败：服务器响应异常，请重试")
                    });
                }
                Err(e) => {
                    let mapped = map_ureq_error(e, action);
                    util::log(&format!(
                        "POST {} -> 失败(第{attempt}次) {}ms: {}",
                        util::redact_url(&url),
                        started.elapsed().as_millis(),
                        mapped.detail
                    ));
                    if policy.retry_transport && mapped.retryable && attempt == 1 {
                        std::thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                    return Err(mapped.user);
                }
            }
        }
    }

    /// 无 body 请求（收藏 POST / 取消收藏 DELETE）。响应体只消费不解析，
    /// 错误走同一套脱敏映射（用户只见人话，细节进日志）。
    fn request_no_body(
        &self,
        method: &str,
        path_and_query: &str,
        action: &str,
    ) -> Result<(), String> {
        let url = format!("{}{}", self.base, path_and_query);
        let started = std::time::Instant::now();
        match self
            .agent
            .request(method, &url)
            .timeout(POLICY_NORMAL.timeout)
            .set("X-Emby-Authorization", &auth_header(&self.device_id, Some(&self.token)))
            .set("Accept", "application/json")
            .call()
        {
            Ok(resp) => {
                let status = resp.status();
                if !(200..300).contains(&status) {
                    let mapped = map_ureq_error(ureq::Error::Status(status, resp), action);
                    util::log(&format!("{method} {} -> HTTP {status} {}ms: {}", util::redact_url(&url), started.elapsed().as_millis(), mapped.detail));
                    return Err(mapped.user);
                }
                let _ = resp.into_string();
                util::log(&format!(
                    "{method} {} -> HTTP {status} {}ms",
                    util::redact_url(&url),
                    started.elapsed().as_millis()
                ));
                Ok(())
            }
            Err(e) => {
                let mapped = map_ureq_error(e, action);
                util::log(&format!(
                    "{method} {} -> 失败 {}ms: {}",
                    util::redact_url(&url),
                    started.elapsed().as_millis(),
                    mapped.detail
                ));
                Err(mapped.user)
            }
        }
    }

    // ---- 登录 ------------------------------------------------------------

    /// 单地址登录尝试；失败带 HTTP 状态码供上层区分 401/404。
    fn login_attempt(
        address: &str,
        username: &str,
        password: &str,
        device_id: &str,
    ) -> Result<(String, String), (Option<u16>, bool, String)> {
        let agent = make_agent();
        let url = format!("{address}/Users/AuthenticateByName");
        let resp = agent
            .post(&url)
            .timeout(Duration::from_secs(12))
            .set("X-Emby-Authorization", &auth_header(device_id, None))
            .set("Accept", "application/json")
            .send_json(json!({ "Username": username, "Pw": password }))
            .map_err(|e| {
                let m = map_ureq_error(e, "登录");
                util::log(&format!(
                    "POST {}/Users/AuthenticateByName 失败: {}",
                    util::redact_url(address),
                    m.detail
                ));
                (m.status, m.gateway_block, m.user)
            })?;
        let v: Value = resp.into_json().map_err(|e| {
            util::log(&format!("登录响应 JSON 解析失败: {e}"));
            (None, false, "登录失败：服务器响应异常，请重试".to_string())
        })?;
        let token = s(&v, "AccessToken")
            .ok_or((None, false, "登录失败：服务器未返回 AccessToken".to_string()))?;
        let user_id = v
            .get("User")
            .and_then(|u| s(u, "Id"))
            .ok_or((None, false, "登录失败：服务器未返回用户 ID".to_string()))?;
        Ok((token, user_id))
    }

    /// 探测候选地址是不是 Emby API 根：GET /System/Info/Public。
    /// 返回 Some(true)=200 且像 Emby，Some(false)=明确 404，
    /// None=探不出（超时/其它状态），不据此下结论。
    fn probe_emby_root(address: &str) -> Option<bool> {
        let agent = make_agent();
        match agent
            .get(&format!("{address}/System/Info/Public"))
            .timeout(Duration::from_secs(5))
            .set("Accept", "application/json")
            .call()
        {
            Ok(resp) => {
                let v: Value = resp.into_json().unwrap_or(Value::Null);
                let looks = s(&v, "ServerName").is_some()
                    || s(&v, "Version").is_some()
                    || s(&v, "Id").is_some();
                util::log(&format!(
                    "[login] 探测 {} -> 200 looks_emby={looks}",
                    util::redact_url(address)
                ));
                Some(looks)
            }
            Err(e) => {
                let m = map_ureq_error(e, "探测");
                util::log(&format!(
                    "[login] 探测 {} -> {}",
                    util::redact_url(address),
                    m.detail
                ));
                if m.status == Some(404) { Some(false) } else { None }
            }
        }
    }

    /// AuthenticateByName 登录（带地址探测）。密码只在此函数内存中使用，
    /// 绝不落盘/打日志。返回 (token, user_id, 实际命中的基地址)。
    /// 区分失败：401=账号密码错误；403 网关 HTML=被 WAF 拦截；
    /// 两候选都 404=地址路径不对。
    pub fn login(
        input_address: &str,
        username: &str,
        password: &str,
        device_id: &str,
    ) -> Result<(String, String, String), String> {
        let candidates = address_candidates(input_address)?;
        // 探测排序：探明是 Emby 的排前，明确 404 的排后/跳过
        let mut scored: Vec<(i32, String)> = candidates
            .iter()
            .map(|c| {
                let score = match Self::probe_emby_root(c) {
                    Some(true) => 0,
                    None => 1,
                    Some(false) => 2,
                };
                (score, c.clone())
            })
            .collect();
        scored.sort_by_key(|(score, _)| *score);
        let mut saw_auth_error = false;
        let mut saw_gateway_block = false;
        let mut saw_not_found = false;
        let mut last_user_msg = String::new();
        for (score, cand) in &scored {
            if *score == 2 && scored.iter().any(|(sc, _)| *sc < 2) {
                continue; // 已有更可信候选，明确 404 的不用再试登录
            }
            match Self::login_attempt(cand, username, password, device_id) {
                Ok((token, user_id)) => return Ok((token, user_id, cand.clone())),
                Err((status, gateway_block, user)) => {
                    last_user_msg = user;
                    match status {
                        Some(403) if gateway_block => saw_gateway_block = true,
                        Some(401) | Some(403) => {
                            saw_auth_error = true;
                            // 探明是 Emby 根还 401，就是账号密码问题，不再换路径
                            if *score == 0 {
                                break;
                            }
                        }
                        Some(404) => saw_not_found = true,
                        _ => {}
                    }
                }
            }
        }
        if saw_gateway_block && !saw_auth_error {
            Err("登录失败：被服务器网关/WAF 拦截（403，非账号密码问题）。请检查地址与端口是否正确（如是否需带端口/特定路径）、是否需要开启本地代理，或换网络后重试".to_string())
        } else if saw_auth_error && !saw_not_found {
            Err("登录失败：账号或密码错误".to_string())
        } else if saw_not_found && !saw_auth_error {
            Err("登录失败：该地址下找不到 Emby 接口（已试带 /emby 与不带两种路径），请检查服务器地址与端口".to_string())
        } else if saw_auth_error && saw_not_found {
            Err("登录失败：账号或密码错误（另一路径无 Emby 接口）".to_string())
        } else if !last_user_msg.is_empty() {
            Err(last_user_msg)
        } else {
            Err("登录失败：无法连接服务器，请检查地址".to_string())
        }
    }

    // ---- 浏览 ------------------------------------------------------------

    /// 列表/海报墙瘦身 Fields：用不到 MediaSources/MediaStreams，
    /// 带上它们在大库服务器上响应巨大且慢（真机首页转圈元凶之一）。
    const FIELDS: &'static str =
        "Overview,Genres,ProviderIds,PrimaryImageAspectRatio,UserData,ChildCount,EpisodeCount,RecursiveItemCount,SeasonCount,ImageTags,BackdropImageTags,ParentBackdropImageTags,ParentBackdropItemId,SeriesPrimaryImageTag,SeriesId";
    const HOME_FIELDS: &'static str = Self::FIELDS;
    /// Latest（最新入库海报行）Fields：在 HOME_FIELDS 基础上去掉 Overview
    /// （每条一段简介 ×36 是响应体积大头，海报行用不上）。
    const LATEST_FIELDS: &'static str =
        "Genres,ProviderIds,PrimaryImageAspectRatio,UserData,ChildCount,ImageTags,BackdropImageTags,ParentBackdropImageTags,ParentBackdropItemId,SeriesPrimaryImageTag,SeriesId";
    /// 媒体库（Views）Fields：尽量带 ChildCount（库内条目数）/
    /// CollectionType（库类型）/ UserData。个别服务器不认 Fields 参数时
    /// views() 会降级重试不带 Fields 的请求（见 views 注释），不拖死首页。
    const VIEWS_FIELDS: &'static str =
        "ChildCount,CollectionType,PrimaryImageAspectRatio,UserData,ImageTags,BackdropImageTags";
    /// 详情页 Fields：要演职员与媒体版本，但 MediaStreams 已嵌在
    /// MediaSources 里，单独再要一份纯属翻倍响应。
    /// 0.2.0 只新增 Chapters,Trickplay（章节条 + 进度条缩略图），
    /// 慢服务器上字段别再加别的。
    const DETAIL_FIELDS: &'static str =
        "Overview,Genres,ProviderIds,People,MediaSources,UserData,PrimaryImageAspectRatio,Chapters,Trickplay,ImageTags,BackdropImageTags,ParentBackdropImageTags,ParentBackdropItemId,SeriesPrimaryImageTag,SeriesId";
    /// 播放前 Fields：只需类型/季集号（基础字段）+ Genres（is_anime）
    /// + ProviderIds（DuckLog tmdb）+ UserData；媒体源由 PlaybackInfo 给，
    /// People/Overview/MediaSources 全不要，慢服务器上快一个量级。
    /// 0.2.0 只新增 Chapters,Trickplay（播放页章节/缩略图随 play 返回）。
    const PLAY_FIELDS: &'static str = "Genres,ProviderIds,UserData,Chapters,Trickplay,SeriesId,SeasonId,ParentIndexNumber,IndexNumber,IndexNumberEnd";

    /// {Items:[...]} 形状（Views/Resume/Items/Search 通用）；裸数组也容错。
    pub fn parse_items_envelope(&self, v: &Value) -> Vec<ItemDto> {
        let items: Vec<&Value> = match v.as_array() {
            Some(a) => a.iter().collect(),
            None => arr(v, "Items"),
        };
        items.iter().map(|item| self.map_item(item, None)).collect()
    }

    fn parse_views(&self, v: &Value) -> Vec<ItemDto> {
        let mut views = self.parse_items_envelope(v);
        for view in &mut views {
            if !view.is_anime {
                view.is_anime = detect_anime(&view.genres, Some(&view.name.clone()));
            }
        }
        views
    }

    pub fn views(&self) -> Result<Vec<ItemDto>, String> { self.views_with(POLICY_NORMAL) }
    fn views_with(&self, policy: ReqPolicy) -> Result<Vec<ItemDto>, String> {
        // 先带 Fields 拿 ChildCount/CollectionType；服务器不认参数
        // （400/404/响应异常类）时降级重试裸请求，媒体库不能因多要
        // 两个字段就整个挂掉。超时/连不上/登录失效不重试（重试只会更慢）。
        let with_fields = format!(
            "/Users/{}/Views?Fields={}",
            self.user_id,
            Self::VIEWS_FIELDS
        );
        match self.get_json_policy(&with_fields, "获取媒体库", policy) {
            Ok(v) => Ok(self.parse_views(&v)),
            Err(e) => {
                if e.contains("超时") || e.contains("无法连接") || e.contains("登录已失效") {
                    return Err(e);
                }
                util::log(&format!("[views] 带 Fields 请求失败，降级重试裸请求: {e}"));
                let v = self.get_json_policy(
                    &format!("/Users/{}/Views", self.user_id),
                    "获取媒体库", policy,
                )?;
                Ok(self.parse_views(&v))
            }
        }
    }

    /// 服务器自报名字：先已认证 /System/Info，失败再 /System/Info/Public。
    pub fn server_name(&self) -> Option<String> {
        for path in ["/System/Info", "/System/Info/Public"] {
            if let Ok(v) = self.get_json(path, "获取服务器信息") {
                if let Some(name) = s(&v, "ServerName") {
                    return Some(name);
                }
            }
        }
        None
    }

    /// 首页五请求限并发 + 独立降级：任一失败不拖死整页。
    /// 并发上限 3（提交顺序即优先级 Views>Resume>Latest>收藏>Upcoming）：
    /// 慢服务器（okemby 单请求 6-15s）上 5 并发互相抢连接/带宽只会更慢。
    /// warnings 只收核心三请求（views/resume/latest）的失败；
    /// favorites/upcoming 是锦上添花（旧服务器可能没 Upcoming 接口），
    /// 失败只记日志、不进 warnings，避免黄条常驻。Upcoming/收藏另有
    /// 短超时策略（6s/8s），不阻塞首页返回超过其超时上限。
    pub fn home(&self) -> HomeData {
        // 五请求全并行（不再限并发 3 排队）+ 总截止 11s：慢服单项
        // 超时降级为空，不拖整页；未完成线程 detached，结果丢弃。
        type JobResult = Result<Vec<ItemDto>, String>;
        let (tx, rx) = std::sync::mpsc::channel::<(usize, JobResult)>();
        let jobs: Vec<Box<dyn FnOnce() -> JobResult + Send>> = vec![
            { let c = self.clone(); Box::new(move || c.views_with(POLICY_HOME)) },
            { let c = self.clone(); Box::new(move || c.resume_with(POLICY_HOME)) },
            { let c = self.clone(); Box::new(move || c.latest_with(POLICY_HOME)) },
            { let c = self.clone(); Box::new(move || c.favorites()) },
            { let c = self.clone(); Box::new(move || c.upcoming()) },
        ];
        for (i, job) in jobs.into_iter().enumerate() {
            let tx = tx.clone();
            std::thread::spawn(move || { let _ = tx.send((i, job())); });
        }
        drop(tx);
        let names = ["媒体库", "继续观看", "最新入库", "收藏", "即将播出"];
        let mut slots: Vec<Option<JobResult>> = (0..5).map(|_| None).collect();
        let deadline = std::time::Instant::now() + Duration::from_secs(11);
        let mut got = 0;
        while got < 5 {
            let remain = deadline.saturating_duration_since(std::time::Instant::now());
            if remain.is_zero() { break; }
            match rx.recv_timeout(remain) {
                Ok((i, r)) => { slots[i] = Some(r); got += 1; }
                Err(_) => break,
            }
        }
        let mut results = slots.into_iter().enumerate().map(|(i, r)| {
            r.unwrap_or_else(|| Err(format!("{}加载超时，已跳过", names[i])))
        });
        let views_r = results.next().unwrap();
        let resume_r = results.next().unwrap();
        let latest_r = results.next().unwrap();
        let favorites_r = results.next().unwrap();
        let upcoming_r = results.next().unwrap();
        let mut warnings = Vec::new();
        let mut take_core = |r: JobResult| match r {
            Ok(v) => v,
            Err(e) => { util::log(&format!("[home] {e}")); warnings.push(e); Vec::new() }
        };
        let views = take_core(views_r);
        let resume = take_core(resume_r);
        let latest = take_core(latest_r);
        let favorites = match favorites_r {
            Ok(v) => v,
            Err(e) => { util::log(&format!("[home] 收藏区块降级为空: {e}")); Vec::new() }
        };
        let upcoming = match upcoming_r {
            Ok(v) => v,
            Err(e) => { util::log(&format!("[home] 即将播出区块降级为空: {e}")); Vec::new() }
        };
        HomeData { views, resume, latest, favorites, upcoming, warnings }
    }

    /// 我的收藏（首页区块 + get_favorites 命令共用）。
    pub fn favorites(&self) -> Result<Vec<ItemDto>, String> {
        let path = format!(
            "/Users/{}/Items?Filters=IsFavorite&Recursive=true&IncludeItemTypes=Movie,Series,Episode&Limit=24&Fields={}",
            self.user_id,
            Self::HOME_FIELDS
        );
        let v = self.get_json_policy(&path, "获取收藏", POLICY_OPTIONAL)?;
        Ok(self.parse_items_envelope(&v))
    }

    /// 即将播出（/Shows/Upcoming，旧服务器可能 404，调用方降级）。
    pub fn upcoming(&self) -> Result<Vec<ItemDto>, String> {
        // 熔断：失败后 10 分钟内不再请求（okemby 必超时/emos 404 曾反复刷日志拖首页）
        use std::collections::HashMap;
        use std::sync::{Mutex, OnceLock};
        use std::time::{Duration, Instant};
        static BREAKER: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
        let breaker = BREAKER.get_or_init(|| Mutex::new(HashMap::new()));
        if let Some(until) = breaker.lock().unwrap().get(&self.base) {
            if *until > Instant::now() {
                return Ok(Vec::new());
            }
        }
        let path = format!(
            "/Shows/Upcoming?UserId={}&Limit=12&Fields={}",
            self.user_id,
            Self::HOME_FIELDS
        );
        match self.get_json_policy(&path, "获取即将播出", POLICY_UPCOMING) {
            Ok(v) => Ok(self.parse_items_envelope(&v)),
            Err(e) => {
                breaker.lock().unwrap()
                    .insert(self.base.clone(), Instant::now() + Duration::from_secs(600));
                util::log("[upcoming] 失败熔断 10 分钟");
                Err(e)
            }
        }
    }

    /// 收藏 / 取消收藏：POST 或 DELETE /Users/{uid}/FavoriteItems/{itemId}。
    pub fn set_favorite(&self, item_id: &str, favorite: bool) -> Result<(), String> {
        let path = format!(
            "/Users/{}/FavoriteItems/{}",
            self.user_id,
            url_encode(item_id)
        );
        if favorite {
            self.request_no_body("POST", &path, "收藏")
        } else {
            self.request_no_body("DELETE", &path, "取消收藏")
        }
    }

    /// 收藏真实写后回读 UserData.IsFavorite；不一致重试写一次，
    /// 仍不一致报错并带回读值，禁止前端乐观假成功。
    pub fn set_favorite_verified(&self, item_id: &str, favorite: bool) -> Result<bool, String> {
        let mut last_read_err = None;
        for attempt in 1..=2 {
            self.set_favorite(item_id, favorite)?;
            let raw = match self.item_raw_with_policy(item_id, "UserData", "回读收藏状态", POLICY_NORMAL) {
                Ok(raw) => raw,
                Err(e) => { last_read_err = Some(e); continue; }
            };
            let user_data = get_ci(&raw, "UserData").cloned().unwrap_or(Value::Null);
            let actual = b(&user_data, "IsFavorite");
            util::log(&format!("[favorite] write attempt={attempt} desired={favorite} readback={actual}"));
            if actual == favorite { return Ok(actual); }
        }
        Err(if last_read_err.is_some() {
            "收藏可能已写入，但状态确认失败，请刷新后查看".to_string()
        } else {
            "收藏写入后回读状态不一致，请刷新后重试".to_string()
        })
    }

    /// DuckLog 收藏身份：电影用自身 TMDB；剧集/单集用剧集 TMDB。
    pub fn favorite_identity(&self, item_id: &str) -> Result<(bool, Option<i64>), String> {
        let raw = self.item_raw_with_policy(
            item_id,
            "ProviderIds,SeriesId,UserData",
            "获取收藏信息",
            POLICY_OPTIONAL,
        )?;
        let item = self.map_item(&raw, None);
        if item.item_type == "Movie" {
            return Ok((false, item.tmdb_id));
        }
        if item.item_type == "Series" {
            return Ok((true, item.tmdb_id));
        }
        if item.item_type == "Episode" {
            if let Some(series_id) = item.series_id {
                let series_raw = self.item_raw_with_policy(
                    &series_id,
                    "ProviderIds,UserData",
                    "获取剧集收藏信息",
                    POLICY_OPTIONAL,
                )?;
                return Ok((true, self.map_item(&series_raw, None).tmdb_id));
            }
        }
        Ok((false, None))
    }

    /// 条目观看状态（0.6.17 切服进度同步）：新鲜拉取，不用列表缓存值。
    pub fn watch_state(&self, item_id: &str) -> Result<WatchState, String> {
        let raw = self.item_raw_with_policy(
            item_id,
            "UserData",
            "获取观看进度",
            POLICY_OPTIONAL,
        )?;
        Ok(watch_state_from_raw(&raw))
    }

    /// 写观看状态：POST /Users/{uid}/Items/{itemId}/UserData（Emby
    /// 官方接口，body 为部分更新，只写给的字段）。个别服务器不认
    /// UserData 接口时，若要标已看退一步走 PlayedItems 标记接口，
    /// 进度写不进也至少已看标记同步过去。
    pub fn write_watch_state(
        &self,
        item_id: &str,
        position_ticks: i64,
        played: bool,
        played_pct: Option<f64>,
    ) -> Result<(), String> {
        let path = format!(
            "/Users/{}/Items/{}/UserData",
            self.user_id,
            url_encode(item_id)
        );
        let mut body = json!({
            "PlaybackPositionTicks": position_ticks.max(0),
            "Played": played,
        });
        if let Some(pct) = played_pct {
            body["PlayedPercentage"] = json!(pct.clamp(0.0, 100.0));
        }
        match self.post_json_policy(&path, &body, "同步观看进度", POLICY_OPTIONAL) {
            Ok(_) => Ok(()),
            Err(e) if played => {
                util::log(&format!("[sync] UserData 写入失败，退走已看标记接口: {e}"));
                let mark = format!(
                    "/Users/{}/PlayedItems/{}",
                    self.user_id,
                    url_encode(item_id)
                );
                self.request_no_body("POST", &mark, "同步已看标记")
            }
            Err(e) => Err(e),
        }
    }

    /// 移除继续观看记录：DELETE PlayedItems 清除播放位置/已播标记。
    pub fn remove_resume(&self, item_id: &str) -> Result<(), String> {
        let path = format!(
            "/Users/{}/PlayedItems/{}",
            self.user_id,
            url_encode(item_id)
        );
        self.request_no_body("DELETE", &path, "移除继续观看")
    }

    pub fn resume(&self) -> Result<Vec<ItemDto>, String> { self.resume_with(POLICY_NORMAL) }
    fn resume_with(&self, policy: ReqPolicy) -> Result<Vec<ItemDto>, String> {
        let path = format!(
            "/Users/{}/Items/Resume?Limit=60&MediaTypes=Video&Fields={}",
            self.user_id,
            Self::HOME_FIELDS
        );
        let v = self.get_json_policy(&path, "获取继续观看", policy)?;
        Ok(self.parse_items_envelope(&v))
    }

    /// 最新入库。先无 ParentId 全局拉（标准 Emby 行为）；emos
    /// （video.1e.lol）实锤回 HTTP 422「parentid should not be empty」，
    /// 此时降级为逐个媒体库带 ParentId 拉、合并去重按 DateCreated
    /// 倒序截断。其他 HTTP 错误（服务器不认 Fields 等）降级裸请求
    /// 小 Limit 重试一次；超时/连不上/登录失效不重试（只会更慢）。
    pub fn latest(&self) -> Result<Vec<ItemDto>, String> { self.latest_with(POLICY_NORMAL) }
    fn latest_with(&self, policy: ReqPolicy) -> Result<Vec<ItemDto>, String> {
        let path = format!(
            "/Users/{}/Items/Latest?Limit=36&Fields={}",
            self.user_id,
            Self::LATEST_FIELDS
        );
        match self.get_json_req(&path, "获取最近添加", policy) {
            Ok(v) => Ok(self.parse_items_envelope(&v)),
            Err(e) => match latest_degrade(&e) {
                LatestDegrade::PerView => {
                    util::log(&format!(
                        "[latest] 全局 Latest 被拒（{}），降级逐库带 ParentId 拉",
                        e.detail
                    ));
                    self.latest_per_view(policy)
                }
                LatestDegrade::BareRetry => {
                    // goemby 类服务器 Latest 接口直接 500，裸重试也 500；
                    // 改走通用 Items 按入库时间倒序，效果等同最近添加。
                    util::log(&format!(
                        "[latest] Latest 接口失败（{}），降级 Items 按 DateCreated 倒序",
                        e.detail
                    ));
                    let path = format!(
                        "/Users/{}/Items?SortBy=DateCreated&SortOrder=Descending&Recursive=true&IncludeItemTypes=Movie,Episode&Limit=36&Fields={}",
                        self.user_id,
                        Self::LATEST_FIELDS
                    );
                    match self.get_json(&path, "获取最近添加") {
                        Ok(v) => Ok(self.parse_items_envelope(&v)),
                        Err(_) => Err(e.user),
                    }
                }
                LatestDegrade::None => Err(e.user),
            },
        }
    }

    /// 逐库 Latest：先拿 Views 的库 id（首页 Views 请求与此独立，
    /// 只有 422 的服务器才多付这一次），每库带 ParentId 拉，
    /// 并发上限 3；单库失败只记日志跳过，全失败才报错。
    fn latest_per_view(&self, policy: ReqPolicy) -> Result<Vec<ItemDto>, String> {
        let views = self.views_with(policy)?;
        let view_ids: Vec<String> = views.iter().map(|v| v.id.clone()).collect();
        if view_ids.is_empty() {
            util::log("[latest] 逐库降级但媒体库为空，返回空");
            return Ok(Vec::new());
        }
        let per_view_limit = latest_per_view_limit(view_ids.len());
        util::log(&format!(
            "[latest] 逐库拉取 {} 个库，每库 Limit={per_view_limit}",
            view_ids.len()
        ));
        type JobResult = Result<Vec<Value>, String>;
        let started = std::time::Instant::now();
        let jobs: Vec<Box<dyn FnOnce() -> JobResult + Send>> = view_ids
            .iter()
            .map(|view_id| {
                let c = self.clone();
                let view_id = view_id.clone();
                Box::new(move || {
                    if started.elapsed() > Duration::from_secs(8) {
                        return Err("逐库最近添加超过总截止，已跳过".to_string());
                    }
                    let path = format!(
                        "/Users/{}/Items/Latest?ParentId={}&Limit={}&Fields={}",
                        c.user_id,
                        url_encode(&view_id),
                        per_view_limit,
                        Self::LATEST_FIELDS
                    );
                    let v = c.get_json_policy(&path, "获取最近添加", policy)?;
                    Ok(raw_items(&v))
                }) as Box<dyn FnOnce() -> JobResult + Send>
            })
            .collect();
        let mut raw: Vec<Value> = Vec::new();
        let mut first_err: Option<String> = None;
        let mut ok_views = 0usize;
        for (view_id, result) in view_ids.iter().zip(run_bounded_pool(jobs, 6)) {
            match result {
                Ok(items) => {
                    ok_views += 1;
                    raw.extend(items);
                }
                Err(e) => {
                    util::log(&format!("[latest] 库 {view_id} Latest 失败，跳过: {e}"));
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
            }
        }
        if ok_views == 0 {
            return Err(first_err.unwrap_or_else(|| "获取最近添加失败，请稍后重试".to_string()));
        }
        let merged = merge_latest_raw(raw, 36);
        util::log(&format!(
            "[latest] 逐库合并完成：{ok_views}/{} 库成功，合并去重后 {} 条",
            view_ids.len(),
            merged.len()
        ));
        Ok(merged.iter().map(|item| self.map_item(item, None)).collect())
    }

    pub fn items(
        &self,
        parent_id: &str,
        start: i64,
        limit: i64,
        sort: Option<&str>,
        library_hint: Option<&str>,
        kind: Option<&str>,
    ) -> Result<(Vec<ItemDto>, i64), String> {
        let (sort_by, sort_order) = map_sort(sort);
        let lim = limit.clamp(1, 500);
        let st = start.max(0);
        let standard = format!(
            "/Users/{}/Items?ParentId={}&StartIndex={}&Limit={}&SortBy={}&SortOrder={}&Recursive=false&Fields={}",
            self.user_id, url_encode(parent_id), st, lim, sort_by, sort_order, Self::FIELDS
        );
        // 查询形态按类型分流 + 500 降级链（标准参数重试）：
        // playlists 库：IncludeItemTypes=Playlist；单个 Playlist：/Playlists/{id}/Items
        let attempts: Vec<String> = match kind {
            Some("playlists") => vec![
                format!("/Users/{}/Items?ParentId={}&IncludeItemTypes=Playlist&Recursive=true&StartIndex={}&Limit={}&Fields={}",
                    self.user_id, url_encode(parent_id), st, lim, Self::FIELDS),
                format!("/Users/{}/Items?IncludeItemTypes=Playlist&Recursive=true&StartIndex={}&Limit={}&Fields={}",
                    self.user_id, st, lim, Self::FIELDS),
                standard.clone(),
            ],
            Some("Playlist") => vec![
                format!("/Playlists/{}/Items?UserId={}&StartIndex={}&Limit={}&Fields={}",
                    url_encode(parent_id), self.user_id, st, lim, Self::FIELDS),
                standard.clone(),
            ],
            _ => vec![
                standard,
                format!("/Users/{}/Items?ParentId={}&StartIndex={}&Limit={}&SortBy=SortName&SortOrder=Ascending&Recursive=false&Fields={}",
                    self.user_id, url_encode(parent_id), st, lim, Self::FIELDS),
                format!("/Users/{}/Items?ParentId={}&StartIndex={}&Limit={}&Fields={}",
                    self.user_id, url_encode(parent_id), st, lim, Self::FIELDS),
            ],
        };
        let mut last_err = String::new();
        for (attempt_idx, path) in attempts.iter().enumerate() {
            match self.get_json(path, "获取列表") {
                Ok(v) => {
                    let total = i64::max(i(&v, "TotalRecordCount").unwrap_or(0), 0);
                    let items = arr(&v, "Items").iter()
                        .map(|item| self.map_item(item, library_hint)).collect::<Vec<_>>();
                    let total = if total == 0 { items.len() as i64 } else { total };
                    return Ok((items, total));
                }
                Err(e) => {
                    util::log(&format!("[items] 第{}种查询形态失败 kind={kind:?}: {e}", attempt_idx + 1));
                    last_err = e;
                }
            }
        }
        if matches!(kind, Some("playlists") | Some("Playlist")) {
            Err("打开播放列表失败：该服务器不支持播放列表浏览".to_string())
        } else {
            Err(last_err)
        }
    }

    pub fn search(&self, query: &str) -> Result<Vec<ItemDto>, String> {
        self.search_with(query, POLICY_NORMAL)
    }

    fn search_with(&self, query: &str, policy: ReqPolicy) -> Result<Vec<ItemDto>, String> {
        // 分类型各查一轮（beta.6 搜索漏服）：单查 Limit=60 时单集
        // 命中多的服会把剧集/电影挤出前 60，整服像没结果。
        // Movie,Series 与 Episode 分开限额合并，按 id 去重；
        // 一路失败另一路仍出结果，两路都失败才报错。
        let mut out: Vec<ItemDto> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut last_err: Option<String> = None;
        let mut any_ok = false;
        for types in ["Movie,Series", "Episode"] {
            let path = format!(
                "/Users/{}/Items?SearchTerm={}&Recursive=true&IncludeItemTypes={}&Limit=100&Fields={}",
                self.user_id,
                url_encode(query),
                types,
                Self::FIELDS
            );
            match self.get_json_policy(&path, "搜索", policy) {
                Ok(v) => {
                    any_ok = true;
                    for item in arr(&v, "Items") {
                        let dto = self.map_item(item, None);
                        if seen.insert(dto.id.clone()) {
                            out.push(dto);
                        }
                    }
                }
                Err(e) => last_err = Some(e),
            }
        }
        if any_ok {
            Ok(out)
        } else {
            Err(last_err.unwrap_or_else(|| "搜索失败".to_string()))
        }
    }

    /// 单条目请求带 Trickplay 字段兼容降级：老 Emby 不认 Trickplay
    /// 这个 Fields 枚举值时可能整请求报错，降级去掉它重试一次
    /// （trickplay 解析自动走 BIF 回退），详情/播放不能因此挂掉。
    /// 超时/连不上/登录失效不重试（重试只会更慢）。
    fn item_raw_with_fields(
        &self,
        item_id: &str,
        fields: &str,
        action: &str,
    ) -> Result<Value, String> {
        self.item_raw_with_policy(item_id, fields, action, POLICY_LONG)
    }

    fn item_raw_with_policy(
        &self,
        item_id: &str,
        fields: &str,
        action: &str,
        policy: ReqPolicy,
    ) -> Result<Value, String> {
        let path = format!(
            "/Users/{}/Items/{}?Fields={}",
            self.user_id,
            url_encode(item_id),
            fields
        );
        match self.get_json_policy(&path, action, policy) {
            Ok(v) => Ok(v),
            Err(e) => {
                if !fields.contains("Trickplay")
                    || e.contains("超时")
                    || e.contains("无法连接")
                    || e.contains("登录已失效")
                {
                    return Err(e);
                }
                util::log(&format!(
                    "[item] 带 Trickplay 字段请求失败，降级去掉重试: {e}"
                ));
                let fallback_fields = fields.replace(",Trickplay", "");
                let fallback_path = format!(
                    "/Users/{}/Items/{}?Fields={}",
                    self.user_id,
                    url_encode(item_id),
                    fallback_fields
                );
                self.get_json_policy(&fallback_path, action, policy)
            }
        }
    }

    pub fn detail_raw(&self, item_id: &str) -> Result<Value, String> {
        self.item_raw_with_fields(item_id, Self::DETAIL_FIELDS, "获取详情")
    }

    /// 播放前条目信息（瘦身版，见 PLAY_FIELDS）。
    pub fn play_item_raw(&self, item_id: &str) -> Result<Value, String> {
        self.item_raw_with_fields(item_id, Self::PLAY_FIELDS, "获取播放信息")
    }

    /// 剧集实际集数探针（0.6.19 空壳过滤）：只拉 1 集看总数，
    /// 不信条目自报计数（空壳条目常带 TMDB 元数据但无集入库）。
    /// 返回 None = 探针失败（调用方按不可校验处理，不显示）。
    fn series_episode_total(&self, series_id: &str) -> Option<i64> {
        let path = format!(
            "/Shows/{}/Episodes?UserId={}&Limit=1&Fields=UserData",
            url_encode(series_id),
            self.user_id
        );
        let v = self
            .get_json_policy(&path, "校验剧集集数", POLICY_OPTIONAL)
            .ok()?;
        if let Some(total) = i(&v, "TotalRecordCount") {
            return Some(total.max(0));
        }
        // 个别服务器不回 TotalRecordCount：有条目即至少 1 集
        Some(if arr(&v, "Items").is_empty() { 0 } else { 1 })
    }

    /// 本服的同资源版本（0.6.10）：短超时搜索 + 匹配 + 拉媒体源概要。
    /// 电影/单集同服多条目（多版本分开入库）最多回 3 条；剧集回 1 条，
    /// 媒体源取当前季集那一集的。
    /// 0.6.19 空壳过滤：剧集校验实际集数>0、电影/单集校验媒体源存在，
    /// 空壳（只有 TMDB 条目、无集/无源）直接不显示；候选逐个校验，
    /// 前一个是空壳不挡后面的真实版本。
    pub fn other_versions(
        &self,
        server_id: &str,
        server_name: &str,
        id: &VersionIdentity,
    ) -> Result<Vec<OtherVersionDto>, String> {
        let query = if id.item_type == "Episode" {
            id.series_name.as_deref().unwrap_or(&id.name)
        } else {
            &id.name
        };
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        let candidates = self.search_with(query, POLICY_OPTIONAL)?;
        let mut matched: Vec<(&ItemDto, &'static str)> = candidates
            .iter()
            .filter_map(|c| version_match_kind(id, c).map(|k| (c, k)))
            .collect();
        // TMDB 精确排前
        matched.sort_by_key(|(_, k)| if *k == "tmdb" { 0 } else { 1 });
        let want = if id.item_type == "Series" { 1 } else { 3 };
        // 剧集：同批搜索结果里找当前季集，取它的媒体源/续播。
        // 只认属于某个候选剧集的单集（series_id 对得上或服务器不给
        // series_id 时按剧名），避免别的剧同名集串进来。
        let ep_match = if id.item_type == "Series" {
            candidates.iter().find(|c| {
                episode_matches_identity(id, c)
                    && matched.iter().any(|(m, _)| {
                        c.series_id.as_deref().is_none_or(|sid| sid == m.id)
                    })
            })
        } else {
            None
        };
        let mut out: Vec<OtherVersionDto> = Vec::new();
        let started = std::time::Instant::now();
        // 逐个校验候选（上限 10 个 + 7s 时间预算防慢服拖死），攒够 want 条真实版本为止
        for (cand, kind) in matched.into_iter().take(10) {
            if out.len() >= want {
                break;
            }
            if started.elapsed() > Duration::from_secs(7) {
                util::log("[versions] 其他版本详情拉取超过 7s，跳过剩余候选");
                break;
            }
            let ep_for_cand = ep_match.filter(|ep| {
                ep.series_id.as_deref().is_none_or(|sid| sid == cand.id)
            });
            let (src_item, resume_ticks, progress_pct) = match (id.item_type.as_str(), ep_for_cand) {
                ("Series", Some(ep)) => (ep, ep.resume_ticks, ep.progress_pct),
                _ => (cand, cand.resume_ticks, cand.progress_pct),
            };
            let sync_item_id = if id.item_type == "Series" {
                ep_for_cand.map(|ep| ep.id.clone())
            } else {
                Some(cand.id.clone())
            };
            let (sources, source_error) = if id.item_type == "Series" && ep_for_cand.is_none() {
                (Vec::new(), false)
            } else {
                match self.item_raw_with_policy(
                    &src_item.id,
                    Self::DETAIL_FIELDS,
                    "获取版本信息",
                    POLICY_OPTIONAL,
                ) {
                    Ok(raw) => (self.map_detail(&raw).media_sources, false),
                    Err(e) => {
                        util::log(&format!(
                            "[versions] {server_name} 版本媒体源拉取失败: {e}"
                        ));
                        (Vec::new(), true)
                    }
                }
            };
            // 空壳过滤：剧集查实际集数（当前集有源可免查），
            // 电影/单集看媒体源；校验不过不进列表。
            let episode_total = if id.item_type == "Series" && sources.is_empty() {
                self.series_episode_total(&cand.id)
            } else {
                None
            };
            if !version_is_playable(
                &id.item_type,
                episode_total,
                id.item_type == "Series" && !sources.is_empty(),
                sources.len(),
            ) {
                util::log(&format!(
                    "[versions] {server_name} 空壳版本已过滤 type={} item={} episode_total={episode_total:?} sources={} source_error={source_error}",
                    id.item_type, cand.id, sources.len()
                ));
                continue;
            }
            out.push(OtherVersionDto {
                server_id: server_id.to_string(),
                server_name: server_name.to_string(),
                item_id: cand.id.clone(),
                name: cand.name.clone(),
                item_type: cand.item_type.clone(),
                year: cand.year,
                match_kind: kind.to_string(),
                season_number: id.season_number,
                episode_number: id.episode_number,
                resume_ticks,
                progress_pct,
                played: src_item.played,
                sync_item_id,
                sources,
                source_error,
            });
        }
        // 只有单集命中、剧集条目没搜到：也给一行（点进去是单集详情），
        // 同样要校验媒体源存在，空壳单集不显示。
        if out.is_empty() && id.item_type == "Series" {
            if let Some(ep) = ep_match {
                let (sources, source_error) = match self.item_raw_with_policy(
                    &ep.id,
                    Self::DETAIL_FIELDS,
                    "获取版本信息",
                    POLICY_OPTIONAL,
                ) {
                    Ok(raw) => (self.map_detail(&raw).media_sources, false),
                    Err(_) => (Vec::new(), true),
                };
                if version_is_playable("Episode", None, false, sources.len()) {
                    out.push(OtherVersionDto {
                        server_id: server_id.to_string(),
                        server_name: server_name.to_string(),
                        item_id: ep.id.clone(),
                        name: ep.series_name.clone().unwrap_or_else(|| ep.name.clone()),
                        item_type: "Episode".to_string(),
                        year: ep.year,
                        match_kind: "title".to_string(),
                        season_number: id.season_number,
                        episode_number: id.episode_number,
                        resume_ticks: ep.resume_ticks,
                        progress_pct: ep.progress_pct,
                        played: ep.played,
                        sync_item_id: Some(ep.id.clone()),
                        sources,
                        source_error,
                    });
                } else {
                    util::log(&format!(
                        "[versions] {server_name} 空壳单集版本已过滤 item={}",
                        ep.id
                    ));
                }
            }
        }
        Ok(out)
    }

    pub fn seasons(&self, series_id: &str) -> Result<Vec<ItemDto>, String> {
        let path = format!(
            "/Shows/{}/Seasons?UserId={}&Fields={}",
            url_encode(series_id),
            self.user_id,
            Self::FIELDS
        );
        let v = self.get_json(&path, "获取季列表")?;
        Ok(arr(&v, "Items")
            .iter()
            .map(|item| self.map_item(item, None))
            .collect())
    }

    pub fn episodes_raw(&self, series_id: &str, season_id: &str) -> Result<Vec<Value>, String> {
        let path = format!(
            "/Shows/{}/Episodes?SeasonId={}&UserId={}&Fields={}",
            url_encode(series_id),
            url_encode(season_id),
            self.user_id,
            Self::FIELDS
        );
        let v = self.get_json(&path, "获取集列表")?;
        Ok(arr(&v, "Items").into_iter().cloned().collect())
    }

    // ---- 播放 ------------------------------------------------------------

    pub fn playback_info(
        &self,
        item_id: &str,
        media_source_id: Option<&str>,
        start_ticks: i64,
    ) -> Result<Value, String> {
        let mut body = json!({
            "UserId": self.user_id,
            "MaxStreamingBitrate": 200_000_000,
            "StartTimeTicks": start_ticks.max(0),
            "EnableDirectPlay": true,
            "EnableDirectStream": true,
            "EnableTranscoding": true,
            "AllowVideoStreamCopy": true,
            "AllowAudioStreamCopy": true,
            "DeviceProfile": device_profile(),
        });
        if let Some(msid) = media_source_id {
            body["MediaSourceId"] = json!(msid);
        }
        let path = format!(
            "/Items/{}/PlaybackInfo?UserId={}",
            url_encode(item_id),
            self.user_id
        );
        self.post_json_policy(&path, &body, "获取播放信息", POLICY_LONG)
    }

    /// 由 PlaybackInfo 选源并生成播放 URL 候选链（0.2.3）。
    ///
    /// 候选顺序（服务器给的地址优先，自拼兜底）：
    /// ① DirectStreamUrl（相对拼 base、绝对直用；已含 api_key 不重复拼）
    /// ② TranscodingUrl（同上）
    /// ③ Path 若是 http(s) 直链（原样用，不加 api_key，可能是外部签名直链）
    /// ④ 自拼 /Videos/{id}/stream.{container}?Static=true&api_key=...
    ///    MediaSourceId 带 _null 后缀时再追加一条去掉后缀的自拼候选。
    ///
    /// 背景：0.2.2 真机 emos（video.1e.lol，非真 Emby）SupportsDirectPlay
    /// 为真时优先自拼 stream URL，服务器不认自拼形态回 HTTP 404，
    /// 而 PlaybackInfo 给的 DirectStreamUrl 被跳过了。mpv 打开失败
    /// （stderr HTTP 404/403）时由 mpv 层按候选链顺序换下一种形态重试。
    /// 不再按 SupportsDirectPlay/DirectStream 布尔门控候选：服务器既然
    /// 给了地址就先试它；自拼永远排最后兜底。
    pub fn resolve_stream(
        &self,
        item_id: &str,
        info: &Value,
        media_source_id: Option<&str>,
    ) -> Result<ResolvedStream, String> {
        let sources = arr(info, "MediaSources");
        if sources.is_empty() {
            return Err("服务器未返回可播放的媒体源".to_string());
        }
        let play_session_id = s(info, "PlaySessionId");
        // 选源：指定 id 优先；否则 DirectPlay > DirectStream > 有
        // DirectStreamUrl/TranscodingUrl > 第一个
        let chosen: &Value = if let Some(want) = media_source_id {
            sources
                .iter()
                .find(|ms| s(ms, "Id").as_deref() == Some(want))
                .copied()
                .unwrap_or(sources[0])
        } else {
            sources
                .iter()
                .find(|ms| b(ms, "SupportsDirectPlay"))
                .or_else(|| sources.iter().find(|ms| b(ms, "SupportsDirectStream")))
                .or_else(|| {
                    sources.iter().find(|ms| {
                        s(ms, "DirectStreamUrl").is_some()
                            || s(ms, "TranscodingUrl").is_some()
                    })
                })
                .copied()
                .unwrap_or(sources[0])
        };
        // MediaSourceId 原样保留服务器返回值（emos 实测为
        // "9mnkqg5kmn2r_null" 形态；本代码从不拼接 _null，map_media_source
        // 与此处都只是 s(ms,"Id") 原样读）。上报（Playing/Progress/Stopped）
        // 必须用原样值；只有自拼 URL 时才额外试去掉 _null 后缀的形态。
        let ms_id = s(chosen, "Id");
        let duration_sec = i(chosen, "RunTimeTicks")
            .map(|t| t as f64 / 10_000_000.0)
            .unwrap_or(0.0);
        let dto = map_media_source(chosen);
        let width = dto.width.unwrap_or(0);

        let mut candidates: Vec<StreamCandidate> = Vec::new();
        let mut push = |kind: &'static str, play_method: &'static str, url: String| {
            // 同一 URL 不重复进链（DirectStreamUrl 与 Path 相同等情形，
            // 比较时忽略 api_key 参数差异），保证重试永不重复同一地址。
            if !candidates
                .iter()
                .any(|c| url_dedup_key(&c.url) == url_dedup_key(&url))
            {
                candidates.push(StreamCandidate {
                    kind: kind.to_string(),
                    play_method: play_method.to_string(),
                    url,
                });
            }
        };

        if let Some(rel) = s(chosen, "DirectStreamUrl") {
            let url = self.with_api_key(join_server_url(&self.base, &rel));
            push("DirectStreamUrl", "DirectStream", url);
        }
        if let Some(rel) = s(chosen, "TranscodingUrl") {
            let url = self.with_api_key(join_server_url(&self.base, &rel));
            push("TranscodingUrl", "Transcode", url);
        }
        if let Some(path) = s(chosen, "Path") {
            if path.starts_with("http://") || path.starts_with("https://") {
                push("Path", "DirectPlay", path);
            }
        }
        // 自拼兜底：原样 MediaSourceId 一条；带 _null 后缀再加去后缀一条
        let container = s(chosen, "Container").unwrap_or_else(|| "mkv".to_string());
        let self_built = |msid: Option<&str>| {
            let mut url = format!(
                "{}/Videos/{}/stream.{}?Static=true&api_key={}",
                self.base,
                url_encode(item_id),
                container,
                self.token
            );
            if let Some(id) = msid {
                url.push_str(&format!("&MediaSourceId={}", url_encode(id)));
            }
            if let Some(psid) = &play_session_id {
                url.push_str(&format!("&PlaySessionId={}", url_encode(psid)));
            }
            url
        };
        push("SelfBuilt", "DirectPlay", self_built(ms_id.as_deref()));
        if let Some(stripped) = ms_id.as_deref().and_then(strip_null_suffix) {
            push(
                "SelfBuiltStripNull",
                "DirectPlay",
                self_built(Some(stripped)),
            );
        }

        // 日志只记形态与脱敏 URL（api_key 值不进日志）
        let kinds: Vec<&str> = candidates.iter().map(|c| c.kind.as_str()).collect();
        util::log(&format!(
            "[emby] 播放候选链 {} 种: [{}]，先试 {} 流={}",
            candidates.len(),
            kinds.join(" > "),
            candidates[0].kind,
            util::redact_url(&candidates[0].url)
        ));
        Ok(ResolvedStream {
            candidates,
            media_source_id: ms_id,
            duration_sec,
            video_width: width,
        })
    }

    fn with_api_key(&self, url: String) -> String {
        // 已含 api_key（大小写不敏感）不重复拼，服务器给的签名原样保留
        if url.to_ascii_lowercase().contains("api_key=") {
            url
        } else if url.contains('?') {
            format!("{url}&api_key={}", self.token)
        } else {
            format!("{url}?api_key={}", self.token)
        }
    }

    // ---- 进度上报 ----------------------------------------------------------

    pub fn report_playing(
        &self,
        item_id: &str,
        media_source_id: Option<&str>,
        play_session_id: Option<&str>,
        play_method: &str,
        position_ticks: i64,
    ) {
        let body = json!({
            "ItemId": item_id,
            "MediaSourceId": media_source_id,
            "PlaySessionId": play_session_id,
            "PositionTicks": position_ticks.max(0),
            "CanSeek": true,
            "IsPaused": false,
            "PlayMethod": play_method,
        });
        if let Err(e) = self.post_json("/Sessions/Playing", &body, "上报播放开始") {
            util::log(&format!("[emby] 上报播放开始失败: {e}"));
        }
    }

    pub fn report_progress(
        &self,
        item_id: &str,
        media_source_id: Option<&str>,
        play_session_id: Option<&str>,
        play_method: &str,
        position_ticks: i64,
        is_paused: bool,
    ) {
        let body = json!({
            "ItemId": item_id,
            "MediaSourceId": media_source_id,
            "PlaySessionId": play_session_id,
            "PositionTicks": position_ticks.max(0),
            "CanSeek": true,
            "IsPaused": is_paused,
            "PlayMethod": play_method,
            "EventName": if is_paused { "pause" } else { "timeupdate" },
        });
        if let Err(e) = self.post_json("/Sessions/Playing/Progress", &body, "上报播放进度") {
            eprintln!("[emby] {e}");
        }
    }

    pub fn report_stopped(
        &self,
        item_id: &str,
        media_source_id: Option<&str>,
        play_session_id: Option<&str>,
        position_ticks: i64,
    ) {
        let body = json!({
            "ItemId": item_id,
            "MediaSourceId": media_source_id,
            "PlaySessionId": play_session_id,
            "PositionTicks": position_ticks.max(0),
        });
        if let Err(e) = self.post_json("/Sessions/Playing/Stopped", &body, "上报播放停止") {
            eprintln!("[emby] {e}");
        }
    }
}

/// 一条播放 URL 候选：kind 是形态名（日志/重试用），
/// play_method 是上报 Emby 的 PlayMethod。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamCandidate {
    /// "DirectStreamUrl" | "TranscodingUrl" | "Path" | "SelfBuilt"
    /// | "SelfBuiltStripNull"
    pub kind: String,
    /// "DirectPlay" | "DirectStream" | "Transcode"
    pub play_method: String,
    pub url: String,
}

/// resolve_stream 结果：候选链（至少一条）+ 选源信息。
/// media_source_id 为服务器原样返回的 Id（可能带 _null 后缀），
/// 上报用它，不要改写。
pub struct ResolvedStream {
    pub candidates: Vec<StreamCandidate>,
    pub media_source_id: Option<String>,
    pub duration_sec: f64,
    pub video_width: i64,
}

/// MediaSourceId 的 _null 后缀剥离（纯逻辑）：emos 返回的 Id 实测为
/// "<id>_null" 形态（服务器原样返回，本代码从不拼接）。自拼 URL 时
/// 额外试去后缀形态；上报仍用原样值。无后缀/剥完为空返回 None。
/// 候选去重键：去掉 query 里的 api_key 参数后比较
/// （DirectStreamUrl 补了 api_key、Path 没补，指向同一资源只试一次）。
pub fn url_dedup_key(url: &str) -> String {
    match url.split_once('?') {
        None => url.to_string(),
        Some((base, query)) => {
            let kept: Vec<&str> = query
                .split('&')
                .filter(|pair| {
                    !pair
                        .split('=')
                        .next()
                        .unwrap_or("")
                        .eq_ignore_ascii_case("api_key")
                })
                .collect();
            if kept.is_empty() {
                base.to_string()
            } else {
                format!("{base}?{}", kept.join("&"))
            }
        }
    }
}

pub fn strip_null_suffix(id: &str) -> Option<&str> {
    id.strip_suffix("_null").filter(|s| !s.is_empty())
}

/// DeviceProfile：声明 mpv 的直放能力，尽量让服务器走 DirectPlay/DirectStream，
/// 转码只作兜底。容器/编码覆盖 mkv/hevc/h264/av1/aac/flac/ass 等。
pub fn device_profile() -> Value {
    json!({
        "Name": CLIENT_NAME,
        "MaxStreamingBitrate": 200_000_000,
        "MaxStaticBitrate": 200_000_000,
        "MusicStreamingTranscodingBitrate": 320_000,
        "DirectPlayProfiles": [
            {
                "Container": "mkv,mp4,m4v,avi,mov,wmv,flv,ts,m2ts,mts,webm,mpg,mpeg,rmvb,iso",
                "Type": "Video",
                "VideoCodec": "h264,hevc,av1,vp9,vp8,mpeg4,mpeg2video,vc1,wmv3,rv40",
                "AudioCodec": "aac,mp3,flac,opus,vorbis,ac3,eac3,dts,truehd,pcm,alac,wma,mp2"
            },
            {
                "Container": "mp3,flac,aac,ogg,opus,wav,m4a,ape,dsf",
                "Type": "Audio"
            }
        ],
        "TranscodingProfiles": [
            {
                "Container": "ts",
                "Type": "Video",
                "VideoCodec": "h264",
                "AudioCodec": "aac,mp3",
                "Protocol": "hls",
                "Context": "Streaming",
                "MaxAudioChannels": "2",
                "MinSegments": 1,
                "BreakOnNonKeyFrames": true
            }
        ],
        "SubtitleProfiles": [
            { "Format": "ass", "Method": "Embed" },
            { "Format": "ssa", "Method": "Embed" },
            { "Format": "srt", "Method": "Embed" },
            { "Format": "subrip", "Method": "Embed" },
            { "Format": "vtt", "Method": "Embed" },
            { "Format": "pgs", "Method": "Embed" },
            { "Format": "pgssub", "Method": "Embed" },
            { "Format": "dvdsub", "Method": "Embed" },
            { "Format": "ass", "Method": "External" },
            { "Format": "srt", "Method": "External" },
            { "Format": "vtt", "Method": "External" }
        ],
        "CodecProfiles": [],
        "ResponseProfiles": []
    })
}

/// 前端 sort 字符串 -> Emby SortBy/SortOrder。未知值原样透传给 SortBy。
fn map_sort(sort: Option<&str>) -> (String, String) {
    match sort.unwrap_or("").trim().to_ascii_lowercase().as_str() {
        "" | "name" | "sortname" => ("SortName".into(), "Ascending".into()),
        "date" | "date_added" | "dateadded" | "added" => ("DateCreated".into(), "Descending".into()),
        "rating" => ("CommunityRating".into(), "Descending".into()),
        "year" | "premiere" => ("PremiereDate".into(), "Descending".into()),
        "date_played" | "played" => ("DatePlayed".into(), "Descending".into()),
        _ => ("SortName".into(), "Ascending".into()), // 未知 sort 不透传：SortBy=date 小写曾触发 bangumi SQLite 500
    }
}

/// 最小 URL 编码（query 值 / 路径段）：保留 RFC3986 unreserved，其余 %XX。
pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_block_detection() {
        assert!(is_gateway_block(403, "<html><head><title>403 Forbidden</title></head><body><center><h1>403 Forbidden</h1></center><hr><center>nginx</center></body></html>"));
        assert!(is_gateway_block(403, "Attention Required! | Cloudflare"));
        assert!(!is_gateway_block(403, "Access denied"));
        assert!(!is_gateway_block(401, "<html>nginx</html>"));
    }

    #[test]
    fn normalize_bare_host_port() {
        assert_eq!(
            normalize_address("192.168.1.10:8096").unwrap(),
            "http://192.168.1.10:8096/emby"
        );
        assert_eq!(
            normalize_address("  emby.example.com  ").unwrap(),
            "https://emby.example.com/emby"
        );
    }

    #[test]
    #[test]
    fn address_candidates_both_forms() {
        assert_eq!(
            address_candidates("plusjp1.younoyes.com:443").unwrap(),
            vec![
                "https://plusjp1.younoyes.com:443/emby".to_string(),
                "https://plusjp1.younoyes.com:443".to_string(),
            ]
        );
        assert_eq!(
            address_candidates("https://host/emby").unwrap(),
            vec![
                "https://host/emby".to_string(),
                "https://host".to_string(),
            ]
        );
        assert_eq!(
            address_candidates("https://host/proxy").unwrap(),
            vec![
                "https://host/proxy/emby".to_string(),
                "https://host/proxy".to_string(),
            ]
        );
    }

    #[test]
    fn normalize_https_and_trailing_slash() {
        assert_eq!(
            normalize_address("https://emby.example.com/").unwrap(),
            "https://emby.example.com/emby"
        );
        assert_eq!(
            normalize_address("HTTPS://emby.example.com:8920").unwrap(),
            "https://emby.example.com:8920/emby"
        );
    }

    #[test]
    fn normalize_no_duplicate_emby() {
        assert_eq!(
            normalize_address("https://host/emby").unwrap(),
            "https://host/emby"
        );
        assert_eq!(
            normalize_address("https://host/emby/").unwrap(),
            "https://host/emby"
        );
        assert_eq!(
            normalize_address("http://host:8096/emby///").unwrap(),
            "http://host:8096/emby"
        );
    }

    #[test]
    fn normalize_keeps_reverse_proxy_path() {
        assert_eq!(
            normalize_address("https://host/proxy/emby").unwrap(),
            "https://host/proxy/emby"
        );
        // 反代路径不以 /emby 结尾时在其后补 /emby
        assert_eq!(
            normalize_address("https://host/my-emby").unwrap(),
            "https://host/my-emby/emby"
        );
    }

    #[test]
    fn normalize_rejects_bad_input() {
        assert!(normalize_address("").is_err());
        assert!(normalize_address("ftp://host").is_err());
        assert!(normalize_address("https:///emby").is_err());
    }

    #[test]
    fn join_relative_urls() {
        let base = "https://host/emby";
        assert_eq!(
            join_server_url(base, "/Videos/1/stream?x=1"),
            "https://host/emby/Videos/1/stream?x=1"
        );
        // 已带 /emby 前缀不重复
        assert_eq!(
            join_server_url(base, "/emby/Videos/1/stream"),
            "https://host/emby/Videos/1/stream"
        );
        // 绝对 URL 原样
        assert_eq!(
            join_server_url(base, "https://cdn.example/v.mkv"),
            "https://cdn.example/v.mkv"
        );
        // 反代前缀
        assert_eq!(
            join_server_url("https://host/proxy/emby", "/Videos/1/stream"),
            "https://host/proxy/emby/Videos/1/stream"
        );
    }

    #[test]
    fn anime_detection() {
        assert!(detect_anime(&["Animation".into()], None));
        assert!(detect_anime(&["anime".into()], None));
        assert!(detect_anime(&["动画".into()], None));
        assert!(detect_anime(&["Drama".into()], Some("动画电影")));
        assert!(!detect_anime(&["Drama".into(), "Action".into()], Some("电影")));
    }

    #[test]
    fn auth_header_is_ascii_and_well_formed() {
        // 防回归：header 值含非 ASCII 会被 ureq 拒（Bad Header），登录直接失败。
        for token in [None, Some("abc123")] {
            let h = auth_header("nep-emby-0123456789abcdef", token);
            assert!(h.is_ascii(), "auth header must be ASCII: {h}");
            assert!(h.starts_with("MediaBrowser Client=\"YiEmby\", Device=\"Windows PC\", DeviceId=\"nep-emby-0123456789abcdef\", Version=\""));
        }
        assert!(CLIENT_NAME.is_ascii());
        assert!(CLIENT_VERSION.is_ascii());
    }

    fn test_client() -> EmbyClient {
        EmbyClient {
            base: "https://video.example.com/emby".into(),
            token: "tok".into(),
            user_id: "u1".into(),
            device_id: "dev".into(),
            agent: make_agent(),
        }
    }

    #[test]
    fn parse_latest_bare_array_shape() {
        // 真实 Emby Items/Latest 返回裸数组
        let v: Value = serde_json::from_str(r#"[
            {"Id":"1","Name":"电影A","Type":"Movie","ProductionYear":2024,
             "CommunityRating":8.5,"RunTimeTicks":54000000000,
             "ImageTags":{"Primary":"tag1"},"BackdropImageTags":["bd1"],
             "ProviderIds":{"Tmdb":"603"},"Genres":["Drama"]},
            {"Id":"2","Name":"剧B S01E02","Type":"Episode","SeriesName":"剧B",
             "ParentIndexNumber":1,"IndexNumber":2}
        ]"#).unwrap();
        let items = test_client().parse_items_envelope(&v);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].name, "电影A");
        assert_eq!(items[0].tmdb_id, Some(603));
        assert!(items[0].poster_url.as_deref().unwrap().contains("/Items/1/Images/Primary"));
        // 无 UserData 不崩，进度为空
        assert_eq!(items[1].progress_pct, None);
        assert_eq!(items[1].season_number, Some(1));
    }

    #[test]
    fn parse_resume_and_views_envelope_shape() {
        // Resume/Views 返回 {Items:[...], TotalRecordCount:n}
        let resume: Value = serde_json::from_str(r#"{"Items":[
            {"Id":"9","Name":"看到一半","Type":"Movie","RunTimeTicks":60000000000,
             "UserData":{"PlaybackPositionTicks":30000000000,"PlayedPercentage":50.0}}
        ],"TotalRecordCount":1}"#).unwrap();
        let items = test_client().parse_items_envelope(&resume);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].progress_pct, Some(50.0));
        assert_eq!(items[0].resume_ticks, 30000000000);

        let views: Value = serde_json::from_str(r#"{"Items":[
            {"Id":"lib1","Name":"电影","Type":"CollectionFolder","CollectionType":"movies"}
        ],"TotalRecordCount":1}"#).unwrap();
        let libs = test_client().parse_items_envelope(&views);
        assert_eq!(libs[0].item_type, "CollectionFolder");
    }

    #[test]
    fn version_empty_shell_filtered() {
        // 剧集空壳：集数 0 / 校验不到 -> 不显示；真有集数或当前集有源 -> 显示
        assert!(!version_is_playable("Series", Some(0), false, 0));
        assert!(!version_is_playable("Series", None, false, 0));
        assert!(version_is_playable("Series", Some(12), false, 0));
        assert!(version_is_playable("Series", None, true, 1));
        assert!(version_is_playable("Series", Some(0), true, 1));
        // 电影/单集空壳：无媒体源不显示
        assert!(!version_is_playable("Movie", None, false, 0));
        assert!(!version_is_playable("Episode", None, false, 0));
        assert!(version_is_playable("Movie", None, false, 1));
        assert!(version_is_playable("Episode", None, false, 2));
        // 其他类型永不作为版本显示
        assert!(!version_is_playable("Season", Some(3), true, 1));
    }

    #[test]
    fn version_match_tmdb_title_and_episode() {
        let cand = |name: &str, ty: &str, year: Option<i64>, tmdb: Option<i64>| ItemDto {
            id: "x".into(), name: name.into(), item_type: ty.into(), year,
            overview: None, poster_url: None, cover_url: None, backdrop_url: None, logo_url: None,
            rating: None, runtime_min: None, progress_pct: None, resume_ticks: 0,
            series_name: None, series_id: None, season_number: None, episode_number: None,
            tmdb_id: tmdb, genres: vec![], is_anime: false, is_favorite: false,
            played: false, child_count: None, episode_count: None, critic_rating: None,
            official_rating: None, collection_type: None, premiere_date: None,
            last_played_date: None, server_id: None, server_name: None,
        };
        let movie = VersionIdentity {
            name: "飞驰人生".into(), item_type: "Movie".into(),
            year: Some(2019), tmdb_id: Some(577720), ..Default::default()
        };
        // TMDB 精确：标题写法不同也命中
        assert_eq!(version_match_kind(&movie, &cand("Pegasus", "Movie", Some(2019), Some(577720))), Some("tmdb"));
        // 标题+年份：繁简/标点差异规范化后命中
        assert_eq!(version_match_kind(&movie, &cand("飛馳人生", "Movie", Some(2019), None)), Some("title"));
        // 同名不同年份（翻拍）不命中；类型不同不命中
        assert_eq!(version_match_kind(&movie, &cand("飞驰人生", "Movie", Some(2024), None)), None);
        assert_eq!(version_match_kind(&movie, &cand("飞驰人生", "Series", Some(2019), Some(577720))), None);
        // 单集：季集必须对上
        let ep_id = VersionIdentity {
            name: "第 3 集".into(), series_name: Some("繁花".into()),
            item_type: "Episode".into(), season_number: Some(1),
            episode_number: Some(3), ..Default::default()
        };
        let mut ep = cand("第3集", "Episode", Some(2023), None);
        ep.series_name = Some("繁花".into());
        ep.season_number = Some(1);
        ep.episode_number = Some(3);
        assert_eq!(version_match_kind(&ep_id, &ep), Some("title"));
        ep.episode_number = Some(4);
        assert_eq!(version_match_kind(&ep_id, &ep), None);
        // 剧集身份找当前集
        let series_id = VersionIdentity {
            name: "繁花".into(), item_type: "Series".into(),
            season_number: Some(1), episode_number: Some(4), ..Default::default()
        };
        assert!(episode_matches_identity(&series_id, &ep));
    }

    #[test]
    fn parse_tolerates_lowercase_keys_and_missing_fields() {
        let v: Value = serde_json::from_str(
            r#"{"items":[{"id":"7","name":"小写字段","type":"Movie","productionyear":2020}]}"#,
        ).unwrap();
        let items = test_client().parse_items_envelope(&v);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "小写字段");
        assert_eq!(items[0].year, Some(2020));
        // 空/异常形状不崩
        assert!(test_client().parse_items_envelope(&Value::Null).is_empty());
        assert!(test_client().parse_items_envelope(&json!({"Items": null})).is_empty());
    }

    #[test]
    fn user_error_messages_are_sanitized() {
        // 真机错误页曾裸露完整 URL/UserId/os error：用户文案只许人话
        assert!(is_timeout_text("Network Error: os error 10060"));
        assert!(is_timeout_text("connection timed out"));
        assert!(!is_timeout_text("dns error"));
        for f in [EmbyClient::DETAIL_FIELDS, EmbyClient::PLAY_FIELDS, EmbyClient::FIELDS] {
            assert!(!f.contains("MediaStreams"), "Fields 不应含 MediaStreams: {f}");
        }
        assert!(!EmbyClient::PLAY_FIELDS.contains("People"));
        assert!(!EmbyClient::PLAY_FIELDS.contains("MediaSources"));
    }

    #[test]
    fn latest_degrade_decision() {
        let err = |status: Option<u16>, detail: &str| MappedError {
            user: "x".into(),
            detail: detail.into(),
            retryable: false,
            status,
            gateway_block: false,
        };
        // emos 实锤：422 parentid should not be empty -> 逐库
        assert_eq!(
            latest_degrade(&err(Some(422), "HTTP 422 parentid should not be empty")),
            LatestDegrade::PerView
        );
        assert_eq!(
            latest_degrade(&err(Some(400), "HTTP 400 ParentId required")),
            LatestDegrade::PerView
        );
        // 其他 HTTP 错误 -> 裸重试；登录失效/传输错误 -> 不重试
        assert_eq!(latest_degrade(&err(Some(500), "HTTP 500")), LatestDegrade::BareRetry);
        assert_eq!(latest_degrade(&err(Some(401), "HTTP 401")), LatestDegrade::None);
        assert_eq!(latest_degrade(&err(None, "timed out")), LatestDegrade::None);
        // Latest Fields 不含 Overview/MediaStreams
        assert!(!EmbyClient::LATEST_FIELDS.contains("Overview"));
        assert!(!EmbyClient::LATEST_FIELDS.contains("MediaStreams"));
    }

    #[test]
    fn latest_per_view_limit_bounds() {
        assert_eq!(latest_per_view_limit(0), 36);
        assert_eq!(latest_per_view_limit(1), 36);
        assert_eq!(latest_per_view_limit(2), 36);
        assert_eq!(latest_per_view_limit(4), 18);
        assert_eq!(latest_per_view_limit(12), 6);
        assert_eq!(latest_per_view_limit(100), 6);
    }

    #[test]
    fn merge_latest_dedupes_sorts_truncates() {
        let raw = vec![
            json!({"Id":"1","DateCreated":"2026-12-20T10:00:00.0000000Z"}),
            json!({"Id":"2","DateCreated":"2026-12-22T10:00:00.0000000Z"}),
            // 跨库重复 Id 去重
            json!({"Id":"1","DateCreated":"2026-12-20T10:00:00.0000000Z"}),
            json!({"Id":"3"}), // 无 DateCreated 排最后
            json!({"Id":"4","DateCreated":"2026-12-21T10:00:00.0000000Z"}),
        ];
        let merged = merge_latest_raw(raw, 36);
        let ids: Vec<&str> = merged.iter().map(|v| v["Id"].as_str().unwrap()).collect();
        assert_eq!(ids, vec!["2", "4", "1", "3"]);
        let merged = merge_latest_raw(
            vec![json!({"Id":"a","DateCreated":"2026-01-02"}), json!({"Id":"b","DateCreated":"2026-01-03"})],
            1,
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0]["Id"], "b");
    }

    #[test]
    fn bounded_pool_limits_concurrency_and_keeps_order() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let running = std::sync::Arc::new(AtomicUsize::new(0));
        let peak = std::sync::Arc::new(AtomicUsize::new(0));
        let jobs: Vec<Box<dyn FnOnce() -> usize + Send>> = (0usize..8)
            .map(|i| {
                let running = running.clone();
                let peak = peak.clone();
                Box::new(move || {
                    let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(std::time::Duration::from_millis(30));
                    running.fetch_sub(1, Ordering::SeqCst);
                    i * 10
                }) as Box<dyn FnOnce() -> usize + Send>
            })
            .collect();
        let results = run_bounded_pool(jobs, 3);
        assert_eq!(results, vec![0, 10, 20, 30, 40, 50, 60, 70]);
        assert!(peak.load(Ordering::SeqCst) <= 3, "peak={}", peak.load(Ordering::SeqCst));
        assert!(run_bounded_pool::<usize>(Vec::new(), 3).is_empty());
    }

    #[test]
    fn display_name_priority() {
        // 用户自定义最优先
        assert_eq!(resolve_display_name("家里 NAS", Some("EMOS"), "https://video.example.com:8443/emby"), "家里 NAS");
        // 没填用服务器自报名
        assert_eq!(resolve_display_name("", Some("EMOS"), "https://video.example.com/emby"), "EMOS");
        assert_eq!(resolve_display_name("  ", Some(" EMOS "), "https://video.example.com/emby"), "EMOS");
        // 旧 bug：地址被当用户填写名时不能压过 ServerName
        assert_eq!(
            resolve_display_name("https://emby.example.com:8443/emby", Some("Bangumi"), "https://emby.example.com:8443/emby"),
            "Bangumi"
        );
        // ServerName 也取不到时只显示主机名，不带协议/端口/路径
        assert_eq!(
            resolve_display_name("https://emby.example.com:8443/emby", None, "https://emby.example.com:8443/emby"),
            "emby.example.com"
        );
        assert_eq!(hostname_of("http://user:pass@192.168.1.10:8096/emby"), "192.168.1.10");
        assert_eq!(hostname_of("http://[::1]:8096/emby"), "::1");
    }

    #[test]
    fn auto_generated_name_detection() {
        let addr = "https://video.example.com:8443/emby";
        assert!(is_auto_generated_name("simon @ video.example.com", "simon", addr));
        assert!(is_auto_generated_name("simon @ video.example.com:8443", "simon", addr));
        assert!(is_auto_generated_name(addr, "simon", addr));
        assert!(is_auto_generated_name("https://video.example.com", "simon", addr));
        assert!(is_auto_generated_name("video.example.com:8443", "simon", addr));
        assert!(is_auto_generated_name("video.example.com", "simon", addr));
        // 用户手动改过的名字不算自动生成，不会被 ServerName 覆盖
        assert!(!is_auto_generated_name("我的影院", "simon", addr));
        assert!(!is_auto_generated_name("EMOS", "simon", addr));
    }

    #[test]
    fn stored_display_name_migrates_legacy_url_name() {
        // 存量配置：name=完整地址、server_name 已取到 -> 显示 ServerName
        assert_eq!(
            stored_server_display_name(None, "https://emby.example.com:8443/emby", Some("Bangumi"), "simon", "https://emby.example.com:8443/emby"),
            "Bangumi"
        );
        // 存量配置：name=完整地址、server_name 缺失 -> 只显示主机名
        assert_eq!(
            stored_server_display_name(None, "https://emby.example.com:8443/emby", None, "simon", "https://emby.example.com:8443/emby"),
            "emby.example.com"
        );
        // 旧 name 是真备注 -> 自定义优先于 ServerName
        assert_eq!(
            stored_server_display_name(None, "家里 NAS", Some("SimonNAS"), "simon", "http://192.168.1.10:8096/emby"),
            "家里 NAS"
        );
        // 新 custom_name 优先；清空后回 ServerName
        assert_eq!(
            stored_server_display_name(Some("客厅"), "旧名", Some("SimonNAS"), "simon", "http://192.168.1.10:8096/emby"),
            "客厅"
        );
        assert_eq!(
            legacy_custom_name(None, "SimonNAS", Some("SimonNAS"), "simon", "http://192.168.1.10:8096/emby"),
            None
        );
    }

    #[test]
    fn item_favorite_played_child_count_mapping() {
        let v: Value = serde_json::from_str(r#"{"Items":[
            {"Id":"s1","Name":"某剧","Type":"Series","ChildCount":1,"SeasonCount":1,"RecursiveItemCount":13,
             "CriticRating":92,"OfficialRating":"TV-MA",
             "PremiereDate":"2024-03-01T00:00:00.0000000Z",
             "UserData":{"IsFavorite":true,"Played":false}},
            {"Id":"lib1","Name":"电影","Type":"CollectionFolder",
             "CollectionType":"movies","ChildCount":128},
            {"Id":"m1","Name":"看完的电影","Type":"Movie",
             "UserData":{"IsFavorite":false,"Played":true}}
        ]}"#).unwrap();
        let items = test_client().parse_items_envelope(&v);
        assert!(items[0].is_favorite);
        assert!(!items[0].played);
        assert_eq!(items[0].child_count, Some(1));
        assert_eq!(items[0].episode_count, Some(12));
        assert_eq!(items[0].critic_rating, Some(92.0));
        assert_eq!(items[0].official_rating.as_deref(), Some("TV-MA"));
        assert_eq!(
            items[0].premiere_date.as_deref(),
            Some("2024-03-01T00:00:00.0000000Z")
        );
        // 媒体库：CollectionType + ChildCount，无 UserData 不崩且默认 false
        assert_eq!(items[1].collection_type.as_deref(), Some("movies"));
        assert_eq!(items[1].child_count, Some(128));
        assert!(!items[1].is_favorite);
        assert!(!items[1].played);
        assert!(items[2].played);
        assert_eq!(items[2].child_count, None);
    }

    #[test]
    fn media_source_file_name_size_bitrate() {
        // Windows 服务器路径：只取文件名，不暴露目录
        let ms: Value = serde_json::from_str(r#"{
            "Id":"ms1","Name":"1080p","Container":"mkv",
            "Path":"D:\\Media\\Movies\\某电影.2024.1080p.mkv",
            "Size":8589934592,"Bitrate":12000000,
            "MediaStreams":[
                {"Type":"Video","Codec":"hevc","Width":1920,"Height":1080,"BitRate":10000000},
                {"Type":"Audio","Codec":"aac","Index":1}
            ]}"#).unwrap();
        let dto = map_media_source(&ms);
        assert_eq!(dto.file_name.as_deref(), Some("某电影.2024.1080p.mkv"));
        assert_eq!(dto.size_bytes, Some(8589934592));
        // 媒体源整体 Bitrate 优先于视频流 BitRate
        assert_eq!(dto.bitrate, Some(12000000));

        // Unix 路径 + 无整体 Bitrate 时退视频流 BitRate
        let ms2: Value = serde_json::from_str(r#"{
            "Id":"ms2","Container":"mp4","Path":"/mnt/nas/剧集/S01E01.mp4",
            "MediaStreams":[
                {"Type":"Video","Codec":"h264","Width":1280,"Height":720,"BitRate":4500000}
            ]}"#).unwrap();
        let dto2 = map_media_source(&ms2);
        assert_eq!(dto2.file_name.as_deref(), Some("S01E01.mp4"));
        assert_eq!(dto2.size_bytes, None);
        assert_eq!(dto2.bitrate, Some(4500000));

        // 无 Path 时 Name 兜底；URL 型 Path 去 query
        let ms3: Value = serde_json::from_str(
            r#"{"Id":"ms3","Name":"第01集.mkv","MediaStreams":[]}"#,
        ).unwrap();
        assert_eq!(map_media_source(&ms3).file_name.as_deref(), Some("第01集.mkv"));
        assert_eq!(
            file_name_of("https://cdn.example/v/movie.mkv?token=x").as_deref(),
            Some("movie.mkv")
        );
        assert_eq!(file_name_of(""), None);
        assert_eq!(file_name_of("/"), None);
        assert_eq!(file_name_of("/media/9mnkqg5kmn2r.mkv"), None);
        assert_eq!(file_name_of("/media/SpiderMan2002.mkv").as_deref(), Some("SpiderMan2002.mkv"));
        assert_eq!(file_name_of("/media/0123456789abcdef0123456789abcdef.mkv"), None);
        assert_eq!(file_name_of("/media/飞驰人生.2019.2160p.WEB-DL.mkv").as_deref(), Some("飞驰人生.2019.2160p.WEB-DL.mkv"));
    }

    #[test]
    fn episode_detail_head_poster_prefers_series_poster() {
        let v: Value = serde_json::from_str(r#"{
            "Id":"e1","Name":"第一集","Type":"Episode","SeriesId":"s1",
            "SeriesPrimaryImageTag":"series-tag",
            "ImageTags":{"Primary":"episode-still-tag"},
            "BackdropImageTags":["episode-backdrop-tag"]
        }"#).unwrap();
        let d = test_client().map_detail(&v);
        let head = d.head_poster_url.as_deref().unwrap();
        assert!(head.contains("/Items/s1/Images/Primary"), "{head}");
        assert!(head.contains("tag=series-tag"), "{head}");
        // 集列表仍用分集剧照，不被头图优先级污染
        assert!(d.item.poster_url.as_deref().unwrap().contains("/Items/e1/Images/Primary"));
    }

    #[test]
    fn cover_url_episode_prefers_series_poster() {
        // 有剧照+有剧集封面 tag：cover=剧集海报，poster 仍是单集剧照
        let v: Value = serde_json::from_str(r#"{
            "Id":"e1","Name":"第一集","Type":"Episode","SeriesId":"s1",
            "SeriesPrimaryImageTag":"series-tag",
            "ImageTags":{"Primary":"episode-still-tag"}
        }"#).unwrap();
        let it = test_client().map_item(&v, None);
        let cover = it.cover_url.as_deref().unwrap();
        assert!(cover.contains("/Items/s1/Images/Primary"), "{cover}");
        assert!(cover.contains("tag=series-tag"), "{cover}");
        assert!(it.poster_url.as_deref().unwrap().contains("/Items/e1/Images/Primary"));
        // 无 SeriesPrimaryImageTag：仍试剧集海报端点（无 tag），不退剧照
        let v2: Value = serde_json::from_str(r#"{
            "Id":"e2","Name":"第二集","Type":"Episode","SeriesId":"s1",
            "ImageTags":{"Primary":"still2"}
        }"#).unwrap();
        let it2 = test_client().map_item(&v2, None);
        let cover2 = it2.cover_url.as_deref().unwrap();
        assert!(cover2.contains("/Items/s1/Images/Primary"), "{cover2}");
        assert!(!cover2.contains("&tag="), "{cover2}");
        // 无 SeriesId：cover 退自身 Primary
        let v3: Value = serde_json::from_str(r#"{
            "Id":"e3","Name":"第三集","Type":"Episode",
            "ImageTags":{"Primary":"still3"}
        }"#).unwrap();
        let it3 = test_client().map_item(&v3, None);
        assert!(it3.cover_url.as_deref().unwrap().contains("/Items/e3/Images/Primary"));
    }

    #[test]
    fn cover_url_movie_is_own_primary() {
        let v: Value = serde_json::from_str(r#"{
            "Id":"m1","Name":"电影","Type":"Movie",
            "ImageTags":{"Primary":"movie-tag"}
        }"#).unwrap();
        let it = test_client().map_item(&v, None);
        assert_eq!(it.cover_url, it.poster_url);
        assert!(it.cover_url.as_deref().unwrap().contains("/Items/m1/Images/Primary"));
    }

    #[test]
    fn chapters_parsing() {
        let v: Value = serde_json::from_str(r#"{
            "Id":"m1","Name":"电影","Type":"Movie",
            "Chapters":[
                {"Name":"片头","StartPositionTicks":0,"MarkerType":"IntroStart","ImageTag":"tag0"},
                {"Name":"第二章","StartPositionTicks":7540000000,"MarkerType":"Chapter"},
                {"StartPositionTicks":36000000000,"MarkerType":"CreditsStart","ImageTag":"tag2"}
            ]}"#).unwrap();
        let chapters = test_client().map_chapters(&v);
        assert_eq!(chapters.len(), 3);
        assert_eq!(chapters[0].name.as_deref(), Some("片头"));
        assert_eq!(chapters[0].start_sec, 0.0);
        assert_eq!(chapters[0].marker_type.as_deref(), Some("IntroStart"));
        let url0 = chapters[0].image_url.as_deref().unwrap();
        assert!(url0.contains("/Items/m1/Images/Chapter/0?maxWidth=360&quality=85&tag=tag0&api_key="), "{url0}");
        assert_eq!(chapters[1].start_sec, 754.0);
        // 无 ImageTag 也给端点：接口有图必显，真无图由前端降级胶囊
        let url1 = chapters[1].image_url.as_deref().unwrap();
        assert!(url1.contains("/Items/m1/Images/Chapter/1?maxWidth=360&quality=85&api_key="), "{url1}");
        assert!(!url1.contains("&tag="), "{url1}");
        assert_eq!(chapters[2].name, None);
        assert!(chapters[2]
            .image_url
            .as_deref()
            .unwrap()
            .contains("/Images/Chapter/2?"));
        // 无 Chapters 字段为空数组不崩
        assert!(test_client().map_chapters(&json!({"Id":"x"})).is_empty());
    }

    #[test]
    fn trickplay_tiles_picks_closest_to_320() {
        // Jellyfin 风格：{mediaSourceId:{width:{档}}}
        let v: Value = serde_json::from_str(r#"{
            "Id":"m1","Type":"Movie",
            "Trickplay":{"ms1":{
                "160":{"Width":160,"Height":90,"TileWidth":10,"TileHeight":10,"ThumbnailCount":120,"Interval":10000},
                "320":{"Width":320,"Height":180,"TileWidth":10,"TileHeight":10,"ThumbnailCount":120,"Interval":10000},
                "640":{"Width":640,"Height":360,"TileWidth":5,"TileHeight":5,"ThumbnailCount":120,"Interval":10000}
            }}}"#).unwrap();
        let tp = test_client().map_trickplay(&v).unwrap();
        assert_eq!(tp.kind, "tiles");
        assert_eq!(tp.width, Some(320));
        assert_eq!(tp.height, Some(180));
        assert_eq!(tp.tile_width, Some(10));
        assert_eq!(tp.thumbnail_count, Some(120));
        assert_eq!(tp.interval_ms, Some(10000));
        let template = tp.tile_url_template.as_deref().unwrap();
        assert!(
            template.contains("/Videos/m1/Trickplay/320/{index}.jpg?api_key="),
            "{template}"
        );
        assert_eq!(tp.bif_url, None);

        // 没有正好 320 时选最接近的
        let v2: Value = serde_json::from_str(r#"{
            "Id":"m2","Type":"Episode",
            "Trickplay":{"ms1":{
                "160":{"Width":160,"Height":90,"TileWidth":10,"TileHeight":10,"ThumbnailCount":60,"Interval":10000},
                "480":{"Width":480,"Height":270,"TileWidth":8,"TileHeight":8,"ThumbnailCount":60,"Interval":10000}
            }}}"#).unwrap();
        let tp2 = test_client().map_trickplay(&v2).unwrap();
        assert_eq!(tp2.width, Some(480));
    }

    #[test]
    fn trickplay_bif_fallback_and_non_playable() {
        // 无 Trickplay 字段的可播放条目 -> bif 入口
        let movie = json!({"Id":"m1","Type":"Movie"});
        let tp = test_client().map_trickplay(&movie).unwrap();
        assert_eq!(tp.kind, "bif");
        assert!(tp
            .bif_url
            .as_deref()
            .unwrap()
            .contains("/Videos/m1/index.bif?api_key="));
        assert_eq!(tp.tile_url_template, None);
        assert_eq!(tp.width, None);

        // Trickplay 为空对象同样回退 bif
        let empty = json!({"Id":"e1","Type":"Episode","Trickplay":{}});
        assert_eq!(test_client().map_trickplay(&empty).unwrap().kind, "bif");

        // 不可播放类型不给 bif
        for t in ["Series", "Season", "CollectionFolder", "BoxSet", "Playlist"] {
            let item = json!({"Id":"x1","Type":t});
            assert!(test_client().map_trickplay(&item).is_none(), "{t} 不应给 bif");
        }
        // 无 Id 不给任何 trickplay
        assert!(test_client().map_trickplay(&json!({"Type":"Movie"})).is_none());
    }

    #[test]
    fn detail_and_play_fields_include_chapters_trickplay() {
        for f in [EmbyClient::DETAIL_FIELDS, EmbyClient::PLAY_FIELDS] {
            assert!(f.contains("Chapters"), "Fields 应含 Chapters: {f}");
            assert!(f.contains("Trickplay"), "Fields 应含 Trickplay: {f}");
        }
        assert!(EmbyClient::VIEWS_FIELDS.contains("ChildCount"));
        assert!(EmbyClient::VIEWS_FIELDS.contains("CollectionType"));
    }
    // ---- 0.2.3 播放候选链 ------------------------------------------------

    fn kinds(r: &ResolvedStream) -> Vec<&str> {
        r.candidates.iter().map(|c| c.kind.as_str()).collect()
    }

    #[test]
    fn resolve_direct_stream_url_relative_first() {
        // emos 真机形状：SupportsDirectPlay 为真也先试服务器给的
        // DirectStreamUrl（相对路径拼 base），自拼只兜底
        let info = json!({
            "PlaySessionId": "ps1",
            "MediaSources": [{
                "Id": "9mnkqg5kmn2r_null",
                "Container": "mkv",
                "SupportsDirectPlay": true,
                "SupportsDirectStream": true,
                "DirectStreamUrl": "/Videos/vl-152689/stream.mkv?MediaSourceId=9mnkqg5kmn2r_null&PlaySessionId=ps1",
                "RunTimeTicks": 54000000000i64
            }]
        });
        let r = test_client().resolve_stream("vl-152689", &info, None).unwrap();
        assert_eq!(kinds(&r), ["DirectStreamUrl", "SelfBuilt", "SelfBuiltStripNull"]);
        assert_eq!(
            r.candidates[0].url,
            "https://video.example.com/emby/Videos/vl-152689/stream.mkv?MediaSourceId=9mnkqg5kmn2r_null&PlaySessionId=ps1&api_key=tok"
        );
        assert_eq!(r.candidates[0].play_method, "DirectStream");
        // 上报用原样 Id（含 _null），不改写
        assert_eq!(r.media_source_id.as_deref(), Some("9mnkqg5kmn2r_null"));
        assert!(r.candidates[1].url.contains("MediaSourceId=9mnkqg5kmn2r_null"));
        assert!(r.candidates[2].url.contains("MediaSourceId=9mnkqg5kmn2r&"));
        assert!(!r.candidates[2].url.contains("_null"));
    }

    #[test]
    fn resolve_direct_stream_url_absolute_with_api_key_not_duplicated() {
        let info = json!({
            "MediaSources": [{
                "Id": "ms1",
                "Container": "mp4",
                "DirectStreamUrl": "https://cdn.example.com/v/abc.mp4?api_key=serverkey&x=1"
            }]
        });
        let r = test_client().resolve_stream("item1", &info, None).unwrap();
        assert_eq!(kinds(&r), ["DirectStreamUrl", "SelfBuilt"]);
        // 绝对地址直用，已含 api_key 不重复拼、不用自己的 token 覆盖
        assert_eq!(
            r.candidates[0].url,
            "https://cdn.example.com/v/abc.mp4?api_key=serverkey&x=1"
        );
        assert_eq!(r.candidates[0].url.matches("api_key=").count(), 1);
    }

    #[test]
    fn resolve_transcoding_when_no_direct_stream_url() {
        let info = json!({
            "PlaySessionId": "ps2",
            "MediaSources": [{
                "Id": "ms2",
                "Container": "mkv",
                "SupportsDirectPlay": false,
                "TranscodingUrl": "/Videos/item2/master.m3u8?MediaSourceId=ms2"
            }]
        });
        let r = test_client().resolve_stream("item2", &info, None).unwrap();
        assert_eq!(kinds(&r), ["TranscodingUrl", "SelfBuilt"]);
        assert_eq!(r.candidates[0].play_method, "Transcode");
        assert!(r.candidates[0].url.contains("/emby/Videos/item2/master.m3u8"));
        assert!(r.candidates[0].url.ends_with("&api_key=tok"));
    }

    #[test]
    fn resolve_path_http_direct_link() {
        let info = json!({
            "MediaSources": [{
                "Id": "ms3",
                "Container": "mkv",
                "Path": "https://files.example.com/movie.mkv?sig=abc"
            }]
        });
        let r = test_client().resolve_stream("item3", &info, None).unwrap();
        assert_eq!(kinds(&r), ["Path", "SelfBuilt"]);
        // Path 直链原样用，不加 api_key（外部签名直链）
        assert_eq!(r.candidates[0].url, "https://files.example.com/movie.mkv?sig=abc");
        // 本地路径 Path 不进候选
        let info = json!({
            "MediaSources": [{ "Id": "ms3", "Container": "mkv", "Path": "/mnt/media/movie.mkv" }]
        });
        let r = test_client().resolve_stream("item3", &info, None).unwrap();
        assert_eq!(kinds(&r), ["SelfBuilt"]);
    }

    #[test]
    fn resolve_self_built_only() {
        let info = json!({
            "PlaySessionId": "ps4",
            "MediaSources": [{ "Id": "ms4", "Container": "ts", "SupportsDirectPlay": true }]
        });
        let r = test_client().resolve_stream("item4", &info, None).unwrap();
        assert_eq!(kinds(&r), ["SelfBuilt"]);
        assert_eq!(
            r.candidates[0].url,
            "https://video.example.com/emby/Videos/item4/stream.ts?Static=true&api_key=tok&MediaSourceId=ms4&PlaySessionId=ps4"
        );
        assert_eq!(r.candidates[0].play_method, "DirectPlay");
        // 无媒体源报错
        assert!(test_client()
            .resolve_stream("x", &json!({"MediaSources": []}), None)
            .is_err());
    }

    #[test]
    fn resolve_full_chain_order_and_dedup() {
        let info = json!({
            "MediaSources": [{
                "Id": "ms5_null",
                "Container": "mkv",
                "DirectStreamUrl": "/Videos/i5/stream.mkv?api_key=tok",
                "TranscodingUrl": "/Videos/i5/master.m3u8",
                "Path": "https://files.example.com/i5.mkv"
            }]
        });
        let r = test_client().resolve_stream("i5", &info, None).unwrap();
        assert_eq!(
            kinds(&r),
            ["DirectStreamUrl", "TranscodingUrl", "Path", "SelfBuilt", "SelfBuiltStripNull"]
        );
        // 候选 URL 互不重复
        let mut urls: Vec<&str> = r.candidates.iter().map(|c| c.url.as_str()).collect();
        urls.sort();
        urls.dedup();
        assert_eq!(urls.len(), r.candidates.len());
        // DirectStreamUrl 与 Path 相同只留第一条
        let info = json!({
            "MediaSources": [{
                "Id": "ms6",
                "Container": "mkv",
                "DirectStreamUrl": "https://files.example.com/i6.mkv",
                "Path": "https://files.example.com/i6.mkv"
            }]
        });
        let r = test_client().resolve_stream("i6", &info, None).unwrap();
        assert_eq!(kinds(&r), ["DirectStreamUrl", "SelfBuilt"]);
    }

    #[test]
    fn strip_null_suffix_cases() {
        assert_eq!(strip_null_suffix("9mnkqg5kmn2r_null"), Some("9mnkqg5kmn2r"));
        assert_eq!(strip_null_suffix("ms1"), None);
        assert_eq!(strip_null_suffix("_null"), None);
        assert_eq!(strip_null_suffix("a_null_null"), Some("a_null"));
        assert_eq!(strip_null_suffix(""), None);
    }

    #[test]
    fn decide_sync_only_forward() {
        let sec = 10_000_000i64;
        let ws = |pos: i64, played: bool, runtime: Option<i64>, date: Option<&str>| WatchState {
            position_ticks: pos * sec,
            played,
            runtime_ticks: runtime.map(|r| r * sec),
            last_played_date: date.map(|d| d.to_string()),
        };
        // 当前靠后 -> 写
        assert!(matches!(
            decide_sync(&ws(600, false, Some(1200), None), &ws(100, false, Some(1200), None)),
            SyncDecision::Write(6_000_000_000, false, Some(p)) if (p - 50.0).abs() < 0.01
        ));
        // 目标靠后 -> 不回退
        assert_eq!(
            decide_sync(&ws(100, false, Some(1200), None), &ws(600, false, Some(1200), None)),
            SyncDecision::KeepTarget
        );
        // 目标最近播放更新（主动重看位置靠前）-> 保留
        assert_eq!(
            decide_sync(
                &ws(600, false, Some(1200), Some("2026-12-20T10:00:00Z")),
                &ws(60, false, Some(1200), Some("2026-12-23T10:00:00Z"))
            ),
            SyncDecision::KeepTarget
        );
        // 目标已看完、当前没看完 -> 不取消已看
        assert_eq!(
            decide_sync(&ws(600, false, Some(1200), None), &ws(0, true, Some(1200), None)),
            SyncDecision::KeepTarget
        );
        // 当前已看完 -> 同步已看标记
        assert_eq!(
            decide_sync(&ws(0, true, Some(1200), None), &ws(100, false, Some(1200), None)),
            SyncDecision::Write(0, true, Some(100.0))
        );
        // 都已看完 / 当前无进度 -> 无事
        assert_eq!(
            decide_sync(&ws(0, true, None, None), &ws(0, true, None, None)),
            SyncDecision::Nothing
        );
        assert_eq!(
            decide_sync(&ws(0, false, None, None), &ws(0, false, None, None)),
            SyncDecision::Nothing
        );
        // 片长不同按比例换算：源 1200s 看到 600，目标 600s -> 写 300s
        assert!(matches!(
            decide_sync(&ws(600, false, Some(1200), None), &ws(0, false, Some(600), None)),
            SyncDecision::Write(3_000_000_000, false, _)
        ));
        // 未看完封顶 95%
        assert!(matches!(
            decide_sync(&ws(1190, false, Some(1200), None), &ws(0, false, Some(1200), None)),
            SyncDecision::Write(11_400_000_000, false, _)
        ));
        // 已看+重看位置超目标片长 -> 封顶
        assert!(matches!(
            decide_sync(&ws(1100, true, None, None), &ws(0, false, Some(600), None)),
            SyncDecision::Write(6_000_000_000, true, Some(p)) if p <= 100.0
        ));
        // ISO 日期解析：时区/小数位不同也能比
        assert_eq!(parse_iso_epoch("2026-12-23T10:00:00Z"), parse_iso_epoch("2026-12-23T18:00:00.0000000+08:00"));
        assert!(parse_iso_epoch("2026-12-23T10:00:01Z") > parse_iso_epoch("2026-12-23T10:00:00Z"));
        assert_eq!(parse_iso_epoch("garbage"), None);
        // 5 秒内抖动不写
        assert_eq!(
            decide_sync(&ws(103, false, Some(1200), None), &ws(100, false, Some(1200), None)),
            SyncDecision::KeepTarget
        );
    }
}
