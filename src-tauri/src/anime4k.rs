//! Anime4K 着色器链选择（纯逻辑 + 文件存在性过滤）。
//!
//! 官方 v4.0.1 预设链（GLSL_Instructions.md）：模式 A/B/C 与
//! 二级模式 A+A/B+B/C+A，各有 Fast（M/S）与 HQ（VL/M）两档。
//! 模式 id：off/auto/fast(=a-fast 兼容旧值)/hq(=a-hq)/
//! a-fast a-hq b-fast b-hq c-fast c-hq aa-fast aa-hq bb-fast bb-hq
//! ca-fast ca-hq。
//! Restore 开关关时去掉链中 Restore* 步；增强开关开时链尾追加
//! Darken+Thin（Fast 档 Fast 版、HQ 档 HQ 版）。
//!
//! 分辨率适配（按源视频宽度）：
//! - >= 3840（4K 源）：不挂（再超分无意义且极吃 GPU）
//! - >= 1920（1080p 源）：只挂链中 Restore（去噪/修复，不超分）；
//!   C 模式无 Restore 时挂 Upscale_Denoise 前的 Clamp 也不挂，返回空
//! - < 1920 或宽度未知：全链

use std::path::{Path, PathBuf};

pub const MODES: &[&str] = &[
    "off", "a-fast", "a-hq", "b-fast", "b-hq", "c-fast", "c-hq",
    "aa-fast", "aa-hq", "bb-fast", "bb-hq", "ca-fast", "ca-hq",
];

pub fn normalize_mode(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "off" => Some("off"),
        "fast" => Some("a-fast"),
        "hq" => Some("a-hq"),
        m => MODES.iter().copied().find(|&x| x == m),
    }
}

fn chain(mode: &str) -> &'static [&'static str] {
    match mode {
        "a-fast" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Upscale_CNN_x2_S.glsl"],
        "a-hq" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_VL.glsl","Anime4K_Upscale_CNN_x2_VL.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Upscale_CNN_x2_M.glsl"],
        "b-fast" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_Soft_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Upscale_CNN_x2_S.glsl"],
        "b-hq" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_Soft_VL.glsl","Anime4K_Upscale_CNN_x2_VL.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Upscale_CNN_x2_M.glsl"],
        "c-fast" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Upscale_Denoise_CNN_x2_M.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Upscale_CNN_x2_S.glsl"],
        "c-hq" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Upscale_Denoise_CNN_x2_VL.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Upscale_CNN_x2_M.glsl"],
        "aa-fast" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Restore_CNN_S.glsl","Anime4K_Upscale_CNN_x2_S.glsl"],
        "aa-hq" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_VL.glsl","Anime4K_Upscale_CNN_x2_VL.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Restore_CNN_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl"],
        "bb-fast" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_Soft_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Restore_CNN_Soft_S.glsl","Anime4K_Upscale_CNN_x2_S.glsl"],
        "bb-hq" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Restore_CNN_Soft_VL.glsl","Anime4K_Upscale_CNN_x2_VL.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Restore_CNN_Soft_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl"],
        "ca-fast" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Upscale_Denoise_CNN_x2_M.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Restore_CNN_S.glsl","Anime4K_Upscale_CNN_x2_S.glsl"],
        "ca-hq" => &["Anime4K_Clamp_Highlights.glsl","Anime4K_Upscale_Denoise_CNN_x2_VL.glsl","Anime4K_AutoDownscalePre_x2.glsl","Anime4K_AutoDownscalePre_x4.glsl","Anime4K_Restore_CNN_M.glsl","Anime4K_Upscale_CNN_x2_M.glsl"],
        _ => &[],
    }
}

/// 解析 play 命令的 anime4k 参数到实际档位：
/// - 明确模式（含旧 fast/hq）原样归一化
/// - "auto"/未知：is_anime 才开，档位取 settings 默认
///   （settings 为 off/未知时用 a-fast），真人关
pub fn resolve_mode(requested: &str, is_anime: bool, settings_default: &str) -> String {
    if let Some(m) = normalize_mode(requested) {
        return m.to_string();
    }
    if !is_anime {
        return "off".to_string();
    }
    match normalize_mode(settings_default) {
        Some(m) if m != "off" => m.to_string(),
        _ => "a-fast".to_string(),
    }
}

/// 按档位 + 源宽 + Restore/增强开关选出着色器文件名列表。
pub fn chain_file_names(mode: &str, source_width: i64) -> Vec<&'static str> {
    chain_file_names_opts(mode, source_width, true, false)
}

pub fn chain_file_names_opts(
    mode: &str,
    source_width: i64,
    restore: bool,
    enhance: bool,
) -> Vec<&'static str> {
    let Some(mode) = normalize_mode(mode) else { return Vec::new() };
    if mode == "off" || source_width >= 3840 {
        return Vec::new();
    }
    let full = chain(mode);
    let mut names: Vec<&'static str> = if source_width >= 1920 {
        // 1080p 只挂 Clamp + 第一个 Restore（DS P2：复合模式串联
        // 两个 Restore 无中间 Upscale 会出伪影；C 模式无 Restore 不挂）
        match full.iter().copied().find(|n| n.contains("Restore")) {
            Some(r) => vec!["Anime4K_Clamp_Highlights.glsl", r],
            None => Vec::new(),
        }
    } else {
        full.to_vec()
    };
    if !restore {
        names.retain(|n| !n.contains("Restore"));
    }
    if enhance && !names.is_empty() {
        if mode.ends_with("-hq") {
            names.push("Anime4K_Darken_HQ.glsl");
            names.push("Anime4K_Thin_HQ.glsl");
        } else {
            names.push("Anime4K_Darken_Fast.glsl");
            names.push("Anime4K_Thin_Fast.glsl");
        }
    }
    names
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
    build_glsl_shaders_arg_opts(mode, source_width, resource_dir, true, false)
}

pub fn build_glsl_shaders_arg_opts(
    mode: &str,
    source_width: i64,
    resource_dir: Option<&Path>,
    restore: bool,
    enhance: bool,
) -> String {
    let names = chain_file_names_opts(mode, source_width, restore, enhance);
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
        assert_eq!(resolve_mode("auto", true, "fast"), "a-fast");
        assert_eq!(resolve_mode("auto", true, "hq"), "a-hq");
        assert_eq!(resolve_mode("auto", true, "bb-hq"), "bb-hq");
        assert_eq!(resolve_mode("auto", true, "off"), "a-fast");
        assert_eq!(resolve_mode("auto", false, "hq"), "off");
    }

    #[test]
    fn explicit_mode_wins_and_legacy_maps() {
        assert_eq!(resolve_mode("off", true, "hq"), "off");
        assert_eq!(resolve_mode("hq", false, "fast"), "a-hq");
        assert_eq!(resolve_mode("FAST", false, "off"), "a-fast");
        assert_eq!(resolve_mode("C+A-HQ", false, "off"), "off"); // 非法 id 走 auto
        assert_eq!(resolve_mode("ca-hq", false, "off"), "ca-hq");
        assert_eq!(resolve_mode("aa-fast", false, "off"), "aa-fast");
    }

    #[test]
    fn official_chains() {
        // B = Restore_Soft, C = Upscale_Denoise 无 Restore
        assert!(chain_file_names("b-fast", 1280).contains(&"Anime4K_Restore_CNN_Soft_M.glsl"));
        let c = chain_file_names("c-hq", 1280);
        assert!(c.contains(&"Anime4K_Upscale_Denoise_CNN_x2_VL.glsl"));
        assert!(!c.iter().any(|n| n.contains("Restore")));
        // A+A 两段 Restore
        let aa = chain_file_names("aa-hq", 1280);
        assert_eq!(aa.iter().filter(|n| n.contains("Restore")).count(), 2);
        assert!(aa.contains(&"Anime4K_Restore_CNN_M.glsl"));
        // C+A 尾段 Restore_M
        assert!(chain_file_names("ca-fast", 1280).contains(&"Anime4K_Restore_CNN_S.glsl"));
        // 所有模式链文件都存在于随包 shaders（名字拼写防回归）
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/shaders");
        if dir.is_dir() {
            for m in MODES {
                for n in chain_file_names_opts(m, 1280, true, true) {
                    assert!(dir.join(n).is_file(), "{m} 缺 {n}");
                }
            }
        }
    }

    #[test]
    fn restore_and_enhance_toggles() {
        let no_restore = chain_file_names_opts("aa-fast", 1280, false, false);
        assert!(!no_restore.iter().any(|n| n.contains("Restore")));
        let enhanced = chain_file_names_opts("a-hq", 1280, true, true);
        assert!(enhanced.contains(&"Anime4K_Darken_HQ.glsl"));
        assert!(enhanced.contains(&"Anime4K_Thin_HQ.glsl"));
        let enhanced_fast = chain_file_names_opts("b-fast", 1280, true, true);
        assert!(enhanced_fast.contains(&"Anime4K_Darken_Fast.glsl"));
    }

    #[test]
    fn chain_by_resolution() {
        assert_eq!(chain_file_names("fast", 1920), vec!["Anime4K_Clamp_Highlights.glsl", "Anime4K_Restore_CNN_M.glsl"]);
        assert_eq!(chain_file_names("aa-hq", 1920).len(), 2);
        assert_eq!(chain_file_names("hq", 2560), vec!["Anime4K_Clamp_Highlights.glsl", "Anime4K_Restore_CNN_VL.glsl"]);
        assert!(chain_file_names("c-fast", 1920).is_empty());
        assert!(chain_file_names("ca-hq", 3840).is_empty());
        assert!(chain_file_names("off", 1280).is_empty());
        assert_eq!(chain_file_names("hq", 0).len(), 6);
    }
}
