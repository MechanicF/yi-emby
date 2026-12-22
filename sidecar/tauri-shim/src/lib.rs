use std::io::Write;

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll};

pub use yi_macros::command;

static STDOUT_LOCK: Mutex<()> = Mutex::new(());
pub static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
pub static SCALE_X1000: AtomicIsize = AtomicIsize::new(1000);

pub fn emit_line(event: &str, payload: serde_json::Value) {
    let _g = STDOUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let line = serde_json::json!({ "event": event, "payload": payload }).to_string();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}
pub fn respond_line(v: serde_json::Value) {
    let _g = STDOUT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{}", v.to_string());
    let _ = out.flush();
}

#[derive(Clone, Default)]
pub struct AppHandle;
impl AppHandle {
    pub fn restart(&self) -> ! {
        std::process::exit(0);
    }
}
impl tauri_plugin_updater::UpdaterExt for AppHandle {
    fn updater_builder(&self) -> tauri_plugin_updater::UpdaterBuilder {
        tauri_plugin_updater::UpdaterBuilder
    }
}
pub trait Emitter {
    fn emit<S: serde::Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), String>;
}
impl Emitter for AppHandle {
    fn emit<S: serde::Serialize + Clone>(&self, event: &str, payload: S) -> Result<(), String> {
        emit_line(event, serde_json::to_value(payload).unwrap_or(serde_json::Value::Null));
        Ok(())
    }
}

pub struct State<'a, T>(pub &'a T);
impl<'a, T> State<'a, T> {
    pub fn inner(&self) -> &'a T {
        self.0
    }
}
impl<'a, T> std::ops::Deref for State<'a, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}

#[derive(Clone, Copy)]
pub struct Hwnd(pub isize);
#[derive(Clone, Copy)]
pub enum Theme {
    Light,
    Dark,
}
#[derive(Clone, Default)]
pub struct WebviewWindow;
impl WebviewWindow {
    pub fn hwnd(&self) -> Result<Hwnd, String> {
        let h = MAIN_HWND.load(Ordering::Relaxed);
        if h == 0 {
            Err("主窗口句柄未注入".to_string())
        } else {
            Ok(Hwnd(h))
        }
    }
    pub fn scale_factor(&self) -> Result<f64, String> {
        Ok(SCALE_X1000.load(Ordering::Relaxed) as f64 / 1000.0)
    }
    pub fn set_fullscreen(&self, fullscreen: bool) -> Result<(), String> {
        emit_line("__window_fullscreen", serde_json::json!({ "fullscreen": fullscreen }));
        Ok(())
    }
    pub fn set_theme(&self, _theme: Option<Theme>) -> Result<(), String> {
        Ok(())
    }
}

pub mod async_runtime {
    use super::*;
    pub fn spawn_blocking<F, T>(f: F) -> Pin<Box<dyn Future<Output = Result<T, String>> + Send>>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        Box::pin(BlockingFuture { rx })
    }
    struct BlockingFuture<T> {
        rx: std::sync::mpsc::Receiver<T>,
    }
    impl<T> Future for BlockingFuture<T> {
        type Output = Result<T, String>;
        fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
            match self.rx.try_recv() {
                Ok(v) => Poll::Ready(Ok(v)),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    // 简单自旋轮询：sidecar 命令本就阻塞式处理
                    match self.rx.try_recv() {
                        Ok(v) => Poll::Ready(Ok(v)),
                        Err(_) => Poll::Pending,
                    }
                }
                Err(_) => Poll::Ready(Err("后台任务异常".to_string())),
            }
        }
    }
}
