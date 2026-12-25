//! 配置与凭据持久化。
//! - 落盘位置：app config dir / config.json
//! - 内容：servers（含 Emby token）、settings、DuckLog token、device_id
//! - 密码绝不落盘：登录只在内存里用一次，换到 token 后即丢弃。
//! - token 属于凭据，日志里永不打印。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::util;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredServer {
    pub id: String,
    pub name: String,
    /// 已规范化的基地址，形如 https://host[:port][/反代路径]/emby（无尾斜杠）
    pub address: String,
    pub username: String,
    pub user_id: String,
    pub token: String,
    /// Emby 自报服务器名（/System/Info ServerName）；旧配置无此字段默认 None，
    /// 下次成功请求时自动补（见 commands::get_home）。
    #[serde(default)]
    pub server_name: Option<String>,
    /// 用户自定义显示名（0.6.11 起与 legacy name 分开存，避免地址被误当备注名）。
    /// 旧配置无此字段时，从 legacy name 里识别真备注名；URL/主机/自动名不算。
    #[serde(default)]
    pub custom_name: Option<String>,
}

/// 内置 DuckLog 应用「壹emby」的 client_id（公开客户端 PKCE，无 secret，
/// 回调 http://127.0.0.1:28822/callback）。这是公开标识，不是凭据。
pub const DEFAULT_DUCKLOG_CLIENT_ID: &str = "1b8d2b871123b5fbdf2bfea3003bb42ff9f7de36e0d3dc13";

/// 首页区块编排默认值：JSON 数组字符串，前端按 id 顺序 + visible 渲染。
/// 区块 id：resume（继续观看）/ favorites（我的收藏）/ bento（精选）/
/// latest（最近添加）/ libraries（媒体库）。
pub const DEFAULT_HOME_LAYOUT: &str = "[{\"id\":\"resume\",\"visible\":true},{\"id\":\"favorites\",\"visible\":true},{\"id\":\"bento\",\"visible\":true},{\"id\":\"latest\",\"visible\":true},{\"id\":\"libraries\",\"visible\":true}]";

/// serde default 函数：旧 config.json 的 settings 没有 home_layout 时补默认，
/// 不让整份配置因缺字段解析失败。
pub fn default_home_layout() -> String {
    DEFAULT_HOME_LAYOUT.to_string()
}

// ---------------------------------------------------------------------------
// 弹幕等设置默认值与校验范围集中在这里，
// StoredSettings 的 serde default / SettingsDto / apply_settings 共用。
// ---------------------------------------------------------------------------

/// 内置弹幕接口（0.6.7 起不写明）：XOR 编码存放，界面/README/日志
/// 均不出现明文；设置留空 = 用内置默认，填了 = 用自定义。
const DEFAULT_DANMU_API_XOR: &[u8] = &[50, 46, 46, 42, 41, 96, 117, 117, 62, 55, 116, 107, 63, 116, 54, 53, 54];
pub fn default_danmu_api_url() -> String {
    DEFAULT_DANMU_API_XOR.iter().map(|b| (b ^ 0x5a) as char).collect()
}
pub const DEFAULT_DANMU_OPACITY: f64 = 0.85;
pub const DEFAULT_DANMU_FONT_SIZE: i64 = 22;
pub const DEFAULT_DANMU_SPEED: f64 = 1.0;

pub fn default_true() -> bool { true }
pub fn default_playback_engine() -> String { "texture".to_string() }
fn default_danmu_enabled() -> bool {
    true
}
pub fn default_danmu_opacity() -> f64 {
    DEFAULT_DANMU_OPACITY
}
pub fn default_danmu_font_size() -> i64 {
    DEFAULT_DANMU_FONT_SIZE
}
pub fn default_danmu_speed() -> f64 {
    DEFAULT_DANMU_SPEED
}

/// f64 钳制 + 非有限值兜底（NaN/inf 回退 fallback，正常 JSON 传不进来，
/// 防的是手改 config / 前端算出坏值后把坏值存下去）。
pub fn clamp_finite(value: f64, min: f64, max: f64, fallback: f64) -> f64 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

pub fn validate_danmu_opacity(value: f64) -> f64 {
    clamp_finite(value, 0.1, 1.0, DEFAULT_DANMU_OPACITY)
}

pub fn validate_danmu_font_size(value: i64) -> i64 {
    value.clamp(14, 40)
}

pub fn validate_danmu_speed(value: f64) -> f64 {
    clamp_finite(value, 0.5, 2.0, DEFAULT_DANMU_SPEED)
}

/// 弹幕 API 基地址规范化：去空白、去尾斜杠；空串 = 用内置默认
/// （界面不显示默认地址，留空即默认）。scheme 合法性不在这里拦，
/// danmu 命令使用时校验并报错，错误能浮到前端。
pub fn normalize_danmu_api_url(input: &str) -> String {
    let v = input.trim().trim_end_matches('/').trim();
    if v.is_empty() { default_danmu_api_url() } else { v.to_string() }
}

/// 校验首页编排：长度上限 4096 + JSON 数组形状（1..=32 个对象，
/// 每项 id 为非空字符串、visible 若出现须为 bool）。
/// 合法原样返回（保留前端写法），非法回退默认编排。
/// 不校验 id 是否在已知集合内——前端以后加区块不用改 Rust。
pub fn validate_home_layout(input: &str) -> String {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 4096 {
        return default_home_layout();
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return default_home_layout();
    };
    let Some(items) = value.as_array() else {
        return default_home_layout();
    };
    if items.is_empty() || items.len() > 32 {
        return default_home_layout();
    }
    for item in items {
        let Some(obj) = item.as_object() else {
            return default_home_layout();
        };
        match obj.get("id").and_then(|v| v.as_str()) {
            Some(id) if !id.trim().is_empty() && id.len() <= 64 => {}
            _ => return default_home_layout(),
        }
        if let Some(visible) = obj.get("visible") {
            if !visible.is_boolean() {
                return default_home_layout();
            }
        }
    }
    trimmed.to_string()
}


pub fn validate_enum(input: &str, allowed: &[&str], fallback: &str) -> String {
    let v = input.trim().to_ascii_lowercase();
    if allowed.contains(&v.as_str()) { v } else { fallback.to_string() }
}
pub fn validate_color(input: &str, fallback: &str) -> String {
    let v = input.trim();
    let hex = v.strip_prefix('#').unwrap_or("");
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        format!("#{}", hex.to_ascii_uppercase())
    } else { fallback.to_string() }
}
pub fn validate_short_text(input: &str, max: usize) -> String {
    input.trim().chars().take(max).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredSettings {
    /// "off" | "fast" | "hq"
    pub anime4k_default: String,
    pub cache_mb: i64,
    /// DuckLog OAuth client_id（公开客户端标识，非 secret）。
    /// 默认内置「壹emby」应用的 client_id，用户可在设置里覆盖，清空恢复默认。
    pub ducklog_client_id: String,
    /// 首页区块编排（JSON 数组字符串，见 DEFAULT_HOME_LAYOUT）。
    /// 旧配置无此字段时 serde default 补默认编排。
    #[serde(default = "default_home_layout")]
    pub home_layout: String,
    // 0.6.9 砍深色：唯一 L 冷灰浅色，theme 字段已删。
    // 老 config 里的 theme 值被 serde 忽略，下次保存自动清理。
    /// 弹幕开关（0.4.0，旧配置缺省开）。
    #[serde(default = "default_danmu_enabled")]
    pub danmu_enabled: bool,
    /// 弹幕 API 自定义地址；空串 = 内置默认（不落盘明文、不回前端）。
    #[serde(default)]
    pub danmu_api_url: String,
    /// 弹幕不透明度 0.1–1（0.4.0，缺省 0.85）。
    #[serde(default = "default_danmu_opacity")]
    pub danmu_opacity: f64,
    /// 弹幕字号 14–40（0.4.0，缺省 22）。
    #[serde(default = "default_danmu_font_size")]
    pub danmu_font_size: i64,
    /// 弹幕速度倍率 0.5–2（0.4.0，缺省 1）。
    #[serde(default = "default_danmu_speed")]
    pub danmu_speed: f64,
    /// 本地代理开关（0.5.1，旧配置缺省关）。
    #[serde(default)]
    pub proxy_enabled: bool,
    /// 代理地址 http://|socks5://[user:pass@]host:port（0.5.1）。
    /// 含密码时明文存 config（与 token 同口径，DPAPI 待做），日志绝不回显。
    #[serde(default)]
    pub proxy_url: String,
    /// 截图保存目录（0.5.5 dialog 选择）；空 = 默认 cache/screenshots。
    #[serde(default)]
    pub screenshot_dir: String,
    /// Anime4K Restore 步开关（0.5.5，缺省开）。
    #[serde(default = "default_true")]
    pub anime4k_restore: bool,
    /// Anime4K 增强开关 Darken+Thin（0.5.5，缺省关）。
    #[serde(default)]
    pub anime4k_enhance: bool,

    /// 代理模式 direct|system|custom（0.5.7；旧 proxy_enabled 迁移）。
    #[serde(default)]
    pub proxy_mode: String,
    /// 忽略 SSL 证书校验（0.5.7，默认关）。
    #[serde(default)]
    pub ignore_ssl: bool,
    /// 硬件解码 auto|d3d11-copy|d3d11|no（0.5.7）。
    #[serde(default)]
    pub hwdec: String,
    /// 显卡适配器名/序号（mpv --d3d11-adapter，空=默认）。
    #[serde(default)]
    pub gpu_adapter: String,
    /// SDR 转 HDR（逆色调映射，0.5.7）。
    #[serde(default)]
    pub sdr_to_hdr: bool,
    /// 播放引擎 texture|wid（0.7.0-beta.1 纹理支线默认 texture；
    /// wid = 旧 mpv --wid 子窗口回退。旧配置缺省 texture。）
    #[serde(default = "default_playback_engine")]
    pub playback_engine: String,
    /// HDR 输出（纹理引擎 initialize hdr；缺省开，初始化失败自动降级 SDR 并提示）。
    #[serde(default = "default_true")]
    pub hdr_output: bool,
    /// 主/副字幕样式 default|outline|box + 字体 + 颜色 #RRGGBB。
    #[serde(default)]
    pub sub_style: String,
    #[serde(default)]
    pub sub_font: String,
    #[serde(default)]
    pub sub_color: String,
    #[serde(default)]
    pub sub2_style: String,
    #[serde(default)]
    pub sub2_font: String,
    #[serde(default)]
    pub sub2_color: String,
    /// 弹幕样式 scroll|top|bottom、字体、颜色、强制覆盖、行高。
    #[serde(default)]
    pub danmu_style: String,
    #[serde(default)]
    pub danmu_font: String,
    #[serde(default)]
    pub danmu_color: String,
    #[serde(default)]
    pub danmu_force_override: bool,
    #[serde(default)]
    pub danmu_line_height: f64,
    /// 弹幕防遮挡 / 缓冲同步（缺省开，纹理分支）。
    #[serde(default = "default_true")]
    pub danmu_anti_occlusion: bool,
    #[serde(default = "default_true")]
    pub danmu_buffer_sync: bool,
    /// 图片缓存上限 MB / 更新间隔天；播放缓存保留/目录。
    #[serde(default)]
    pub image_cache_mb: i64,
    #[serde(default)]
    pub image_cache_refresh_days: i64,
    #[serde(default)]
    pub play_cache_keep: bool,
    #[serde(default)]
    pub play_cache_dir: String,
    /// 媒体库网格虚拟滚动（0.6.8 TanStack Virtual，缺省开；
    /// 关 = 回退老网格全量渲染，feature flag）。
    #[serde(default = "default_true")]
    pub library_virtual: bool,
    /// 列表动效（0.6.8 AutoAnimate，缺省开；系统 reduced-motion 恒关）。
    #[serde(default = "default_true")]
    pub list_animation: bool,
    #[serde(default)]
    pub tmdb_api_key: String,
}

impl Default for StoredSettings {
    fn default() -> Self {
        Self {
            anime4k_default: "a-fast".to_string(),
            cache_mb: 1024,
            ducklog_client_id: DEFAULT_DUCKLOG_CLIENT_ID.to_string(),
            home_layout: default_home_layout(),
            danmu_enabled: default_danmu_enabled(),
            danmu_api_url: String::new(),
            danmu_opacity: default_danmu_opacity(),
            danmu_font_size: default_danmu_font_size(),
            danmu_speed: default_danmu_speed(),
            proxy_enabled: false,
            proxy_url: String::new(),
            screenshot_dir: String::new(),
            anime4k_restore: true,
            anime4k_enhance: false,
            proxy_mode: String::new(),
            ignore_ssl: false,
            hwdec: String::new(),
            gpu_adapter: String::new(),
            sdr_to_hdr: false,
            playback_engine: default_playback_engine(),
            hdr_output: true,
            sub_style: String::new(),
            sub_font: String::new(),
            sub_color: String::new(),
            sub2_style: String::new(),
            sub2_font: String::new(),
            sub2_color: String::new(),
            danmu_style: String::new(),
            danmu_font: String::new(),
            danmu_color: String::new(),
            danmu_force_override: false,
            danmu_line_height: 0.0,
            danmu_anti_occlusion: true,
            danmu_buffer_sync: true,
            image_cache_mb: 512,
            image_cache_refresh_days: 7,
            play_cache_keep: false,
            play_cache_dir: String::new(),
            library_virtual: true,
            list_animation: true,
            tmdb_api_key: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DucklogTokens {
    pub access_token: String,
    pub refresh_token: String,
    /// access_token 过期时间（unix 秒）；0 表示未知（按需靠 401 触发刷新）
    pub expires_at: i64,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub servers: Vec<StoredServer>,
    #[serde(default)]
    pub active_server_id: Option<String>,
    #[serde(default)]
    pub settings: StoredSettings,
    #[serde(default)]
    pub ducklog: Option<DucklogTokens>,
    /// 随机生成、持久化的设备 ID（Emby DeviceId 用）
    #[serde(default)]
    pub device_id: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            active_server_id: None,
            settings: StoredSettings::default(),
            ducklog: None,
            device_id: String::new(),
        }
    }
}

impl Config {
    /// 读取配置；文件不存在/损坏时返回默认配置（损坏只打日志，不崩）。
    /// device_id 为空时随机生成并标记需要回写。
    pub fn load(path: &Path) -> (Config, bool) {
        let mut cfg = match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<Config>(&text).unwrap_or_else(|e| {
                eprintln!("[config] config.json 解析失败，备份坏文件后使用默认配置: {e}");
                let backup = path.with_extension(format!("json.bad-{}", util::now_nanos()));
                let _ = std::fs::rename(path, &backup);
                Config::default()
            }),
            Err(_) => Config::default(),
        };
        let mut dirty = false;
        // 凭据解密（0.6.13 DPAPI）：内存里恒明文，落盘恒密文。
        // 老明文 -> 标记 dirty，启动即回写迁移；解密失败（换用户/换机
        // 拷配置）先备份原文件再清空该字段，用户重新登录即可，不崩。
        {
            let mut failed = false;
            let mut plain_found = false;
            let mut dec = |v: &mut String| {
                if v.is_empty() {
                    return;
                }
                if crate::secret::is_encrypted(v) {
                    match crate::secret::decrypt_field(v) {
                        Some(p) => *v = p,
                        None => {
                            // 保留密文原样：保存时 is_encrypted 直通，
                            // 不会被覆盖为空凭据；重新登录后自然替换。
                            failed = true;
                        }
                    }
                } else {
                    plain_found = true;
                }
            };
            for s in cfg.servers.iter_mut() {
                dec(&mut s.token);
            }
            if let Some(d) = cfg.ducklog.as_mut() {
                dec(&mut d.access_token);
                dec(&mut d.refresh_token);
            }
            dec(&mut cfg.settings.proxy_url);
            dec(&mut cfg.settings.tmdb_api_key);
            if failed {
                let backup = path.with_extension(format!("json.enc-backup-{}", util::now_nanos()));
                let _ = std::fs::copy(path, &backup);
                if let Some(parent) = path.parent() {
                    let mut backups: Vec<_> = std::fs::read_dir(parent).into_iter().flatten().flatten()
                        .map(|e| e.path())
                        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(".enc-backup-")))
                        .collect();
                    backups.sort();
                    while backups.len() > 3 {
                        let _ = std::fs::remove_file(backups.remove(0));
                    }
                }
                eprintln!("[config] 部分凭据解密失败（可能换了 Windows 用户），原配置已备份，密文保留，需重新登录");
            }
            if plain_found {
                dirty = true; // 老明文迁移：回写时加密
            }
        }
        // 旧配置缺图片缓存字段时 serde default 给 0（真机日志上限 0MB）：
        // 加载即规范化回默认并落盘，启动 imgproxy 不再拿到 0。
        if cfg.settings.image_cache_mb <= 0 {
            cfg.settings.image_cache_mb = 512;
            dirty = true;
        }
        if cfg.settings.image_cache_refresh_days <= 0 {
            cfg.settings.image_cache_refresh_days = 7;
            dirty = true;
        }
        if cfg.device_id.trim().is_empty() {
            cfg.device_id = format!("nep-emby-{}", util::random_hex(16));
            dirty = true;
        }
        // active 指向已删除的服务器时修正
        if let Some(active) = &cfg.active_server_id {
            if !cfg.servers.iter().any(|s| &s.id == active) {
                cfg.active_server_id = cfg.servers.first().map(|s| s.id.clone());
                dirty = true;
            }
        }
        (cfg, dirty)
    }

    /// 原子写：先写临时文件再 rename，避免写一半崩掉丢配置。
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("创建配置目录失败: {e}"))?;
        }
        // 落盘前加密凭据（内存副本不动）。Windows 上加密失败拒绝落盘，
        // 绝不把明文写回去；非 Windows 开发环境无 DPAPI，保持明文。
        let mut disk = self.clone();
        {
            let mut enc = |v: &mut String| -> Result<(), String> {
                if v.is_empty() || crate::secret::is_encrypted(v) {
                    return Ok(());
                }
                match crate::secret::encrypt_field(v) {
                    Some(e) => {
                        *v = e;
                        Ok(())
                    }
                    None if cfg!(windows) => Err("凭据加密失败，已取消保存".to_string()),
                    None => Ok(()),
                }
            };
            for s in disk.servers.iter_mut() {
                enc(&mut s.token)?;
            }
            if let Some(d) = disk.ducklog.as_mut() {
                enc(&mut d.access_token)?;
                enc(&mut d.refresh_token)?;
            }
            enc(&mut disk.settings.proxy_url)?;
            enc(&mut disk.settings.tmdb_api_key)?;
        }
        let text = serde_json::to_string_pretty(&disk)
            .map_err(|e| format!("序列化配置失败: {e}"))?;
        let tmp: PathBuf = path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("写配置失败: {e}"))?;
        std::fs::rename(&tmp, path).map_err(|e| format!("保存配置失败: {e}"))?;
        Ok(())
    }

    pub fn active_server(&self) -> Option<StoredServer> {
        let active = self.active_server_id.as_ref()?;
        self.servers.iter().find(|s| &s.id == active).cloned()
    }
}

/// 前端 Settings 形状（契约）。ducklog_logged_in / ducklog_username 由 token 状态派生，
/// set_settings 时忽略前端回传的这两个字段。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SettingsDto {
    pub anime4k_default: String,
    pub cache_mb: i64,
    pub ducklog_client_id: String,
    /// 首页区块编排（JSON 数组字符串）。反序列化缺失时为空串，
    /// apply_settings 把空串视为「没传、保留现值」，避免旧前端
    /// 保存其他设置时把编排冲回默认；恢复默认请显式传默认 JSON。
    #[serde(default)]
    pub home_layout: String,
    /// 0.4.0 新增字段一律 Option + serde default：旧前端 set_settings
    /// 没传时反序列化为 None，apply_settings 视为「没传、保留现值」，
    /// 不冲掉新设置；get_settings 永远回 Some(具体值)，序列化后
    /// 前端看到的就是契约形状（普通值，非 null）。
    #[serde(default)]
    pub danmu_enabled: Option<bool>,
    #[serde(default)]
    pub danmu_api_url: Option<String>,
    #[serde(default)]
    pub danmu_opacity: Option<f64>,
    #[serde(default)]
    pub danmu_font_size: Option<i64>,
    #[serde(default)]
    pub danmu_speed: Option<f64>,
    #[serde(default)]
    pub proxy_enabled: Option<bool>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default)]
    pub screenshot_dir: Option<String>,
    #[serde(default)]
    pub anime4k_restore: Option<bool>,
    #[serde(default)]
    pub anime4k_enhance: Option<bool>,
    #[serde(default)]
    pub proxy_mode: Option<String>,
    #[serde(default)]
    pub ignore_ssl: Option<bool>,
    #[serde(default)]
    pub hwdec: Option<String>,
    #[serde(default)]
    pub gpu_adapter: Option<String>,
    #[serde(default)]
    pub sdr_to_hdr: Option<bool>,
    #[serde(default)]
    pub playback_engine: Option<String>,
    #[serde(default)]
    pub hdr_output: Option<bool>,
    #[serde(default)]
    pub sub_style: Option<String>,
    #[serde(default)]
    pub sub_font: Option<String>,
    #[serde(default)]
    pub sub_color: Option<String>,
    #[serde(default)]
    pub sub2_style: Option<String>,
    #[serde(default)]
    pub sub2_font: Option<String>,
    #[serde(default)]
    pub sub2_color: Option<String>,
    #[serde(default)]
    pub danmu_style: Option<String>,
    #[serde(default)]
    pub danmu_font: Option<String>,
    #[serde(default)]
    pub danmu_color: Option<String>,
    #[serde(default)]
    pub danmu_force_override: Option<bool>,
    #[serde(default)]
    pub danmu_line_height: Option<f64>,
    #[serde(default)]
    pub danmu_anti_occlusion: Option<bool>,
    #[serde(default)]
    pub danmu_buffer_sync: Option<bool>,
    #[serde(default)]
    pub image_cache_mb: Option<i64>,
    #[serde(default)]
    pub image_cache_refresh_days: Option<i64>,
    #[serde(default)]
    pub play_cache_keep: Option<bool>,
    #[serde(default)]
    pub play_cache_dir: Option<String>,
    #[serde(default)]
    pub library_virtual: Option<bool>,
    #[serde(default)]
    pub list_animation: Option<bool>,
    #[serde(default)]
    pub tmdb_api_key: Option<String>,
    #[serde(default)]
    pub ducklog_logged_in: bool,
    #[serde(default)]
    pub ducklog_username: Option<String>,
}

impl Config {
    /// 生效的 DuckLog client_id：用户覆盖优先，空则内置默认。
    pub fn effective_ducklog_client_id(&self) -> String {
        let cid = self.settings.ducklog_client_id.trim();
        if cid.is_empty() { DEFAULT_DUCKLOG_CLIENT_ID.to_string() } else { cid.to_string() }
    }

    pub fn settings_dto(&self) -> SettingsDto {
        SettingsDto {
            anime4k_default: self.settings.anime4k_default.clone(),
            cache_mb: self.settings.cache_mb,
            ducklog_client_id: if self.settings.ducklog_client_id.trim().is_empty() {
                DEFAULT_DUCKLOG_CLIENT_ID.to_string()
            } else {
                self.settings.ducklog_client_id.clone()
            },
            // 存量值也过一遍校验：手改坏了 config 也只回退默认编排
            home_layout: validate_home_layout(&self.settings.home_layout),
            // 0.4.0 字段：存量值同样过校验/钳制再回前端，永远 Some
            danmu_enabled: Some(self.settings.danmu_enabled),
            danmu_api_url: Some({
                let u = normalize_danmu_api_url(&self.settings.danmu_api_url);
                if u == default_danmu_api_url() { String::new() } else { u }
            }),
            danmu_opacity: Some(validate_danmu_opacity(self.settings.danmu_opacity)),
            danmu_font_size: Some(validate_danmu_font_size(self.settings.danmu_font_size)),
            danmu_speed: Some(validate_danmu_speed(self.settings.danmu_speed)),
            proxy_enabled: Some(self.settings.proxy_enabled),
            proxy_url: Some(self.settings.proxy_url.clone()),
            screenshot_dir: Some(self.settings.screenshot_dir.clone()),
            anime4k_restore: Some(self.settings.anime4k_restore),
            anime4k_enhance: Some(self.settings.anime4k_enhance),
            proxy_mode: Some(self.effective_proxy_mode()),
            ignore_ssl: Some(self.settings.ignore_ssl),
            hwdec: Some(validate_enum(&self.settings.hwdec, &["auto","d3d11-copy","d3d11","no"], "auto")),
            gpu_adapter: Some(self.settings.gpu_adapter.clone()),
            sdr_to_hdr: Some(self.settings.sdr_to_hdr),
            playback_engine: Some(validate_enum(&self.settings.playback_engine, &["texture","wid"], "texture")),
            hdr_output: Some(self.settings.hdr_output),
            sub_style: Some(validate_enum(&self.settings.sub_style, &["default","outline","box"], "outline")),
            sub_font: Some(if self.settings.sub_font.trim().is_empty() { "Microsoft YaHei UI".into() } else { self.settings.sub_font.clone() }),
            sub_color: Some(validate_color(&self.settings.sub_color, "#FFFFFF")),
            sub2_style: Some(validate_enum(&self.settings.sub2_style, &["default","outline","box"], "outline")),
            sub2_font: Some(if self.settings.sub2_font.trim().is_empty() { "Microsoft YaHei UI".into() } else { self.settings.sub2_font.clone() }),
            sub2_color: Some(validate_color(&self.settings.sub2_color, "#FFE9A8")),
            danmu_style: Some(validate_enum(&self.settings.danmu_style, &["scroll","top","bottom"], "scroll")),
            danmu_font: Some(if self.settings.danmu_font.trim().is_empty() { "Microsoft YaHei UI".into() } else { self.settings.danmu_font.clone() }),
            danmu_color: Some(validate_color(&self.settings.danmu_color, "#FFFFFF")),
            danmu_force_override: Some(self.settings.danmu_force_override),
            danmu_line_height: Some(clamp_finite(if self.settings.danmu_line_height == 0.0 { 1.3 } else { self.settings.danmu_line_height }, 1.0, 2.5, 1.3)),
            danmu_anti_occlusion: Some(self.settings.danmu_anti_occlusion),
            danmu_buffer_sync: Some(self.settings.danmu_buffer_sync),
            image_cache_mb: Some(if self.settings.image_cache_mb <= 0 { 512 } else { self.settings.image_cache_mb.clamp(64, 8192) }),
            image_cache_refresh_days: Some(if self.settings.image_cache_refresh_days <= 0 { 7 } else { self.settings.image_cache_refresh_days.clamp(1, 90) }),
            play_cache_keep: Some(self.settings.play_cache_keep),
            play_cache_dir: Some(self.settings.play_cache_dir.clone()),
            library_virtual: Some(self.settings.library_virtual),
            list_animation: Some(self.settings.list_animation),
            tmdb_api_key: Some(self.settings.tmdb_api_key.clone()),
            ducklog_logged_in: self.ducklog.is_some(),
            ducklog_username: self.ducklog.as_ref().and_then(|t| t.username.clone()),
        }
    }

    pub fn apply_settings(&mut self, dto: &SettingsDto) {
        let mode = dto.anime4k_default.trim().to_ascii_lowercase();
        self.settings.anime4k_default = match crate::anime4k::normalize_mode(&mode) {
            Some(m) => m.to_string(),
            None => "a-fast".to_string(),
        };
        self.settings.cache_mb = dto.cache_mb.clamp(64, 16384);
        let cid = dto.ducklog_client_id.trim();
        // 清空 = 恢复内置默认
        self.settings.ducklog_client_id = if cid.is_empty() {
            DEFAULT_DUCKLOG_CLIENT_ID.to_string()
        } else {
            cid.to_string()
        };
        // 首页编排：空串 = 前端没传（旧前端），保留现值；
        // 非空过校验，非法（超长/非数组/形状不对）回退默认编排。
        if !dto.home_layout.trim().is_empty() {
            self.settings.home_layout = validate_home_layout(&dto.home_layout);
        }
        // 0.4.0 字段：None = 旧前端没传，保留现值；Some 才校验落盘。
        if let Some(enabled) = dto.danmu_enabled {
            self.settings.danmu_enabled = enabled;
        }
        if let Some(url) = &dto.danmu_api_url {
            // 超长视为坏值保留现值；空串 = 用内置默认（normalize 处理）
            if url.trim().len() <= 512 {
                let n = normalize_danmu_api_url(url);
                self.settings.danmu_api_url =
                    if n == default_danmu_api_url() { String::new() } else { n };
            }
        }
        if let Some(opacity) = dto.danmu_opacity {
            self.settings.danmu_opacity = validate_danmu_opacity(opacity);
        }
        if let Some(font_size) = dto.danmu_font_size {
            self.settings.danmu_font_size = validate_danmu_font_size(font_size);
        }
        if let Some(speed) = dto.danmu_speed {
            self.settings.danmu_speed = validate_danmu_speed(speed);
        }
        if let Some(enabled) = dto.proxy_enabled {
            self.settings.proxy_enabled = enabled;
        }
        if let Some(url) = &dto.proxy_url {
            match util::validate_proxy_url(url) {
                Ok(Some(valid)) => self.settings.proxy_url = valid,
                Ok(None) => self.settings.proxy_url = String::new(),
                Err(_) => {} // 非法代理保留旧值，不假成功落盘
            }
        }
        if let Some(v) = dto.anime4k_restore {
            self.settings.anime4k_restore = v;
        }
        if let Some(v) = dto.anime4k_enhance {
            self.settings.anime4k_enhance = v;
        }

        if let Some(v) = &dto.proxy_mode {
            if !v.trim().is_empty() {
                self.settings.proxy_mode = validate_enum(v, &["direct","system","custom"], "direct");
                self.settings.proxy_enabled = self.settings.proxy_mode == "custom";
            }
        }
        if let Some(v) = dto.ignore_ssl { self.settings.ignore_ssl = v; }
        if let Some(v) = &dto.hwdec { if !v.trim().is_empty() { self.settings.hwdec = validate_enum(v, &["auto","d3d11-copy","d3d11","no"], "auto"); } }
        if let Some(v) = &dto.gpu_adapter { self.settings.gpu_adapter = validate_short_text(v, 128); }
        if let Some(v) = dto.sdr_to_hdr { self.settings.sdr_to_hdr = v; }
        if let Some(v) = &dto.playback_engine { if !v.trim().is_empty() { self.settings.playback_engine = validate_enum(v, &["texture","wid"], "texture"); } }
        if let Some(v) = dto.hdr_output { self.settings.hdr_output = v; }
        if let Some(v) = &dto.sub_style { if !v.trim().is_empty() { self.settings.sub_style = validate_enum(v, &["default","outline","box"], "outline"); } }
        if let Some(v) = &dto.sub_font { self.settings.sub_font = validate_short_text(v, 64); }
        if let Some(v) = &dto.sub_color { if !v.trim().is_empty() { self.settings.sub_color = validate_color(v, "#FFFFFF"); } }
        if let Some(v) = &dto.sub2_style { if !v.trim().is_empty() { self.settings.sub2_style = validate_enum(v, &["default","outline","box"], "outline"); } }
        if let Some(v) = &dto.sub2_font { self.settings.sub2_font = validate_short_text(v, 64); }
        if let Some(v) = &dto.sub2_color { if !v.trim().is_empty() { self.settings.sub2_color = validate_color(v, "#FFE9A8"); } }
        if let Some(v) = &dto.danmu_style { if !v.trim().is_empty() { self.settings.danmu_style = validate_enum(v, &["scroll","top","bottom"], "scroll"); } }
        if let Some(v) = &dto.danmu_font { self.settings.danmu_font = validate_short_text(v, 64); }
        if let Some(v) = &dto.danmu_color { if !v.trim().is_empty() { self.settings.danmu_color = validate_color(v, "#FFFFFF"); } }
        if let Some(v) = dto.danmu_force_override { self.settings.danmu_force_override = v; }
        if let Some(v) = dto.danmu_line_height { self.settings.danmu_line_height = clamp_finite(v, 1.0, 2.5, 1.3); }
        if let Some(v) = dto.danmu_anti_occlusion { self.settings.danmu_anti_occlusion = v; }
        if let Some(v) = dto.danmu_buffer_sync { self.settings.danmu_buffer_sync = v; }
        if let Some(v) = dto.image_cache_mb { self.settings.image_cache_mb = v.clamp(64, 8192); }
        if let Some(v) = dto.image_cache_refresh_days { self.settings.image_cache_refresh_days = v.clamp(1, 90); }
        if let Some(v) = dto.play_cache_keep { self.settings.play_cache_keep = v; }
        if let Some(v) = dto.library_virtual { self.settings.library_virtual = v; }
        if let Some(v) = dto.list_animation { self.settings.list_animation = v; }
        if let Some(v) = &dto.tmdb_api_key { self.settings.tmdb_api_key = validate_short_text(v, 200); }
        if let Some(v) = &dto.play_cache_dir { if v.trim().len() <= 1024 { self.settings.play_cache_dir = v.trim().to_string(); } }
        if let Some(dir) = &dto.screenshot_dir {
            if dir.trim().len() <= 1024 {
                self.settings.screenshot_dir = dir.trim().to_string();
            }
        }
    }

    pub fn effective_proxy_mode(&self) -> String {
        let m = validate_enum(&self.settings.proxy_mode, &["direct","system","custom"], "");
        if !m.is_empty() { return m; }
        if self.settings.proxy_enabled { "custom".into() } else { "system".into() } // 0.5.10 默认系统代理
    }

    /// 生效的代理：按模式取自定义/系统代理，直连返回 None。
    pub fn effective_proxy(&self) -> Option<String> {
        match self.effective_proxy_mode().as_str() {
            "custom" => match crate::util::validate_proxy_url(&self.settings.proxy_url) {
                Ok(v) => v,
                Err(e) => { crate::util::log(&format!("[proxy] 自定义代理地址无效，本次直连: {e}")); None }
            },
            "system" => crate::util::system_proxy(),
            _ => None,
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch3_flags_default_on_and_roundtrip() {
        // 0.6.8: 旧 config 无 library_virtual/list_animation 时缺省开
        let text = r#"{"servers":[],"active_server_id":null,
            "settings":{"anime4k_default":"a-fast","cache_mb":1024,
            "ducklog_client_id":"abc"},"ducklog":null,"device_id":"t"}"#;
        let mut cfg: Config = serde_json::from_str(text).unwrap();
        assert!(cfg.settings.library_virtual);
        assert!(cfg.settings.list_animation);
        assert_eq!(cfg.settings_dto().library_virtual, Some(true));
        // 关掉虚拟滚动 = 回退老网格；None（旧前端没传）保留现值
        let mut dto = cfg.settings_dto();
        dto.library_virtual = Some(false);
        dto.list_animation = Some(false);
        cfg.apply_settings(&dto);
        assert!(!cfg.settings.library_virtual);
        assert!(!cfg.settings.list_animation);
        let mut dto2 = cfg.settings_dto();
        dto2.library_virtual = None;
        dto2.list_animation = None;
        cfg.apply_settings(&dto2);
        assert!(!cfg.settings.library_virtual);
        assert!(!cfg.settings.list_animation);
    }

    #[test]
    fn home_layout_default_is_valid() {
        assert_eq!(validate_home_layout(DEFAULT_HOME_LAYOUT), DEFAULT_HOME_LAYOUT);
        let parsed: serde_json::Value =
            serde_json::from_str(DEFAULT_HOME_LAYOUT).unwrap();
        let ids: Vec<&str> = parsed
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["resume", "favorites", "bento", "latest", "libraries"]);
    }

    #[test]
    fn home_layout_validation_fallbacks() {
        // 合法自定义编排原样保留（含 visible=false 与未知 id，给前端留扩展）
        let custom = r#"[{"id":"latest","visible":false},{"id":"future-block","visible":true}]"#;
        assert_eq!(validate_home_layout(custom), custom);
        // 非法形状一律回退默认
        for bad in [
            "",
            "   ",
            "not json",
            "{}",
            "[]",
            "[1,2]",
            r#"[{"visible":true}]"#,
            r#"[{"id":""}]"#,
            r#"[{"id":123}]"#,
            r#"[{"id":"resume","visible":"yes"}]"#,
        ] {
            assert_eq!(
                validate_home_layout(bad),
                DEFAULT_HOME_LAYOUT,
                "应回退默认: {bad}"
            );
        }
        // 超长回退
        let long = format!("[{{\"id\":\"{}\"}}]", "x".repeat(5000));
        assert_eq!(validate_home_layout(&long), DEFAULT_HOME_LAYOUT);
    }

    #[test]
    fn old_config_without_home_layout_still_loads() {
        // 0.1.x 旧 config：settings 里没有 home_layout
        let text = r#"{
            "servers": [],
            "active_server_id": null,
            "settings": {
                "anime4k_default": "hq",
                "cache_mb": 2048,
                "ducklog_client_id": "abc"
            },
            "ducklog": null,
            "device_id": "nep-emby-test"
        }"#;
        let cfg: Config = serde_json::from_str(text).unwrap();
        assert_eq!(cfg.settings.anime4k_default, "hq");
        assert_eq!(cfg.settings.home_layout, DEFAULT_HOME_LAYOUT);
        assert_eq!(cfg.settings_dto().home_layout, DEFAULT_HOME_LAYOUT);
    }

    #[test]
    fn apply_settings_home_layout_rules() {
        let mut cfg = Config::default();
        let custom = r#"[{"id":"libraries","visible":true},{"id":"resume","visible":false}]"#;
        let mut dto = cfg.settings_dto();
        dto.home_layout = custom.to_string();
        cfg.apply_settings(&dto);
        assert_eq!(cfg.settings.home_layout, custom);
        // 空串 = 没传，保留现值（旧前端保存其他设置不冲编排）
        let mut dto2 = cfg.settings_dto();
        dto2.home_layout = String::new();
        cfg.apply_settings(&dto2);
        assert_eq!(cfg.settings.home_layout, custom);
        // 非法值回退默认
        let mut dto3 = cfg.settings_dto();
        dto3.home_layout = "garbage".to_string();
        cfg.apply_settings(&dto3);
        assert_eq!(cfg.settings.home_layout, DEFAULT_HOME_LAYOUT);
    }

    #[test]
    fn old_config_with_dark_theme_ignored_and_cleaned() {
        // 老 config：settings 带已删的 theme:"dark"，应被忽略且保存后清理
        let text = r#"{
            "servers": [],
            "active_server_id": null,
            "settings": {
                "anime4k_default": "fast",
                "cache_mb": 1024,
                "ducklog_client_id": "abc",
                "home_layout": "[{\"id\":\"resume\",\"visible\":true}]",
                "theme": "dark"
            },
            "ducklog": null,
            "device_id": "nep-emby-test"
        }"#;
        let cfg: Config = serde_json::from_str(text).unwrap();
        let saved = serde_json::to_value(&cfg).unwrap();
        assert!(saved["settings"].get("theme").is_none(), "theme 字段应已清理");
        assert!(cfg.settings.danmu_enabled);
        assert_eq!(cfg.settings.danmu_api_url, ""); // 内置默认不落明文
        assert_eq!(cfg.settings.danmu_opacity, 0.85);
        assert_eq!(cfg.settings.danmu_font_size, 22);
        assert_eq!(cfg.settings.danmu_speed, 1.0);
        // DTO 回前端永远是具体值（序列化非 null）
        let dto = cfg.settings_dto();
        assert_eq!(dto.danmu_enabled, Some(true));
        let json = serde_json::to_value(&dto).unwrap();
        assert!(json.get("theme").is_none());
        assert_eq!(json["danmu_api_url"], ""); // 默认地址不回前端显示
        assert_eq!(json["danmu_font_size"], 22);
    }

    #[test]
    fn apply_settings_old_frontend_keeps_new_fields() {
        // 先存一份非默认的新字段
        let mut cfg = Config::default();
        let mut dto = cfg.settings_dto();
        dto.danmu_enabled = Some(false);
        dto.danmu_api_url = Some("https://dm.example.com/".to_string());
        dto.danmu_opacity = Some(0.5);
        dto.danmu_font_size = Some(30);
        dto.danmu_speed = Some(1.5);
        cfg.apply_settings(&dto);
        assert!(!cfg.settings.danmu_enabled);
        // 尾斜杠被规范化掉
        assert_eq!(cfg.settings.danmu_api_url, "https://dm.example.com");
        assert_eq!(cfg.settings.danmu_opacity, 0.5);
        assert_eq!(cfg.settings.danmu_font_size, 30);
        assert_eq!(cfg.settings.danmu_speed, 1.5);

        // 旧前端回传：JSON 里根本没有新字段 -> None -> 全部保留现值
        let old_json = r#"{
            "anime4k_default": "hq",
            "cache_mb": 2048,
            "ducklog_client_id": "abc",
            "home_layout": ""
        }"#;
        let old_dto: SettingsDto = serde_json::from_str(old_json).unwrap();
        assert!(old_dto.danmu_enabled.is_none());
        cfg.apply_settings(&old_dto);
        assert!(!cfg.settings.danmu_enabled);
        assert_eq!(cfg.settings.danmu_api_url, "https://dm.example.com");
        assert_eq!(cfg.settings.danmu_opacity, 0.5);
        assert_eq!(cfg.settings.danmu_font_size, 30);
        assert_eq!(cfg.settings.danmu_speed, 1.5);
        // 旧字段照常生效
        assert_eq!(cfg.settings.anime4k_default, "a-hq");
        assert_eq!(cfg.settings.cache_mb, 2048);
    }

    #[test]
    fn apply_settings_danmu_validation() {
        let mut cfg = Config::default();
        let mut dto = cfg.settings_dto();
        // 数值钳制
        dto.danmu_opacity = Some(2.0);
        dto.danmu_font_size = Some(100);
        dto.danmu_speed = Some(0.1);
        cfg.apply_settings(&dto);
        assert_eq!(cfg.settings.danmu_opacity, 1.0);
        assert_eq!(cfg.settings.danmu_font_size, 40);
        assert_eq!(cfg.settings.danmu_speed, 0.5);
        dto.danmu_opacity = Some(0.0);
        dto.danmu_font_size = Some(1);
        dto.danmu_speed = Some(9.0);
        cfg.apply_settings(&dto);
        assert_eq!(cfg.settings.danmu_opacity, 0.1);
        assert_eq!(cfg.settings.danmu_font_size, 14);
        assert_eq!(cfg.settings.danmu_speed, 2.0);
        // 非有限值回退默认（手改 config / 前端坏值）
        assert_eq!(validate_danmu_opacity(f64::NAN), DEFAULT_DANMU_OPACITY);
        assert_eq!(validate_danmu_speed(f64::INFINITY), DEFAULT_DANMU_SPEED);

        // API 地址：清空=内置默认；超长保留现值
        dto.danmu_api_url = Some(format!("  {}///  ", default_danmu_api_url()));
        cfg.apply_settings(&dto);
        assert_eq!(cfg.settings.danmu_api_url, ""); // 内置默认不落明文
        dto.danmu_api_url = Some("x".repeat(600));
        cfg.apply_settings(&dto);
        assert_eq!(cfg.settings.danmu_api_url, ""); // 内置默认不落明文
        dto.danmu_api_url = Some("".to_string());
        cfg.apply_settings(&dto);
        assert_eq!(cfg.settings.danmu_api_url, "");
        assert!(normalize_danmu_api_url("").starts_with("https://"));
        assert_eq!(cfg.settings_dto().danmu_api_url.as_deref(), Some(""));
    }

    #[test]
    fn secret_migration_plain_load_dirty_and_bad_cipher_cleared() {
        let dir = std::env::temp_dir().join(format!("yiemby-cfg-test-{}", util::now_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        // 老明文：加载保留明文且 dirty（启动回写迁移加密）
        std::fs::write(&path, r#"{"servers":[{"id":"s1","name":"a","address":"https://h/emby","username":"u","user_id":"1","token":"plain-token"}],
            "settings":{"anime4k_default":"a-fast","cache_mb":1024,"ducklog_client_id":"x","proxy_url":"http://user:pw@127.0.0.1:7890","tmdb_api_key":"tmdbkey"},
            "ducklog":{"access_token":"at","refresh_token":"rt","expires_at":0,"username":null},"device_id":"d1"}"#).unwrap();
        let (cfg, dirty) = Config::load(&path);
        assert!(dirty);
        assert_eq!(cfg.servers[0].token, "plain-token");
        assert_eq!(cfg.settings.proxy_url, "http://user:pw@127.0.0.1:7890");
        // 保存后重读：值不丢（Windows 上落盘为密文，非 Windows 明文）
        cfg.save(&path).unwrap();
        let disk = std::fs::read_to_string(&path).unwrap();
        #[cfg(windows)]
        {
            assert!(!disk.contains("plain-token"));
            assert!(!disk.contains("user:pw"));
            assert!(disk.contains(crate::secret::PREFIX));
        }
        let (cfg2, _) = Config::load(&path);
        assert_eq!(cfg2.servers[0].token, "plain-token");
        assert_eq!(cfg2.ducklog.as_ref().unwrap().refresh_token, "rt");
        // 坏密文：清空字段 + 备份原文件，不崩
        std::fs::write(&path, r#"{"servers":[{"id":"s1","name":"a","address":"https://h/emby","username":"u","user_id":"1","token":"enc:dpapi:v1:AAAA"}],
            "settings":{"anime4k_default":"a-fast","cache_mb":1024,"ducklog_client_id":"x"},"device_id":"d1"}"#).unwrap();
        let (cfg3, _dirty3) = Config::load(&path);
        // 解密失败保留密文，不覆盖为空凭据（DS P2）
        assert_eq!(cfg3.servers[0].token, "enc:dpapi:v1:AAAA");
        assert!(std::fs::read_dir(&dir).unwrap().flatten()
            .any(|e| e.file_name().to_string_lossy().contains("enc-backup")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
