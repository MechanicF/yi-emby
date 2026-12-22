//! 小工具：随机数、base64url、时间、日志脱敏。
//! 日志纪律：任何地方都不打印 token / 密码 / 完整带 api_key 的 URL；
//! 需要记录 URL 时先过 `redact_url`。

use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

// ---------------------------------------------------------------------------
// 文件日志（app 数据目录 yiemby.log）：真机问题靠它定位。
// 纪律：只记路径/状态码/耗时/错误摘要，URL 先过 redact_url，
// 绝不记 token / 密码 / code_verifier。文件超 1MB 自动截断重写。
// ---------------------------------------------------------------------------

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();
static LOG_LOCK: Mutex<()> = Mutex::new(());

pub fn set_log_path(path: PathBuf) {
    let _ = LOG_PATH.set(path);
}

pub fn log(msg: &str) {
    eprintln!("[yiemby] {msg}");
    let Some(path) = LOG_PATH.get() else { return };
    let _guard = LOG_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    rotate_if_needed(path);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {}", now_unix(), msg);
    }
}

/// 日志轮转封顶（0.6.4）：单文件 1MB，保留 yiemby.log + .1 + .2，
/// 总量 ≤3MB。旧版超限整文件删除，排障证据全丢；轮转保留近两代。
pub fn rotate_if_needed(path: &std::path::Path) {
    if std::fs::metadata(path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let p1 = path.with_extension("log.1");
        let p2 = path.with_extension("log.2");
        let _ = std::fs::remove_file(&p2);
        let _ = std::fs::rename(&p1, &p2);
        let _ = std::fs::rename(path, &p1);
    }
}

/// 数据目录整理（0.6.4）：config 根目录只留 config.json，日志迁
/// logs/ 子目录。旧位置日志合并进新位置（尾部 1MB）后删除旧文件，
/// 迁移兼容：老用户升级不丢排障日志，config/tokens 原地不动。
pub fn migrate_logs(config_dir: &std::path::Path) -> std::path::PathBuf {
    let logs = config_dir.join("logs");
    let _ = std::fs::create_dir_all(&logs);
    for name in ["yiemby.log", "yiemby.log.1", "yiemby.log.2", "mpv.log"] {
        let old = config_dir.join(name);
        let new = logs.join(name);
        if !old.is_file() { continue; }
        if !new.exists() {
            if std::fs::rename(&old, &new).is_err() {
                let _ = std::fs::copy(&old, &new);
                let _ = std::fs::remove_file(&old);
            }
        } else if let Ok(data) = std::fs::read(&old) {
            let tail = &data[data.len().saturating_sub(1_000_000)..];
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&new) {
                use std::io::Write as _;
                let _ = f.write_all(tail);
            }
            let _ = std::fs::remove_file(&old);
        }
    }
    // 旧位置 danmu.ass 一并清理（新位置 cache/danmu/）
    let _ = std::fs::remove_file(config_dir.join("danmu.ass"));
    logs
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 随机字节：Windows 用 BCryptGenRandom（系统首选 RNG），
/// Unix 读 /dev/urandom，兜底用时间+pid+计数器做 sha256 链（仅最后手段）。
pub fn random_bytes(n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];

    #[cfg(windows)]
    {
        // Raw BCrypt FFI (avoids windows-crate version clash with Tauri).
        #[link(name = "bcrypt")]
        extern "system" {
            fn BCryptGenRandom(alg: *mut core::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
        }
        const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x00000002;
        let status = unsafe {
            BCryptGenRandom(core::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG)
        };
        if status == 0 { return buf; }
    }

    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
            if f.read_exact(&mut buf).is_ok() {
                return buf;
            }
        }
    }

    // 兜底（理论上走不到）：sha256 链扩展。
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut seed = format!(
        "{}-{}-{}-{:p}",
        now_nanos(),
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst),
        &buf
    )
    .into_bytes();
    let mut filled = 0;
    while filled < n {
        let digest = Sha256::digest(&seed);
        let take = (n - filled).min(digest.len());
        buf[filled..filled + take].copy_from_slice(&digest[..take]);
        filled += take;
        seed = digest.to_vec();
    }
    buf
}

pub fn random_hex(bytes: usize) -> String {
    random_bytes(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

const B64URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64url 无填充编码（PKCE code_verifier / code_challenge 用）。
pub fn base64url(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 4).div_ceil(3));
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64URL[(n >> 18) as usize & 63] as char);
        out.push(B64URL[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64URL[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL[n as usize & 63] as char);
        }
    }
    out
}

pub fn sha256_base64url(input: &str) -> String {
    base64url(&Sha256::digest(input.as_bytes()))
}

/// URL 脱敏：去掉 query 里 api_key / token / access_token 等敏感参数值，
/// 只保留 scheme://host/path 供日志定位问题。
/// 掩掉 URL userinfo 里的密码：scheme://user:pass@host -> scheme://user:***@host。
/// 代理地址带账号密码时日志/报错一律先过这里。
pub fn redact_userinfo(url: &str) -> String {
    let Some(scheme_end) = url.find("://") else { return url.to_string() };
    let rest = &url[scheme_end + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    let Some(at) = authority.rfind('@') else { return url.to_string() };
    let userinfo = &authority[..at];
    let Some(colon) = userinfo.find(':') else { return url.to_string() };
    format!(
        "{}://{}:***@{}",
        &url[..scheme_end],
        &userinfo[..colon],
        &rest[at + 1..]
    )
}

pub fn redact_url(url: &str) -> String {
    let redacted = redact_userinfo(url);
    let url: &str = &redacted;
    let (base, query) = match url.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (url, None),
    };
    match query {
        None => base.to_string(),
        Some(q) => {
            let redacted: Vec<String> = q
                .split('&')
                .map(|pair| {
                    let key = pair.split('=').next().unwrap_or("");
                    if matches!(
                        key.to_ascii_lowercase().as_str(),
                        "api_key" | "token" | "access_token" | "refresh_token" | "password" | "pw" | "code" | "code_verifier" | "code_challenge" | "state" | "client_id"
                    ) {
                        format!("{key}=***")
                    } else {
                        pair.to_string()
                    }
                })
                .collect();
            format!("{base}?{}", redacted.join("&"))
        }
    }
}

/// 脱敏任意文本里内嵌的 URL（mpv.log 行里会出现带 api_key 的流地址）：
/// 找到 http(s):// 起始，截到空白/引号/尖括号为止，逐个过 redact_url。
/// URL 之外的 `api_key=xxx` 裸参数也一并打码。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn redact_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let pos = ["http://", "https://", "socks5://", "socks5h://"]
            .iter()
            .filter_map(|scheme| rest.find(scheme))
            .min();
        let Some(pos) = pos else {
            out.push_str(&redact_bare_secrets(rest));
            break;
        };
        out.push_str(&redact_bare_secrets(&rest[..pos]));
        let url_and_tail = &rest[pos..];
        let end = url_and_tail
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')' | ']'))
            .unwrap_or(url_and_tail.len());
        out.push_str(&redact_url(&url_and_tail[..end]));
        rest = &url_and_tail[end..];
    }
    out
}

/// 打码文本里裸露的 `api_key=值` / `token=值` 等（不在 URL 里的情况）。
#[cfg_attr(not(windows), allow(dead_code))]
fn redact_bare_secrets(text: &str) -> String {
    let mut out = text.to_string();
    for key in ["api_key=", "access_token=", "refresh_token=", "token="] {
        let mut search_from = 0;
        loop {
            let Some(rel) = out[search_from..].to_ascii_lowercase().find(key) else {
                break;
            };
            let val_start = search_from + rel + key.len();
            let val_end = out[val_start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '&' | '"' | '\'' | '<' | '>' | ')' | ']' | ','))
                .map(|i| val_start + i)
                .unwrap_or(out.len());
            if val_end > val_start {
                out.replace_range(val_start..val_end, "***");
            }
            search_from = val_start + 3;
            if search_from >= out.len() {
                break;
            }
        }
    }
    out
}

/// 读日志文件尾部（脱敏后）供排障：只读最后 64KB，取最后 max_lines 行，
/// 总长截到 max_chars。文件不存在/读失败返回空串，绝不 panic。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn log_tail_redacted(path: &std::path::Path, max_lines: usize, max_chars: usize) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(64 * 1024);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buf);
    tail_lines_redacted(&text, max_lines, max_chars)
}

/// 纯逻辑版尾部截取（可单测）：最后 max_lines 行 -> 逐行脱敏 -> 总长截断。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn tail_lines_redacted(text: &str, max_lines: usize, max_chars: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let skip = lines.len().saturating_sub(max_lines);
    let joined = lines[skip..]
        .iter()
        .map(|l| redact_text(l.trim_end()))
        .collect::<Vec<_>>()
        .join(" | ");
    truncate(&joined, max_chars)
}

/// 截断服务端错误响应体，避免把整页 HTML 灌进错误信息。
pub fn truncate(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push('…');
    }
    out
}


// ---------------------------------------------------------------------------
// 本地代理（0.5.1）：全局当前代理，set_settings/启动时写入，改后即时生效。
// Emby/DuckLog/弹幕的 ureq Agent 构建时读这里；mpv 启动参数读这里。
// 密码只存在 config 与内存，日志一律 redact_userinfo。
// ---------------------------------------------------------------------------

static CURRENT_PROXY: Mutex<Option<String>> = Mutex::new(None);
static IGNORE_SSL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_ignore_ssl(v: bool) {
    IGNORE_SSL.store(v, std::sync::atomic::Ordering::Relaxed);
    if v { log("[tls] 已忽略 SSL 证书校验（用户开启）"); }
}
pub fn ignore_ssl() -> bool { IGNORE_SSL.load(std::sync::atomic::Ordering::Relaxed) }

/// 系统代理：环境变量优先，Windows 再读 WinINET 注册表 ProxyEnable/ProxyServer。
pub fn system_proxy() -> Option<String> {
    for k in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"] {
        if let Ok(v) = std::env::var(k) {
            let v = v.trim().to_string();
            if !v.is_empty() {
                let cand = if v.contains("://") { v } else { format!("http://{v}") };
                if let Ok(Some(p)) = validate_proxy_url(&cand) { return Some(p); }
            }
        }
    }
    #[cfg(windows)]
    {
        let query = |name: &str| -> Option<String> {
            let out = std::process::Command::new("reg")
                .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "/v", name])
                .output().ok()?;
            let text = String::from_utf8_lossy(&out.stdout);
            text.lines().find(|l| l.contains(name))
                .and_then(|l| l.split_whitespace().last().map(|v| v.to_string()))
        };
        if query("ProxyEnable").as_deref() == Some("0x1") {
            if let Some(server) = query("ProxyServer") {
                // 形态 host:port 或 http=host:port;https=host:port
                let picked = server.split(';')
                    .find_map(|part| part.strip_prefix("https=").or_else(|| part.strip_prefix("http=")))
                    .unwrap_or(&server);
                let cand = format!("http://{}", picked.trim());
                if let Ok(Some(p)) = validate_proxy_url(&cand) { return Some(p); }
            }
        }
    }
    None
}

/// 校验代理地址：http:// 或 socks5:// host:port，可带 user:pass@。
/// 返回规范化地址（去尾斜杠）或人话错误。空串 = 未填。
pub fn validate_proxy_url(raw: &str) -> Result<Option<String>, String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    if t.len() > 512 {
        return Err("代理地址太长".to_string());
    }
    // 裸 host:port（用户常填 192.168.1.6:7890）自动补 http://，
    // 此前直接报错被 effective_proxy 静默吞掉，表现为代理完全无效。
    let t_owned;
    let t = if t.contains("://") { t } else { t_owned = format!("http://{t}"); &t_owned };
    let lower = t.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        &t[t.len() - r.len()..]
    } else if let Some(r) = lower.strip_prefix("socks5://") {
        &t[t.len() - r.len()..]
    } else {
        return Err("代理地址需以 http:// 或 socks5:// 开头".to_string());
    };
    let authority = rest.split('/').next().unwrap_or("");
    let hostport = authority.rsplit('@').next().unwrap_or("");
    let (host, port) = hostport
        .rsplit_once(':')
        .ok_or_else(|| "代理地址需带端口，如 http://127.0.0.1:7890".to_string())?;
    if host.trim().is_empty() {
        return Err("代理地址缺少主机".to_string());
    }
    match port.parse::<u16>() {
        Ok(0) | Err(_) => return Err("代理端口不正确".to_string()),
        _ => {}
    }
    Ok(Some(t.trim_end_matches('/').to_string()))
}

pub fn set_current_proxy(proxy: Option<String>) {
    let desc = proxy
        .as_deref()
        .map(redact_userinfo)
        .unwrap_or_else(|| "直连".to_string());
    *CURRENT_PROXY.lock().unwrap_or_else(|e| e.into_inner()) = proxy;
    log(&format!("[proxy] 当前代理: {desc}"));
}

pub fn current_proxy() -> Option<String> {
    CURRENT_PROXY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// 给 AgentBuilder 挂当前代理（无代理/地址非法则直连，非法只记脱敏日志）。
pub fn with_current_proxy(mut builder: ureq::AgentBuilder) -> ureq::AgentBuilder {
    // 忽略 SSL 全局生效（Emby/DuckLog/弹幕/TMDB 共用此入口，0.5.10 验证接通）
    if ignore_ssl() {
        builder = builder.tls_config(std::sync::Arc::new(no_verify_tls_config()));
    }
    match current_proxy() {
        Some(url) => match ureq::Proxy::new(&url) {
            Ok(proxy) => builder.proxy(proxy),
            Err(e) => {
                log(&format!("[proxy] 代理地址无法解析（{}），本次直连: {e}", redact_userinfo(&url)));
                builder
            }
        },
        None => builder,
    }
}

/// 忽略证书校验的 rustls 配置（用户显式开启，默认关）。
pub fn no_verify_tls_config() -> rustls::ClientConfig {
    #[derive(Debug)]
    struct NoVerify;
    impl rustls::client::danger::ServerCertVerifier for NoVerify {
        fn verify_server_cert(
            &self,
            _e: &rustls::pki_types::CertificateDer<'_>,
            _i: &[rustls::pki_types::CertificateDer<'_>],
            _n: &rustls::pki_types::ServerName<'_>,
            _o: &[u8],
            _t: rustls::pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            _m: &[u8],
            _c: &rustls::pki_types::CertificateDer<'_>,
            _d: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
        }
        fn verify_tls13_signature(
            &self,
            _m: &[u8],
            _c: &rustls::pki_types::CertificateDer<'_>,
            _d: &rustls::DigitallySignedStruct,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_known_vectors() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        // 含 +/ 的字节应映射到 -_
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn redact_text_embedded_url_and_bare_secret() {
        let line = "[cplayer] Playing: https://video.1e.lol/Videos/9/stream.mkv?Static=true&api_key=SECRET123 (Video)";
        let r = redact_text(line);
        assert!(!r.contains("SECRET123"), "{r}");
        assert!(r.contains("api_key=***"));
        assert!(r.contains("Static=true"));
        let bare = redact_text("failed api_key=ABCDEF retry");
        assert!(!bare.contains("ABCDEF"), "{bare}");
        assert!(bare.contains("api_key=***"));
        // 无 URL 无密钥原样保留
        assert_eq!(redact_text("vo/gpu-next: init failed"), "vo/gpu-next: init failed");
    }

    #[test]
    fn tail_lines_takes_last_and_redacts() {
        let text = "line1\nline2 https://h/x?api_key=S3CR3T\n\nline3\nline4\n";
        let tail = tail_lines_redacted(text, 2, 1000);
        assert!(tail.starts_with("line3"), "{tail}");
        assert!(tail.contains("line4"));
        assert!(!tail.contains("line1"));
        let tail_all = tail_lines_redacted(text, 10, 1000);
        assert!(!tail_all.contains("S3CR3T"), "{tail_all}");
        // 总长截断
        let long = "x".repeat(500);
        assert!(tail_lines_redacted(&long, 5, 50).chars().count() <= 51);
        assert_eq!(tail_lines_redacted("", 5, 50), "");
    }

    #[test]
    fn redact_strips_api_key() {
        let u = "https://h.example/emby/Videos/1/stream.mkv?Static=true&api_key=SECRET";
        let r = redact_url(u);
        assert!(!r.contains("SECRET"));
        assert!(r.contains("api_key=***"));
        assert!(r.contains("Static=true"));
    }

    #[test]
    fn log_rotation_and_migration() {
        let dir = std::env::temp_dir().join(format!("yiemby-util-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 迁移：旧位置日志进 logs/，旧 danmu.ass 清理，config 不动
        std::fs::write(dir.join("yiemby.log"), "old-log\n").unwrap();
        std::fs::write(dir.join("mpv.log"), "old-mpv\n").unwrap();
        std::fs::write(dir.join("danmu.ass"), "x").unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        let logs = migrate_logs(&dir);
        assert_eq!(std::fs::read_to_string(logs.join("yiemby.log")).unwrap(), "old-log\n");
        assert!(logs.join("mpv.log").is_file());
        assert!(!dir.join("yiemby.log").exists());
        assert!(!dir.join("danmu.ass").exists());
        assert!(dir.join("config.json").is_file());
        // 轮转：超 1MB 滚 .1，再超滚 .2，总量封顶三代
        let big = vec![b'x'; 1_000_001];
        std::fs::write(logs.join("yiemby.log"), &big).unwrap();
        rotate_if_needed(&logs.join("yiemby.log"));
        assert!(!logs.join("yiemby.log").exists());
        assert!(logs.join("yiemby.log.1").is_file());
        std::fs::write(logs.join("yiemby.log"), &big).unwrap();
        rotate_if_needed(&logs.join("yiemby.log"));
        assert!(logs.join("yiemby.log.2").is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn proxy_validate_and_redact() {
        assert_eq!(validate_proxy_url("").unwrap(), None);
        assert_eq!(
            validate_proxy_url("http://127.0.0.1:7890/").unwrap().as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert!(validate_proxy_url("socks5://user:pass@127.0.0.1:1080").is_ok());
        assert_eq!(validate_proxy_url("192.168.1.6:7890").unwrap().as_deref(), Some("http://192.168.1.6:7890"));
        assert!(validate_proxy_url("http://127.0.0.1").is_err());
        assert!(validate_proxy_url("ftp://127.0.0.1:21").is_err());
        let r = redact_userinfo("socks5://user:secret@127.0.0.1:1080");
        assert_eq!(r, "socks5://user:***@127.0.0.1:1080");
        assert!(!redact_text("--http-proxy=http://u:p@h:1 x").contains("u:p@"));
    }
}
