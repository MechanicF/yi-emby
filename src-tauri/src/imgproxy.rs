//! 本地图片代理 + 自管磁盘缓存（0.5.11）。
//! 海报/backdrop/章节/TMDB 图全部改写为 http://127.0.0.1:<port>/img?u=<base64url>，
//! 由本进程用 ureq 拉取（走全局代理 + 忽略SSL设置），落盘 cache/images/。
//! 图片缓存上限（MB）与更新间隔（天）真实生效：超限按 mtime 淘汰最旧，
//! 超过更新间隔的文件重新拉取。图片 URL 含 api_key 不再暴露给 WebView 网络层，
//! 且改代理后图片即时生效（不再依赖 WebView2 --proxy-server 重启）。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, AtomicU16, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};

static PORT: AtomicU16 = AtomicU16::new(0);
static CAP_MB: AtomicI64 = AtomicI64::new(512);
static REFRESH_DAYS: AtomicI64 = AtomicI64::new(7);
static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_limits(cap_mb: i64, refresh_days: i64) {
    CAP_MB.store(cap_mb.clamp(64, 8192), Ordering::Relaxed);
    REFRESH_DAYS.store(refresh_days.clamp(1, 90), Ordering::Relaxed);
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
    format!("http://127.0.0.1:{port}/img?u={}", crate::util::base64url(url.as_bytes()))
}

pub fn start(dir: PathBuf, cap_mb: i64, refresh_days: i64) {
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

fn cache_file(dir: &PathBuf, url: &str) -> PathBuf {
    let hash = Sha256::digest(url.as_bytes());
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
    let file = cache_file(dir, &url);
    // 0.6.3：命中不再整文件重写刷 mtime——并发读/写截断竞态会
    // 给浏览器 0 字节/半截图，切服批量加载时整排空白。
    let data: Option<Vec<u8>> = if fresh(&file) {
        std::fs::read(&file).ok().filter(|b| is_image(b))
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
            // 拉取失败回退旧缓存（过期也比裂图强）
            None => std::fs::read(&file).ok().filter(|b| !b.is_empty()),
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
            let _ = stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }
}

fn is_image(b: &[u8]) -> bool {
    sniff(b) != "application/octet-stream"
}

fn fetch(url: &str) -> Option<Vec<u8>> {
    let agent = crate::util::with_current_proxy(
        ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(20))
            .timeout(Duration::from_secs(30)),
    )
    .build();
    let resp = agent.get(url).set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36").call().ok()?;
    let mut bytes = Vec::new();
    resp.into_reader().take(32 * 1024 * 1024).read_to_end(&mut bytes).ok()?;
    // 网关拦截页等非图片响应不落缓存、不回给浏览器（否则裂图被缓存 7 天）
    if bytes.is_empty() || !is_image(&bytes) {
        None
    } else {
        Some(bytes)
    }
}

fn sniff(b: &[u8]) -> &'static str {
    if b.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if b.starts_with(b"\x89PNG") {
        "image/png"
    } else if b.starts_with(b"RIFF") {
        "image/webp"
    } else if b.starts_with(b"GIF") {
        "image/gif"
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
    fn rewrite_passthrough_when_not_started() {
        // PORT 可能已被其他测试启动；仅验证非 http 原样
        assert_eq!(rewrite("data:image/png;base64,xx"), "data:image/png;base64,xx");
    }
}
