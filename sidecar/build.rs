use std::io::Write;
fn main() {
    println!("cargo:rerun-if-env-changed=YIEMBY_TMDB_DEFAULT_KEY");
    let key = std::env::var("YIEMBY_TMDB_DEFAULT_KEY").unwrap_or_default();
    let encoded: Vec<String> = key.trim().bytes().map(|b| format!("{}", b ^ 0x5A)).collect();
    let out = std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("tmdb_default.rs");
    let mut f = std::fs::File::create(out).unwrap();
    writeln!(f, "pub static TMDB_DEFAULT_ENCODED: &[u8] = &[{}];", encoded.join(",")).unwrap();
}
