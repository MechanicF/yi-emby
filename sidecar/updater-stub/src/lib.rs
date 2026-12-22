//! Electron 版热更新由 electron-updater 负责，sidecar 的 check/install
//! 命令只返回「不可用」，Electron 主进程会拦截这两个命令。
use std::future::Future;
use std::pin::Pin;

pub struct UpdaterBuilder;
impl UpdaterBuilder {
    pub fn proxy(self, _url: url::Url) -> Self { self }
    pub fn build(self) -> Result<Updater, String> {
        Err("Electron 版请通过应用内更新检查".to_string())
    }
}
pub struct Updater;
pub struct Update { pub version: String, pub body: Option<String> }
impl Update {
    pub fn download_and_install<F, G>(&self, _f: F, _g: G) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>>
    where F: FnMut(usize, Option<u64>) + Send + 'static, G: FnOnce() + Send + 'static {
        Box::pin(async { Err("不可用".to_string()) })
    }
}
impl Updater {
    pub fn check(&self) -> Pin<Box<dyn Future<Output = Result<Option<Update>, String>> + Send>> {
        Box::pin(async { Err("不可用".to_string()) })
    }
}
pub trait UpdaterExt {
    fn updater_builder(&self) -> UpdaterBuilder;
}
