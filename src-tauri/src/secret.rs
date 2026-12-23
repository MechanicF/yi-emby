//! 凭据落盘加密（0.6.13）：Windows DPAPI（CryptProtectData，当前用户
//! 范围，与 Electron safeStorage 在 Windows 上的后端相同）。config 的
//! 所有权在 sidecar，故直接调 crypt32，避免明文经 IPC 往返主进程、
//! 也避免主进程解密后明文落盘的窗口期。
//! 格式：enc:dpapi:v1:<base64>；无前缀 = 老明文，加载时标记迁移、
//! 下次保存自动加密。非 Windows（开发/验收）无 DPAPI，保持明文。

pub const PREFIX: &str = "enc:dpapi:v1:";

pub fn is_encrypted(v: &str) -> bool {
    v.starts_with(PREFIX)
}

/// 加密单个字段。空串原样；已加密原样（防双重加密）。
/// 返回 None = 本平台不可用或加密失败（调用方决定拒绝落盘还是明文）。
pub fn encrypt_field(plain: &str) -> Option<String> {
    if plain.is_empty() || is_encrypted(plain) {
        return Some(plain.to_string());
    }
    let blob = dpapi_protect(plain.as_bytes())?;
    Some(format!("{PREFIX}{}", b64_encode(&blob)))
}

/// 解密单个字段。无前缀 = 老明文原样返回；解密失败返回 None。
pub fn decrypt_field(value: &str) -> Option<String> {
    let Some(b64) = value.strip_prefix(PREFIX) else {
        return Some(value.to_string());
    };
    let blob = b64_decode(b64)?;
    let plain = dpapi_unprotect(&blob)?;
    String::from_utf8(plain).ok()
}

#[cfg(windows)]
fn dpapi_protect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi_call(data, true)
}
#[cfg(windows)]
fn dpapi_unprotect(data: &[u8]) -> Option<Vec<u8>> {
    dpapi_call(data, false)
}
#[cfg(not(windows))]
fn dpapi_protect(_data: &[u8]) -> Option<Vec<u8>> {
    None
}
#[cfg(not(windows))]
fn dpapi_unprotect(_data: &[u8]) -> Option<Vec<u8>> {
    None
}

#[cfg(windows)]
fn dpapi_call(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }
    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            data_in: *const DataBlob,
            desc: *const u16,
            entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void,
            prompt: *mut core::ffi::c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
        fn CryptUnprotectData(
            data_in: *const DataBlob,
            desc: *mut *mut u16,
            entropy: *const DataBlob,
            reserved: *mut core::ffi::c_void,
            prompt: *mut core::ffi::c_void,
            flags: u32,
            data_out: *mut DataBlob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;
    let input = DataBlob {
        cb_data: data.len() as u32,
        pb_data: data.as_ptr() as *mut u8,
    };
    let mut output = DataBlob { cb_data: 0, pb_data: std::ptr::null_mut() };
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 || output.pb_data.is_null() {
        return None;
    }
    let result = unsafe {
        std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec()
    };
    unsafe { LocalFree(output.pb_data as *mut core::ffi::c_void) };
    Some(result)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    // 严格校验填充：= 只能出现在末尾 1-2 个，其后不许有字符
    let pad = s.bytes().rev().take_while(|&c| c == b'=').count();
    if pad > 2 || s.len() % 4 != 0 {
        return None;
    }
    let mut vals = Vec::with_capacity(s.len());
    for c in s[..s.len() - pad].bytes() {
        let v = B64.iter().position(|&x| x == c)? as u32;
        vals.push(v);
    }
    let mut out = Vec::with_capacity(vals.len() * 3 / 4);
    for chunk in vals.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let mut n = chunk[0] << 18 | chunk[1] << 12;
        if chunk.len() > 2 {
            n |= chunk[2] << 6;
        }
        if chunk.len() > 3 {
            n |= chunk[3];
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn b64_roundtrip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"hello world!", &[0u8, 255, 128, 7]] {
            assert_eq!(b64_decode(&b64_encode(data)).unwrap(), data);
        }
        assert!(b64_decode("!!!").is_none());
    }

    #[test]
    fn plain_field_passes_through_decrypt() {
        assert_eq!(decrypt_field("old-plain-token").unwrap(), "old-plain-token");
        assert_eq!(decrypt_field("").unwrap(), "");
        assert!(!is_encrypted("old-plain-token"));
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_roundtrip_on_windows() {
        let enc = encrypt_field("secret-token-123").unwrap();
        assert!(is_encrypted(&enc));
        assert!(!enc.contains("secret-token-123"));
        assert_eq!(decrypt_field(&enc).unwrap(), "secret-token-123");
        // 已加密不双重加密
        assert_eq!(encrypt_field(&enc).unwrap(), enc);
    }
}
