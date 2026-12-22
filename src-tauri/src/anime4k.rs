//! Anime4K 着色器链选择（纯逻辑 + 文件存在性过滤）。
//!
//! 档位组合采用 Anime4K 官方推荐的 Mode A：
//! - fast: Clamp_Highlights + Restore_CNN_M + Upscale_CNN_x2_M
//!         + AutoDownscalePre_x2/x4 + Upscale_CNN_x2_S
//! - hq:   Clamp_Highlights + Restore_CNN_VL + Upscale_CNN_x2_VL
//!         + AutoDownscalePre_x2/x4 + Upscale_CNN_x2_M
//!
//! 分辨率适配（按源视频宽度）：
//! - >= 3840（4K 源）：不挂（再超分无意义且极吃 GPU）
//! - >= 1920（1080p 源）：只挂对应档位的 Restore（去噪/修复，不超分）
//! - < 1920 或宽度未知：全链

use std::path::{Path, PathBuf};

pub const FAST_CHAIN: &[&str] = &[
    "Anime4K_Clamp_Highlights.glsl",
    "Anime4K_Restore_CNN_M.glsl",
    "Anime4K_Upscale_CNN_x2_M.glsl",
    "Anime4K_AutoDownscalePre_x2.glsl",
    "Anime4K_AutoDownscalePre_x4.glsl",
    "Anime4K_Upscale_CNN_x2_S.glsl",
];

pub const HQ_CHAIN: &[&str] = &[
    "Anime4K_Clamp_Highlights.glsl",
    "Anime4K_Restore_CNN_VL.glsl",
    "Anime4K_Upscale_CNN_x2_VL.glsl",
    "Anime4K_AutoDownscalePre_x2.glsl",
    "Anime4K_AutoDownscalePre_x4.glsl",
    "Anime4K_Upscale_CNN_x2_M.glsl",
];

/// 解析 play 命令的 anime4k 参数到实际档位：
/// - "off"/"fast"/"hq" 原样
/// - "auto"：is_anime 才开，档位取 settings 默认（settings 为 off 时用 fast），真人关
/// - 其他未知值按 auto 处理
pub fn resolve_mode(requested: &str, is_anime: bool, settings_default: &str) -> String {
    match requested.trim().to_ascii_lowercase().as_str() {
        "off" => "off".to_string(),
        "fast" => "fast".to_string(),
        "hq" => "hq".to_string(),
        _ => {
            if !is_anime {
                "off".to_string()
            } else {
                match settings_default.trim().to_ascii_lowercase().as_str() {
                    "hq" => "hq".to_string(),
                    _ => "fast".to_string(), // settings=fast 或 off 时 auto 默认 fast
                }
            }
        }
    }
}

/// 按档位 + 源宽选出着色器文件名列表（纯逻辑，可单测）。
pub fn chain_file_names(mode: &str, source_width: i64) -> Vec<&'static str> {
    let chain: &[&str] = match mode {
        "fast" => FAST_CHAIN,
        "hq" => HQ_CHAIN,
        _ => return Vec::new(),
    };
    if source_width >= 3840 {
        return Vec::new();
    }
    if source_width >= 1920 {
        // 只挂 Restore
        return chain
            .iter()
            .copied()
            .filter(|name| name.contains("Restore"))
            .collect();
    }
    chain.to_vec()
}

/// 定位 shaders 目录：resource 目录优先，其次 exe 同目录，
/// 开发期兜底源码树 resources/shaders。
pub fn shaders_dir(resource_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = resource_dir {
        candidates.push(dir.join("shaders"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("shaders"));
            candidates.push(parent.join("resources").join("shaders"));
        }
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("shaders"),
    );
    candidates.into_iter().find(|p| p.is_dir())
}

/// 拼 mpv `glsl-shaders` 参数值：只包含实际存在的文件，
/// 缺失的逐个打日志警告（真实 .glsl 由协调者放入，缺失不中断播放）。
/// 返回空字符串表示不挂任何着色器。
pub fn build_glsl_shaders_arg(mode: &str, source_width: i64, resource_dir: Option<&Path>) -> String {
    let names = chain_file_names(mode, source_width);
    if names.is_empty() {
        return String::new();
    }
    let Some(dir) = shaders_dir(resource_dir) else {
        crate::util::log(&format!("[anime4k] 未找到 shaders 目录，跳过 Anime4K（mode={mode}）"));
        return String::new();
    };
    let mut paths: Vec<String> = Vec::new();
    for name in names {
        let path = dir.join(name);
        if path.is_file() {
            paths.push(path.to_string_lossy().into_owned());
        } else {
            crate::util::log(&format!("[anime4k] 着色器文件不存在，跳过: {}", path.display()));
        }
    }
    // mpv 路径列表分隔符：Windows 用 ';'，其余平台用 ':'
    #[cfg(windows)]
    let sep = ";";
    #[cfg(not(windows))]
    let sep = ":";
    paths.join(sep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_only_for_anime() {
        assert_eq!(resolve_mode("auto", true, "fast"), "fast");
        assert_eq!(resolve_mode("auto", true, "hq"), "hq");
        // settings 默认 off 时，auto 对动画仍默认 fast
        assert_eq!(resolve_mode("auto", true, "off"), "fast");
        // 真人内容 auto 关闭
        assert_eq!(resolve_mode("auto", false, "hq"), "off");
    }

    #[test]
    fn explicit_mode_wins() {
        assert_eq!(resolve_mode("off", true, "hq"), "off");
        assert_eq!(resolve_mode("hq", false, "fast"), "hq");
        assert_eq!(resolve_mode("FAST", false, "off"), "fast");
    }

    #[test]
    fn chain_by_resolution() {
        // 720p 全链
        let names = chain_file_names("fast", 1280);
        assert_eq!(names.len(), FAST_CHAIN.len());
        assert!(names.contains(&"Anime4K_Restore_CNN_M.glsl"));
        assert!(names.contains(&"Anime4K_Upscale_CNN_x2_M.glsl"));
        // 1080p 只挂 Restore
        assert_eq!(
            chain_file_names("fast", 1920),
            vec!["Anime4K_Restore_CNN_M.glsl"]
        );
        assert_eq!(
            chain_file_names("hq", 2560),
            vec!["Anime4K_Restore_CNN_VL.glsl"]
        );
        // 4K 不挂
        assert!(chain_file_names("hq", 3840).is_empty());
        assert!(chain_file_names("fast", 7680).is_empty());
        // off 不挂；宽度未知（0）按全链
        assert!(chain_file_names("off", 1280).is_empty());
        assert_eq!(chain_file_names("hq", 0).len(), HQ_CHAIN.len());
    }
}
