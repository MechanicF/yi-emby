use std::io::Write;

fn main() {
    // 0.5.8: 内置默认 TMDB Key 由构建环境注入（YIEMBY_TMDB_DEFAULT_KEY），
    // XOR 编码后写入 OUT_DIR 生成文件；源码与开源仓不含明文。
    // 未注入时生成空数组，运行时回退用户自定义 Key / 服务器热门。
    println!("cargo:rerun-if-env-changed=YIEMBY_TMDB_DEFAULT_KEY");
    let key = std::env::var("YIEMBY_TMDB_DEFAULT_KEY").unwrap_or_default();
    let encoded: Vec<String> = key.trim().bytes().map(|b| format!("{}", b ^ 0x5A)).collect();
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("tmdb_default.rs");
    let mut f = std::fs::File::create(out).unwrap();
    writeln!(f, "pub static TMDB_DEFAULT_ENCODED: &[u8] = &[{}];", encoded.join(",")).unwrap();
    tauri_build::build()
}
