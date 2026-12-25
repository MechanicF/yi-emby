//! 本地图片代理 + 自管磁盘缓存（0.5.11）。
//! 海报/backdrop/章节/TMDB 图全部改写为 http://127.0.0.1:<port>/img?u=<base64url>，
//! 由本进程用 ureq 拉取（走全局代理 + 忽略SSL设置），落盘 cache/images/。
//! 图片缓存上限（MB）与更新间隔（天）真实生效：超限按 mtime 淘汰最旧，
//! 超过更新间隔的文件重新拉取。图片 URL 含 api_key 不再暴露给 WebView 网络层，
//! 且改代理后图片即时生效（不再依赖 WebView2 --proxy-server 重启）。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU16, AtomicU64, Ordering};
use std::collections::HashMap;
use std::time::Instant;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

static PORT: AtomicU16 = AtomicU16::new(0);
static CAP_MB: AtomicI64 = AtomicI64::new(512);
static REFRESH_DAYS: AtomicI64 = AtomicI64::new(7);
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
// beta.7 负缓存：上游真 404（章节图/无 tag 人物图）10 分钟内直接回 404，
// 不再每张重试两轮拖空白；缓存命中计数日志，证明请求真到了代理。
static NEG: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
static HITS: AtomicU64 = AtomicU64::new(0);
fn neg_fresh(url: &str) -> bool {
    let mut g = NEG.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    match m.get(url) { Some(t) if t.elapsed() < Duration::from_secs(600) => true, _ => { m.remove(url); false } }
}
fn neg_mark(url: &str) {
    let mut g = NEG.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() > 2000 { m.retain(|_, t| t.elapsed() < Duration::from_secs(600)); }
    m.insert(url.to_string(), Instant::now());
}

pub fn normalize_limits(cap_mb: i64, refresh_days: i64) -> (i64, i64) {
    // 旧配置缺字段时 serde default 给 0（真机日志上限 0MB/0天）：
    // 0 不是用户意图，回退默认 512MB/7天，绝不按 0 执行。
    let cap = if cap_mb <= 0 { 512 } else { cap_mb.clamp(64, 8192) };
    let days = if refresh_days <= 0 { 7 } else { refresh_days.clamp(1, 90) };
    (cap, days)
}

static PLAYING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 播放中图片拉取降并发（0.6.5）：海报批量拉取与播放流抢代理带宽，
/// 播放时并发 16->2，停播恢复。缓存命中不受影响。
pub fn set_playing(playing: bool) {
    PLAYING.store(playing, std::sync::atomic::Ordering::Relaxed);
}

pub fn set_limits(cap_mb: i64, refresh_days: i64) {
    let (cap_mb, refresh_days) = normalize_limits(cap_mb, refresh_days);
    CAP_MB.store(cap_mb, Ordering::Relaxed);
    REFRESH_DAYS.store(refresh_days, Ordering::Relaxed);
    if let Some(dir) = DIR.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        evict(&dir);
    }
}

/// 把远程图片 URL 改写成本地代理 URL；代理未启动时原样返回。
pub fn rewrite(url: &str) -> String {
    let port = PORT.load(Ordering::Relaxed);
    if port == 0 || !(url.starts_with("http://") || url.starts_with("https://")) {
        return url.to_string();
    }
    format!("yiemby-img://img/{port}/img?u={}", crate::util::base64url(url.as_bytes())) // beta.9：端口进路径——Chromium 会吃掉自定义协议 URL 的端口（beta.8 真机零请求、NC Electron45 复现实锤），主进程按路径端口转发
}

pub fn start(dir: PathBuf, cap_mb: i64, refresh_days: i64) {
    let (cap_mb, refresh_days) = normalize_limits(cap_mb, refresh_days);
    set_limits(cap_mb, refresh_days);
    let _ = std::fs::create_dir_all(&dir);
    *DIR.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.clone());
    let listener = match TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => {
            crate::util::log(&format!("[imgproxy] 监听失败，图片直连: {e}"));
            return;
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    PORT.store(port, Ordering::Relaxed);
    crate::util::log(&format!("[imgproxy] 本地图片代理 127.0.0.1:{port} 上限 {cap_mb}MB 更新间隔 {refresh_days}天"));
    let dir2 = dir.clone();
    std::thread::spawn(move || {
        let dir = dir2;
        for stream in listener.incoming() {
            match stream {
                Ok(s) => {
                    let dir = dir.clone();
                    std::thread::spawn(move || handle(s, &dir));
                }
                Err(_) => break,
            }
        }
    });
    evict(&dir);
}

/// 缓存键规范化（0.6.14 性能 B 档）：去掉 api_key/tag 易变参数，
/// 换 token/切服同图不再全缓存失效；图片内容变化靠更新间隔刷新。
fn cache_key_url(url: &str) -> String {
    // DS P2：参数顺序/r 重试参数/fragment 不得产生新键。
    let url = url.split('#').next().unwrap_or(url);
    match url.split_once('?') {
        None => url.to_string(),
        Some((base, q)) => {
            let mut kept: Vec<&str> = q.split('&').filter(|kv| {
                let k = kv.split('=').next().unwrap_or("");
                !k.is_empty()
                    && !k.eq_ignore_ascii_case("api_key")
                    && !k.eq_ignore_ascii_case("tag")
                    && !k.eq_ignore_ascii_case("r")
            }).collect();
            kept.sort_unstable();
            kept.dedup();
            if kept.is_empty() { base.to_string() } else { format!("{base}?{}", kept.join("&")) }
        }
    }
}

fn cache_file(dir: &PathBuf, url: &str) -> PathBuf {
    let hash = Sha256::digest(cache_key_url(url).as_bytes());
    let name: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    dir.join(name)
}

fn fresh(path: &PathBuf) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    if meta.len() == 0 {
        return false;
    }
    let Ok(mtime) = meta.modified() else { return false };
    let max_age = Duration::from_secs((REFRESH_DAYS.load(Ordering::Relaxed).max(1) as u64) * 86400);
    SystemTime::now().duration_since(mtime).map(|age| age < max_age).unwrap_or(false)
}

fn evict(dir: &PathBuf) {
    let cap = (CAP_MB.load(Ordering::Relaxed).max(64) as u64) * 1024 * 1024;
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if let Ok(m) = e.metadata() {
                // 不误删其他线程正在写的 tmp-*
                if m.is_file() && !e.file_name().to_string_lossy().contains(".tmp-") {
                    total += m.len();
                    files.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), e.path()));
                }
            }
        }
    }
    if total <= cap {
        return;
    }
    files.sort_by_key(|(t, _, _)| *t);
    for (_, len, path) in files {
        if total <= cap {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(s.len());
    for c in s.bytes() {
        vals.push(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => break,
            _ => return None,
        });
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        let mut acc: u32 = 0;
        for (i, v) in chunk.iter().enumerate() {
            acc |= (*v as u32) << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

fn handle(mut stream: std::net::TcpStream, dir: &PathBuf) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf = Vec::with_capacity(8192);
    let mut chunk = [0u8; 4096];
    while buf.len() < 65536 {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") { break; }
            }
            Err(_) => break,
        }
    }
    let req = String::from_utf8_lossy(&buf).to_string();
    let target = req.split_whitespace().nth(1).unwrap_or("");
    let encoded = target.split("u=").nth(1).unwrap_or("").split('&').next().unwrap_or("");
    let url = b64url_decode(encoded)
        .and_then(|b| String::from_utf8(b).ok())
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"));
    let Some(url) = url else {
        let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    };
    if neg_fresh(&url) {
        let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
        return;
    }
    let file = cache_file(dir, &url);
    // 坏缓存自愈（0.6.4）：旧版本可能把网关 HTML/截断图/0 字节写进
    // 缓存且 mtime 很新——此前 fresh() 命中后 is_image 过滤成 None
    // 直接 502，7 天内永不重试，整排空白。现：坏文件立即删+重拉。
    if let Ok(existing) = std::fs::read(&file) {
        if !is_complete_image(&existing) {
            crate::util::log(&format!(
                "[imgproxy] 坏缓存自愈 删除 {} 字节非完整图片并重拉 {}",
                existing.len(),
                crate::util::redact_url(&url)
            ));
            let _ = std::fs::remove_file(&file);
        }
    }
    // 0.6.3：命中不再整文件重写刷 mtime——并发读/写截断竞态会
    // 给浏览器 0 字节/半截图，切服批量加载时整排空白。
    // DS P2：fresh 命中但并发 rename/remove 导致读失败/半截时，
    // 不直接 502，落到网络重拉。
    let cached_fresh = if fresh(&file) {
        std::fs::read(&file).ok().filter(|b| is_complete_image(b))
    } else { None };
    let data: Option<Vec<u8>> = if cached_fresh.is_some() {
        let n = HITS.fetch_add(1, Ordering::Relaxed) + 1;
        if n % 50 == 0 { crate::util::log(&format!("[imgproxy] 磁盘缓存命中累计 {n} 张")); }
        cached_fresh
    } else {
        match fetch(&url) {
            Some(bytes) => {
                // 并发同 URL 各写各的 tmp，避免互相截断/rename 抢跑
                let uniq = format!("tmp-{}-{:?}", std::process::id(), std::thread::current().id());
                let tmp = file.with_extension(uniq.replace(['(', ')', ' '], ""));
                if std::fs::write(&tmp, &bytes).is_ok() {
                    // Windows rename 不覆盖已存在文件：先删旧再换，失败清 tmp
                    let _ = std::fs::remove_file(&file);
                    if std::fs::rename(&tmp, &file).is_err() {
                        let _ = std::fs::remove_file(&tmp);
                    }
                    evict(dir);
                }
                Some(bytes)
            }
            // 拉取失败回退旧缓存（过期完整图也比裂图强；坏图绝不回）
            None => std::fs::read(&file).ok().filter(|b| is_complete_image(b)),
        }
    };
    match data {
        Some(bytes) => {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: private, max-age=3600\r\nConnection: close\r\n\r\n",
                sniff(&bytes),
                bytes.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&bytes);
        }
        None => {
            if neg_fresh(&url) {
                crate::util::log(&format!("[imgproxy] 404 上游无此图 {}", crate::util::redact_url(&url)));
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
            } else {
                crate::util::log(&format!("[imgproxy] 502 无可用图片 {}", crate::util::redact_url(&url)));
                let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n");
            }
        }
    }
}

fn is_image(b: &[u8]) -> bool {
    sniff(b) != "application/octet-stream"
}

/// 完整性校验：截断的 JPEG/PNG/WebP/GIF 不算可用图（坏缓存自愈靠它）。
fn is_complete_image(b: &[u8]) -> bool {
    if b.len() < 16 || !is_image(b) {
        return false;
    }
    match sniff(b) {
        "image/jpeg" => b.ends_with(&[0xFF, 0xD9]),
        "image/png" => b.windows(4).any(|w| w == b"IEND"),
        "image/webp" => {
            b.len() >= 12
                && u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize + 8 <= b.len()
        }
        "image/gif" => b.last() == Some(&0x3B),
        // DS P2：BMP 头声明文件大小须与实际一致（截断即坏）
        "image/bmp" => b.len() >= 6
            && u32::from_le_bytes([b[2], b[3], b[4], b[5]]) as usize <= b.len()
            && u32::from_le_bytes([b[2], b[3], b[4], b[5]]) > 0,
        // AVIF：顶层 box 链须完整走完（任一 box 声明超界=截断）
        "image/avif" => {
            let mut off = 0usize;
            let mut ok = b.len() >= 8;
            while ok && off + 8 <= b.len() {
                let size = u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]) as usize;
                if size < 8 || off + size > b.len() { ok = false; break; }
                off += size;
            }
            ok && off == b.len()
        }
        _ => true,
    }
}

/// 从图片 URL query 提取 api_key（Emby token），给上游补鉴权头：
/// 部分服/反代只认 X-Emby-Token 头、忽略或剥离 query api_key，
/// 只带 query 时图片 401/403 而 API（带头）正常。
fn api_key_of(url: &str) -> Option<String> {
    let q = url.split_once('?')?.1;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k.eq_ignore_ascii_case("api_key") && !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

// 并发限流：首页一次几十张图，无限线程+每图新建 Agent 会把本地
// 代理（flclash 等）连接打爆，表现为整排超时。限 16 并发 + Agent 复用。
static FETCH_SEM: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
struct FetchPermit;
impl FetchPermit {
    fn acquire() -> Self {
        let (lock, cvar) = &FETCH_SEM;
        let mut n = lock.lock().unwrap_or_else(|e| e.into_inner());
        while *n >= if PLAYING.load(std::sync::atomic::Ordering::Relaxed) { 2 } else { 16 } {
            n = cvar.wait(n).unwrap_or_else(|e| e.into_inner());
        }
        *n += 1;
        FetchPermit
    }
}
impl Drop for FetchPermit {
    fn drop(&mut self) {
        let (lock, cvar) = &FETCH_SEM;
        let mut n = lock.lock().unwrap_or_else(|e| e.into_inner());
        *n = n.saturating_sub(1);
        cvar.notify_one();
    }
}

static AGENT_CACHE: Mutex<Option<(String, ureq::Agent)>> = Mutex::new(None);
fn shared_agent() -> ureq::Agent {
    let key = format!(
        "{}|{}",
        crate::util::current_proxy().unwrap_or_default(),
        crate::util::ignore_ssl()
    );
    let mut slot = AGENT_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((k, agent)) = slot.as_ref() {
        if *k == key {
            return agent.clone();
        }
    }
    let agent = crate::util::with_current_proxy(
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(20))
            .timeout(Duration::from_secs(30)),
    )
    .build();
    *slot = Some((key, agent.clone()));
    agent
}

fn fetch_once(url: &str) -> Result<Vec<u8>, String> {
    let agent = shared_agent();
    let mut req = agent
        .get(url)
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .set("Accept", "image/avif,image/webp,image/png,image/jpeg,*/*;q=0.8");
    if let Some(token) = api_key_of(url) {
        // 鉴权头全套（0.6.5 nyamedia 切服图片全灭）：部分服/反代只认
        // Authorization: MediaBrowser Token= 或 X-MediaBrowser-Token，
        // 只带 X-Emby-Token+query api_key 被 403。token 取自该图 URL
        // 自身 query（按服生成），切服不会串 token。
        req = req
            .set("X-Emby-Token", &token)
            .set("X-MediaBrowser-Token", &token)
            .set("Authorization", &format!("MediaBrowser Token=\"{token}\""))
            .set(
                "X-Emby-Authorization",
                &format!(
                    "MediaBrowser Client=\"YiEmby\", Device=\"Windows PC\", DeviceId=\"yiemby-imgproxy\", Version=\"{}\", Token=\"{token}\"",
                    env!("CARGO_PKG_VERSION")
                ),
            );
    }
    let started = std::time::Instant::now();
    let resp = match req.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let ctype = r.header("Content-Type").unwrap_or("").to_string();
            return Err(format!(
                "HTTP {code} content-type={ctype} {}ms",
                started.elapsed().as_millis()
            ));
        }
        Err(e) => {
            return Err(format!(
                "传输错误 {}ms: {}",
                started.elapsed().as_millis(),
                crate::util::redact_text(&e.to_string())
            ));
        }
    };
    let status = resp.status();
    let ctype = resp.header("Content-Type").unwrap_or("").to_string();
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(32 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读响应失败: {e}"))?;
    if !is_complete_image(&bytes) {
        return Err(format!(
            "HTTP {status} 非完整图片 content-type={ctype} {}字节 {}ms",
            bytes.len(),
            started.elapsed().as_millis()
        ));
    }
    crate::util::log(&format!(
        "[imgproxy] 拉取成功 HTTP {status} {} {}字节 {}ms 代理={} {}",
        sniff(&bytes),
        bytes.len(),
        started.elapsed().as_millis(),
        crate::util::current_proxy()
            .map(|p| crate::util::redact_userinfo(&p))
            .unwrap_or_else(|| "直连".into()),
        crate::util::redact_url(url)
    ));
    Ok(bytes)
}

fn fetch(url: &str) -> Option<Vec<u8>> {
    let _permit = FetchPermit::acquire();
    // 失败重试一次（代理瞬断/网关 5xx 常见），两次都记日志——
    // 此前失败零记录，真机日志里图片请求完全缺失、无从定位。
    for attempt in 1..=2 {
        match fetch_once(url) {
            Ok(bytes) => return Some(bytes),
            Err(e) => {
                if e.starts_with("HTTP 404") { neg_mark(url); return None; }
                crate::util::log(&format!(
                    "[imgproxy] 拉取失败(第{attempt}次) {e} 代理={} {}",
                    crate::util::current_proxy()
                        .map(|p| crate::util::redact_userinfo(&p))
                        .unwrap_or_else(|| "直连".into()),
                    crate::util::redact_url(url)
                ));
                if attempt == 1 {
                    std::thread::sleep(Duration::from_millis(400));
                }
            }
        }
    }
    None
}

fn sniff(b: &[u8]) -> &'static str {
    if b.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if b.starts_with(b"\x89PNG") {
        "image/png"
    } else if b.starts_with(b"RIFF") && b.len() >= 12 && &b[8..12] == b"WEBP" {
        "image/webp"
    } else if b.starts_with(b"GIF") {
        "image/gif"
    } else if b.starts_with(b"BM") {
        "image/bmp"
    } else if b.len() >= 12 && &b[4..8] == b"ftyp" && (&b[8..12] == b"avif" || &b[8..12] == b"avis") {
        "image/avif"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64url_roundtrip() {
        let url = "https://example.com/Items/1/Images/Primary?api_key=abc&tag=x/y+z";
        let enc = crate::util::base64url(url.as_bytes());
        assert_eq!(String::from_utf8(b64url_decode(&enc).unwrap()).unwrap(), url);
    }

    #[test]
    fn normalize_limits_zero_falls_back() {
        assert_eq!(normalize_limits(0, 0), (512, 7));
        assert_eq!(normalize_limits(-1, -5), (512, 7));
        assert_eq!(normalize_limits(1024, 14), (1024, 14));
        assert_eq!(normalize_limits(10, 999), (64, 90));
    }

    #[test]
    fn api_key_extraction() {
        assert_eq!(
            api_key_of("https://h/emby/Items/1/Images/Primary?maxWidth=360&api_key=tok123&tag=x").as_deref(),
            Some("tok123")
        );
        assert_eq!(api_key_of("https://image.tmdb.org/t/p/w500/a.jpg"), None);
    }

    #[test]
    fn complete_image_validation() {
        assert!(!is_complete_image(b"<html>403</html>"));
        assert!(!is_complete_image(&[0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3])); // 截断 JPEG
        let mut jpg = vec![0xFF, 0xD8];
        jpg.extend_from_slice(&[0u8; 32]);
        jpg.extend_from_slice(&[0xFF, 0xD9]);
        assert!(is_complete_image(&jpg));
    }

    #[test]
    fn cache_key_ignores_api_key_tag_and_order() {
        let a = cache_key_url("https://h/emby/Items/1/Images/Primary?maxWidth=300&quality=85&api_key=tokA&tag=t1");
        let b = cache_key_url("https://h/emby/Items/1/Images/Primary?tag=t2&quality=85&API_KEY=tokB&maxWidth=300&r=1#frag");
        assert_eq!(a, b);
        assert_eq!(a, "https://h/emby/Items/1/Images/Primary?maxWidth=300&quality=85");
        // 尺寸不同是不同图，不得串缓存
        let c = cache_key_url("https://h/emby/Items/1/Images/Primary?maxWidth=360&quality=85&api_key=tokA");
        assert_ne!(a, c);
        // 无 query / 只有易变参数
        assert_eq!(cache_key_url("https://h/a.jpg"), "https://h/a.jpg");
        assert_eq!(cache_key_url("https://h/a.jpg?api_key=x&tag=y"), "https://h/a.jpg");
    }

    #[test]
    fn rewrite_passthrough_when_not_started() {
        // PORT 可能已被其他测试启动；仅验证非 http 原样
        assert_eq!(rewrite("data:image/png;base64,xx"), "data:image/png;base64,xx");
    }
}
