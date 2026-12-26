//! mpv 内嵌播放（Windows：--wid 子窗口 + JSON IPC 命名管道）。
//!
//! - 找 mpv.exe：resource 目录 mpv/mpv.exe > exe 同目录 > PATH
//! - IPC：--input-ipc-server=\\.\pipe\nep-emby-mpv-<pid>-<随机>，JSON 行协议
//! - 启动降级链：嵌入 gpu-next -> 独立窗口 gpu-next -> 独立窗口 gpu；
//!   每步参数/失败/退出码/mpv.log 尾部（脱敏）都写 yiemby.log（util::log），
//!   mpv 自身日志 --log-file=<app 数据目录>/mpv.log，--no-config 隔离用户配置
//! - observe property 推送 "player-state" 事件；eof 发 "player-ended"
//! - set_video_rect：Win32 SetWindowPos 定位 mpv 子窗口（CSS px × scale factor）
//! - 视频磁盘缓存：--cache=yes --demuxer-cache-dir=<app cache>/mpv-cache
//!   --demuxer-max-bytes 按 settings.cache_mb
//! - 非 Windows 平台：start 返回明确错误（stub），其余命令安全空转，代码可编译。
//!
//! ⚠️ 本模块的 HWND 嵌入 / 子窗口查找 / rect 定位未经真机验证（开发机非 Windows），
//! 风险点见交付报告。

use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter};

use crate::ducklog;
use crate::util;
use crate::emby::{EmbyClient, StreamCandidate};
use crate::playstate::{now_ms, Action, Event as PlayEvent, Outcome};
use crate::state::{AppState, PlayerStateEvent, SessionInfo, TextureReqSnapshot, VideoRect};

pub struct PlayRequest {
    /// 播放 URL 候选链（至少一条；404/403 时按序换下一种形态重试）
    pub candidates: Vec<StreamCandidate>,
    pub title: String,
    pub start_sec: f64,
    pub cache_mb: i64,
    pub glsl_shaders_arg: String,
    pub anime4k_mode: String,
    pub video_width: i64,
    /// 黑屏重试覆盖（前端看门狗）：vo gpu/gpu-next、hwdec 设置口径
    pub vo_override: Option<String>,
    pub hwdec_override: Option<String>,
    /// 主窗口 HWND（仅 Windows 用）；非 Windows 传 0
    pub main_hwnd: isize,
}

// ---------------------------------------------------------------------------
// mpv 可执行文件定位
// ---------------------------------------------------------------------------

pub fn find_mpv(resource_dir: Option<&std::path::Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = resource_dir {
        candidates.push(dir.join("mpv").join("mpv.exe"));
        candidates.push(dir.join("mpv.exe"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("mpv").join("mpv.exe"));
            candidates.push(parent.join("mpv.exe"));
        }
    }
    // 开发期兜底：源码树 resources/mpv/
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources")
            .join("mpv")
            .join("mpv.exe"),
    );
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    // PATH 查找
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join("mpv.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
            let candidate = dir.join("mpv");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// thumbfast.lua 定位（0.5.5，MPL-2.0，见 THIRD-PARTY.md）：
/// resource/mpv-scripts > exe 同目录 > 源码树。找不到返回 None，
/// 播放照常、时轴预览退回 Trickplay/时间气泡。
pub fn find_thumbfast(resource_dir: Option<&std::path::Path>) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(dir) = resource_dir {
        candidates.push(dir.join("mpv-scripts").join("thumbfast.lua"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            candidates.push(parent.join("mpv-scripts").join("thumbfast.lua"));
            candidates.push(parent.join("resources").join("mpv-scripts").join("thumbfast.lua"));
        }
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources").join("mpv-scripts").join("thumbfast.lua"),
    );
    candidates.into_iter().find(|p| p.is_file())
}

/// thumbfast IPC 命令（纯逻辑可单测）：time<0 表示清除预览。
/// x/y 为 mpv 窗口内物理像素坐标（前端按 DPI 换算）。
pub fn thumbfast_command(time_sec: f64, x: i64, y: i64) -> Value {
    if time_sec < 0.0 {
        json!(["script-message-to", "thumbfast", "clear"])
    } else {
        json!(["script-message-to", "thumbfast", "thumb",
               format!("{time_sec:.3}"), x.to_string(), y.to_string()])
    }
}

// ---------------------------------------------------------------------------
// IPC 命令发送
// ---------------------------------------------------------------------------

/// IPC 原始错误 -> 中文人话（0.6.24）：os error 232/109/233、broken
/// pipe 等一律不裸报用户，原始错误只进日志。纯函数可单测。
pub fn friendly_ipc_error(raw: &str) -> String {
    let lower = raw.to_lowercase();
    if lower.contains("232") || lower.contains("109") || lower.contains("233")
        || lower.contains("broken pipe") || raw.contains("管道")
    {
        "播放器连接已断开，请重试播放".to_string()
    } else {
        "播放器命令发送失败，请重试".to_string()
    }
}

/// 命令名（日志用，只取首元素，绝不记 loadfile URL 等参数）。
fn ipc_command_name(command: &Value) -> String {
    command.as_array()
        .and_then(|a| a.first())
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string()
}

/// 专职 IPC 写线程（0.6.24）：串行写管道，阻塞只拖住本线程。
/// 写失败置 ipc_dead 并退出，后续命令立即中文报错不再排队等死。
fn spawn_ipc_writer(
    mut pipe: std::fs::File,
    rx: std::sync::mpsc::Receiver<String>,
    dead: std::sync::Arc<std::sync::atomic::AtomicBool>,
    generation: u64,
) {
    std::thread::spawn(move || {
        while let Ok(line) = rx.recv() {
            if let Err(e) = pipe.write_all(line.as_bytes()).and_then(|_| pipe.flush()) {
                dead.store(true, std::sync::atomic::Ordering::SeqCst);
                util::log(&format!(
                    "[mpv] IPC 写失败 gen={generation}（后续命令将中文报错）: {e}"
                ));
                return;
            }
        }
    });
}

/// 向 mpv 发送一条 JSON IPC 命令，如 ["set_property","pause",true]。
/// 0.6.24：只入队不直写。真机根因：resume 直写命名管道阻塞并持
/// 写锁，后续 pause/seek 全排队、mpv 只收到最初的 pause=true，
/// 点播放毫无反应；停播关管道后排队命令集体抛 os error 232 裸报
/// 用户。入队后读线程（track-list 认领等）与命令线程永不被写
/// 阻塞，死锁环（读线程等写锁->不读管道->mpv 输出堵->不读命令）
/// 一并切断。队列满/已断开立即中文报错，原始错误只进日志。
thread_local! {
    /// 控制直达对账抑制（0.7.4-beta.1）：主进程已先执行 libmpv，
    /// 对账线程内状态机落地动作不再入队，避免 seek_by/pause 双执行。
    /// 线程本地而非全局标志：player_cmd 每命令一线程，并发其他命令
    /// （弹幕/Anime4K）的动作不受影响。
    static SUPPRESS_TEXTURE_ACTIONS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 抑制纹理动作入队的 RAII 守卫（直达对账专用）：Drop 恢复原值，
/// 命令处理早期 return 也不漏清（spawn_blocking 线程池会复用线程）。
pub struct SuppressTextureActionsGuard(bool);
pub fn suppress_texture_actions_guard() -> SuppressTextureActionsGuard {
    SuppressTextureActionsGuard(SUPPRESS_TEXTURE_ACTIONS.with(|c| c.replace(true)))
}
impl Drop for SuppressTextureActionsGuard {
    fn drop(&mut self) {
        SUPPRESS_TEXTURE_ACTIONS.with(|c| c.set(self.0));
    }
}

pub fn send_command(state: &AppState, command: Value) -> Result<(), String> {
    let name = ipc_command_name(&command);
    // 纹理引擎（0.7.0-beta.1）：没有 mpv 子进程/IPC，命令入队，
    // 由 player_cmd/texture_event 的返回值带给 Electron 主进程执行
    // electron-libmpv。状态机落地动作（seek/pause）也走这里统一排队。
    {
        let mut player = state.player.lock().unwrap();
        if player.engine == "texture" && player.session.is_some() {
            if SUPPRESS_TEXTURE_ACTIONS.with(|c| c.get()) {
                return Ok(());
            }
            if player.session.as_ref().map(|s| s.intentional_stop).unwrap_or(false) {
                return Err("播放器正在停止".to_string());
            }
            if player.pending_texture_actions.len() >= 128 {
                util::log(&format!("[texture] 动作队列满，命令 {name} 被拒"));
                return Err("播放器响应超时，请重试播放".to_string());
            }
            player.pending_texture_actions.push(command);
            return Ok(());
        }
    }
    let (sender, dead) = {
        let player = state.player.lock().unwrap();
        if player.session.as_ref().map(|s| s.intentional_stop).unwrap_or(false) {
            return Err("播放器正在停止".to_string());
        }
        let sender = player
            .ipc_writer
            .as_ref()
            .ok_or_else(|| "播放器未运行".to_string())?
            .clone();
        (sender, player.ipc_dead.clone())
    };
    if dead.load(std::sync::atomic::Ordering::SeqCst) {
        util::log(&format!("[mpv] IPC 已断开，命令 {name} 未发送"));
        return Err(friendly_ipc_error("管道正在被关闭。 (os error 232)"));
    }
    let line = format!("{}\n", json!({ "command": command }));
    match sender.try_send(line) {
        Ok(()) => Ok(()),
        Err(std::sync::mpsc::TrySendError::Full(_)) => {
            util::log(&format!("[mpv] IPC 写队列满，命令 {name} 被拒（mpv 长时间不读命令）"));
            Err("播放器响应超时，请重试播放".to_string())
        }
        Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
            util::log(&format!("[mpv] IPC 写线程已退出，命令 {name} 未发送"));
            Err(friendly_ipc_error("管道正在被关闭。 (os error 232)"))
        }
    }
}

pub fn set_property(state: &AppState, name: &str, value: Value) -> Result<(), String> {
    send_command(state, json!(["set_property", name, value]))
}

// ---------------------------------------------------------------------------
// 播放状态机接线（0.6.6 Batch1）：所有事件/意图先过状态机，
// 快照同步后才对外；转换打结构化日志；落地动作在此执行 IO。
// ---------------------------------------------------------------------------

/// 应用一个状态机事件：锁内 apply+sync，锁外打日志+执行动作。
/// 返回 Outcome（important/want_report/rejected 供调用方决策）。
pub fn apply_event(state: &AppState, generation: u64, ev: PlayEvent) -> Outcome {
    let (outcome, log_line) = {
        let mut player = state.player.lock().unwrap();
        let outcome = player.machine.apply(generation, ev, now_ms());
        if !outcome.rejected {
            player.sync_snapshot();
        }
        let log_line = outcome
            .transition
            .map(|(from, to, reason)| player.machine.transition_log(from, to, reason));
        (outcome, log_line)
    };
    if let Some(line) = log_line {
        util::log(&line);
    }
    match &outcome.action {
        Action::SeekTo(t) | Action::ResyncSeek(t) => {
            let t = *t;
            if matches!(outcome.action, Action::ResyncSeek(_)) {
                util::log(&format!("[state] 续播回同步 seek -> {t:.1}s"));
            }
            if let Err(e) = send_command(state, json!(["seek", t, "absolute"])) {
                util::log(&format!("[state] seek 落地失败 target={t:.1}: {e}"));
            }
        }
        Action::SeekThenPause(t, p) => {
            let (t, p) = (*t, *p);
            if let Err(e) = send_command(state, json!(["seek", t, "absolute"])) {
                util::log(&format!("[state] seek 落地失败 target={t:.1}: {e}"));
            }
            if let Err(e) = set_property(state, "pause", json!(p)) {
                util::log(&format!("[state] pause 落地失败 paused={p}: {e}"));
            }
        }
        Action::SetPause(p) => {
            if let Err(e) = set_property(state, "pause", json!(p)) {
                util::log(&format!("[state] pause 落地失败 paused={p}: {e}"));
            }
        }
        Action::None => {}
    }
    outcome
}

/// 当前会话 generation（无会话 None）
pub fn current_generation(state: &AppState) -> Option<u64> {
    state.player.lock().unwrap().session.as_ref().map(|s| s.generation)
}

/// 进度上报（节流决策在状态机）：事件触发走 request_report，
/// 被节流的记 pending 由 progress_loop tick 补报，不丢最后状态。
/// ducklog_paused 为 Some 时连带 DuckLog pause/start（只认真实
/// pause 转换，周期/seek 上报不打 DuckLog）。
pub fn request_progress_report(state: &AppState, reason: &str, ducklog_paused: Option<bool>) {
    let snapshot = {
        let mut player = state.player.lock().unwrap();
        if !player.machine.request_report(now_ms()) {
            // 进度上报被节流（pending 补报），但 DuckLog pause/start
            // 是真实转换事件，不随节流吞掉（DS P2）
            if let Some(p) = ducklog_paused {
                if let Some(s) = player.session.clone() {
                    if !s.stopped_reported {
                        let pos = player.machine.position_sec;
                        let dur = actual_duration(&s, player.machine.duration_sec);
                        drop(player);
                        spawn_ducklog(state, &s, pos, dur, p);
                    }
                }
            }
            return;
        }
        match player.session.clone() {
            Some(s) if !s.stopped_reported => {
                player.machine.mark_reported(now_ms());
                Some((s.clone(), player.machine.position_sec, player.machine.paused, actual_duration(&s, player.machine.duration_sec)))
            }
            _ => None,
        }
    };
    if let Some((session, pos, paused, dur)) = snapshot {
        spawn_progress_report(state, session, pos, paused, dur, reason, ducklog_paused);
    }
}

/// progress_loop 每秒 tick：到期补报/周期上报决策在状态机。
/// 返回 false 表示会话已结束/换代，loop 应退出。
fn tick_progress_report(state: &AppState, generation: u64) -> bool {
    let snapshot = {
        let mut player = state.player.lock().unwrap();
        let alive = player
            .session
            .as_ref()
            .map(|s| s.generation == generation && !s.stopped_reported)
            .unwrap_or(false);
        if !alive {
            return false;
        }
        // tick 顺带处理 seek 超时退出 seeking 相位
        let due = player.machine.tick(now_ms());
        player.sync_snapshot();
        if due {
            player.machine.mark_reported(now_ms());
            player.session.clone().map(|s| { let d = actual_duration(&s, player.machine.duration_sec); (s, player.machine.position_sec, player.machine.paused, d) })
        } else {
            None
        }
    };
    if let Some((session, pos, paused, dur)) = snapshot {
        spawn_progress_report(state, session, pos, paused, dur, "tick", None);
    }
    true
}

fn spawn_ducklog(state: &AppState, session: &SessionInfo, position_sec: f64, duration_sec: f64, paused: bool) {
    let config = state.config.clone();
    let config_path = state.config_path.clone();
    let (is_ep, tmdb, sn, en, dur) = (
        session.is_episode, session.tmdb_id,
        session.season_number, session.episode_number, duration_sec,
    );
    std::thread::spawn(move || {
        ducklog::scrobble(
            &config, &config_path,
            if paused { "pause" } else { "start" },
            is_ep, tmdb, sn, en,
            progress_pct(position_sec, dur),
        );
    });
}

fn spawn_progress_report(
    state: &AppState,
    session: SessionInfo,
    position_sec: f64,
    paused: bool,
    duration_sec: f64,
    reason: &str,
    ducklog_paused: Option<bool>,
) {
    util::log(&format!(
        "[report] progress reason={reason} pos={position_sec:.1}s paused={paused}"
    ));
    let device_id = state.device_id();
    let config = state.config.clone();
    let config_path = state.config_path.clone();
    std::thread::spawn(move || {
        let client = EmbyClient::from_server(&session.server, &device_id);
        client.report_progress(
            &session.item_id,
            session.media_source_id.as_deref(),
            session.play_session_id.as_deref(),
            &session.play_method,
            (position_sec * 10_000_000.0) as i64,
            paused,
        );
        if let Some(p) = ducklog_paused {
            ducklog::scrobble(
                &config,
                &config_path,
                if p { "pause" } else { "start" },
                session.is_episode,
                session.tmdb_id,
                session.season_number,
                session.episode_number,
                progress_pct(position_sec, duration_sec),
            );
        }
    });
}

// ---------------------------------------------------------------------------
// 停止 / 结束处理（Emby 上报 + DuckLog + 杀进程）
// ---------------------------------------------------------------------------

/// DuckLog 百分比与播放器进度条同口径：mpv 实测片长优先，
/// Emby 会话片长兜底（两边片长不一致时旧口径会误判 80% 已看线）。
fn actual_duration(session: &SessionInfo, machine_duration_sec: f64) -> f64 {
    if machine_duration_sec > 0.0 { machine_duration_sec } else { session.duration_sec }
}

fn progress_pct(position_sec: f64, duration_sec: f64) -> f64 {
    if duration_sec > 0.0 {
        (position_sec / duration_sec * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// 结束当前会话：上报 Emby Stopped + DuckLog scrobble stop，退出 mpv。
/// - generation 为 Some 时只结束该代会话（旧线程防误杀新播放）
/// - final_position_sec 为 Some 时用它算进度（自然播完传 duration）
/// - emit_ended 为 true 时发 "player-ended" 事件（自然播完）
/// 返回是否真的结束了一个会话。
pub fn finalize_session(
    state: &AppState,
    app: Option<&AppHandle>,
    generation: Option<u64>,
    final_position_sec: Option<f64>,
    emit_ended: bool,
) -> bool {
    // 1) 锁内摘出会话与进程句柄，标记已上报，避免重复
    // DS P2 幂等：stopped_reported 在锁内先标记、child/job/hwnd
    // 同锁摘走，并发 finalize 第二个必然在标记处返回 false。
    let (session, position_sec, duration_sec, child, job, mpv_hwnd, graceful, ipc_writer) = {
        let mut player = state.player.lock().unwrap();
        let Some(session) = player.session.clone() else {
            return false;
        };
        if let Some(gen) = generation {
            if session.generation != gen {
                return false;
            }
        }
        if session.stopped_reported {
            return false;
        }
        if let Some(s) = player.session.as_mut() {
            s.stopped_reported = true;
        }
        // 状态机先落终态（eof/stopping）再销毁子窗：转换顺序集中，
        // 终态后 IPC 噪声事件一律被守卫拒绝
        let gen = session.generation;
        player.machine.apply(
            gen,
            if emit_ended { PlayEvent::Eof } else { PlayEvent::StopRequested },
            now_ms(),
        );
        player.sync_snapshot();
        let position = final_position_sec.unwrap_or(player.machine.position_sec);
        let duration = actual_duration(&session, player.machine.duration_sec);
        let child = player.child.take();
        let job = player.job_handle.take();
        let mpv_hwnd = player.mpv_hwnd.take();
        let ipc_writer = player.ipc_writer.take();
        // DS P2：已出画面（loaded）的健康停播走优雅 quit；
        // 未加载/卡打开流才 kill-first（真机 28 秒黑层那条路径）。
        let graceful = player.machine.loaded;
        (session, position, duration, child, job, mpv_hwnd, graceful, ipc_writer)
    };

    // 2) 先发 ended 事件，前端可立即决定下一集（上报在后台不阻塞）
    if emit_ended {
        if let Some(app) = app {
            let _ = app.emit("player-ended", json!({ "item_id": session.item_id }));
        }
    }

    // 自然播完 kill mpv 同样会发 WM_CLOSE，确信要销毁时才武装拦截
    // （DS P2：无条件武装会吞掉用户真关窗 2 秒）
    *state.suppress_close_until.lock().unwrap() =
        Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
    // 3) 先强制销毁 mpv 子窗+进程（0.6.2）：旧顺序先网络上报再 kill，
    // 慢服务器上报期间 mpv 窗口残留盖住首页、sidecar 串行 dispatch
    // 被堵死（真机日志：Quit 后 Progress 洪水、Stopped 迟到）。
    destroy_mpv(child, job, mpv_hwnd, graceful, ipc_writer);

    // 4) 网络上报挪后台线程，不阻塞停播返回
    {
        let server = session.server.clone();
        let device_id = state.device_id();
        let config = state.config.clone();
        let config_path = state.config_path.clone();
        let (item_id, msid, psid) = (
            session.item_id.clone(),
            session.media_source_id.clone(),
            session.play_session_id.clone(),
        );
        let (is_ep, tmdb, sn, en, dur) = (
            session.is_episode, session.tmdb_id,
            session.season_number, session.episode_number, duration_sec,
        );
        std::thread::spawn(move || {
            let client = EmbyClient::from_server(&server, &device_id);
            client.report_stopped(&item_id, msid.as_deref(), psid.as_deref(),
                (position_sec * 10_000_000.0) as i64);
            // 自然播完固定 100%，不因 Emby/mpv 片长差卡在 80% 线下。
            let pct = if emit_ended { 100.0 } else { progress_pct(position_sec, dur) };
            ducklog::scrobble(&config, &config_path, "stop", is_ep, tmdb, sn, en, pct);
        });
    }

    // 5) 清会话（若期间已开始新播放，generation 不同则不动）
    {
        let mut player = state.player.lock().unwrap();
        if player
            .session
            .as_ref()
            .map(|s| s.generation == session.generation)
            .unwrap_or(false)
        {
            player.session = None;
            player.pending_texture_actions.clear();
            player.texture_req = None;
            player.last_rect = None; // 清 rect：旧矩形不得复活子窗
            player.standalone = false;
            player.stream_candidates = Vec::new();
            player.stream_candidate_index = 0;
            player.last_http_error = None;
            player.state = PlayerStateEvent::default();
            // 状态机回 Idle 但保留 generation/seq 单调性
            player.machine.reset_idle();
            player.sync_snapshot();
        }
    }
    true
}


/// 强制销毁 mpv：先隐藏子窗（残留画面立即消失）→ kill 进程 →
/// 限时 wait 验证退出 → 未退则关 Job（KILL_ON_JOB_CLOSE）再 wait。
/// 全程有日志，返回后保证子窗不可见、进程已回收或已下杀令。
fn destroy_mpv(
    child: Option<std::process::Child>,
    job: Option<isize>,
    mpv_hwnd: Option<isize>,
    graceful: bool,
    ipc_writer: Option<std::sync::mpsc::SyncSender<String>>,
) {
    // 0.6.21：未加载/卡打开流先 kill 再藏窗——mpv 窗口线程不泵
    // 消息，同步藏窗会等它（真机日志停播后 28 秒子窗才隐藏）。
    // 已出画面的健康停播（DS P2）先异步发 quit、短等 800ms，
    // 让 mpv 正常收尾；超时再 kill。quit 写入放线程，卡住也不
    // 拖住销毁路径。
    let mut child = child;
    if graceful {
        if let Some(w) = ipc_writer {
            // quit 入写队列尾：与在途命令同序不交错；队列满/写线程
            // 已死也无妨，下面短等后 kill 兜底。
            let _ = w.try_send("{\"command\":[\"quit\"]}\n".to_string());
        }
        if let Some(c) = child.as_mut() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_millis(800);
            while std::time::Instant::now() < deadline {
                match c.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(25)),
                    Err(_) => break,
                }
            }
        }
    }
    if let Some(c) = child.as_mut() {
        let _ = c.kill();
    }
    #[cfg(windows)]
    if let Some(hwnd) = mpv_hwnd {
        win::hide_window(hwnd);
        crate::util::log(&format!("[mpv] 子窗已隐藏并清 rect hwnd={hwnd}"));
    }
    #[cfg(not(windows))]
    let _ = mpv_hwnd;
    if let Some(mut child) = child {
        let pid = child.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    crate::util::log(&format!("[mpv] 进程已销毁 pid={pid} status={status}"));
                    break;
                }
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Ok(None) => {
                    crate::util::log(&format!("[mpv] kill 后 2s 未退出 pid={pid}，关 Job 强杀"));
                    close_job_handle(job);
                    let _ = child.wait();
                    crate::util::log(&format!("[mpv] Job 强杀后已回收 pid={pid}"));
                    return;
                }
                Err(e) => {
                    crate::util::log(&format!("[mpv] wait 失败 pid={pid}: {e}"));
                    break;
                }
            }
        }
    }
    close_job_handle(job);
}

/// 关闭 Job 句柄（子进程已退出后调用；提前关会杀掉 mpv+thumbfast）。
fn close_job_handle(job: Option<isize>) {
    #[cfg(windows)]
    if let Some(job) = job {
        win::close_job(job);
    }
    #[cfg(not(windows))]
    let _ = job;
}

/// play 开始（内部 stop_current 之后）捕获取消代次并重新接受 rect。
pub fn begin_play(state: &AppState) -> u64 {
    state.player.lock().unwrap().begin_play_epoch()
}

/// 在途 play 是否已被 stop 取消（用户关闭/换集）。
pub fn play_cancelled(state: &AppState, epoch: u64) -> bool {
    state.player.lock().unwrap().play_cancelled(epoch)
}

/// 手动停止（stop_player 命令 / 换集前 / 关窗）：先发 quit 让 mpv 优雅退出，
/// 再走 finalize 上报。注意 finalize 会 kill 兜底。
pub fn stop_current(state: &AppState, app: Option<&AppHandle>) {
    crate::util::log("[mpv] stop_current 收到停播（返回/关闭）");
    crate::imgproxy::set_playing(false);
    // 0.6.21 关闭立即清黑层 + DS P1 单锁捕获：cancel epoch、
    // 标记 intentional_stop、取 generation、无会话时摘残留
    // child/job/hwnd 全在同一把锁完成。旧版分两次锁，快速重开
    // 时新会话可能在中间装入、被旧 stop 误杀。
    let (generation, residual_child, residual_job, mpv_hwnd, main_hwnd) = {
        let mut player = state.player.lock().unwrap();
        player.cancel_play();
        let generation = match player.session.as_mut() {
            Some(s) => {
                s.intentional_stop = true;
                Some(s.generation)
            }
            None => None,
        };
        let (child, job) = if generation.is_none() {
            (player.child.take(), player.job_handle.take())
        } else {
            (None, None)
        };
        let mpv_hwnd = if generation.is_none() {
            player.mpv_hwnd.take()
        } else {
            player.mpv_hwnd
        };
        (generation, child, job, mpv_hwnd, player.main_hwnd)
    };
    // 异步藏已捕获的旧子窗；枚举兜底只在仍停播态（新 play 未
    // begin）时做，避免把新会话子窗藏掉。
    #[cfg(windows)]
    {
        if let Some(hwnd) = mpv_hwnd {
            win::hide_window(hwnd);
        }
        let still_stopped = !state.player.lock().unwrap().rect_accepting;
        if still_stopped {
            if let Some(main) = main_hwnd {
                win::hide_mpv_children(main);
            }
        }
        crate::util::log("[mpv] stop 入口已隐藏子窗并取消在途播放");
    }
    #[cfg(not(windows))]
    let _ = (mpv_hwnd, main_hwnd);
    let Some(generation) = generation else {
        if residual_child.is_some() {
            *state.suppress_close_until.lock().unwrap() =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
        }
        destroy_mpv(residual_child, residual_job, mpv_hwnd, false, None);
        return;
    };
    // mpv 退出会向父窗口发 WM_CLOSE，先武装关窗拦截（见 state.rs）
    *state.suppress_close_until.lock().unwrap() =
        Some(std::time::Instant::now() + std::time::Duration::from_secs(2));
    // 先落 Stopping 终态：quit/kill 引发的 property/end-file
    // 噪声被守卫拒绝，不会把相位拉回 playing/paused。
    // 不再同步发 quit 再 finalize（mpv 卡打开流时可阻塞数十秒，
    // 真机日志停播 10:02:42、子窗 10:03:10 才隐藏）；finalize
    // 按 loaded 决定优雅 quit 或 kill-first，回收有日志验证。
    apply_event(state, generation, PlayEvent::StopRequested);
    finalize_session(state, app, Some(generation), None, false);
}

// ---------------------------------------------------------------------------
// 视频区域定位
// ---------------------------------------------------------------------------

/// rect/scale 是否实质变化（纯逻辑，可单测）：首次上报算变化；
/// 任一分量差 >0.5 CSS px 或 scale 差 >0.001 算变化。
/// set_video_rect 靠它决定记不记日志——前端可能高频重复上报同一 rect，
/// 同值不记，防 yiemby.log 刷屏；真变化（resize/全屏/布局切换）必记，
/// 视频被推上去类问题靠这条日志对 rect 与 scale。
pub fn rect_changed(
    prev: Option<VideoRect>,
    prev_scale: f64,
    rect: VideoRect,
    scale_factor: f64,
) -> bool {
    match prev {
        None => true,
        Some(p) => {
            (p.x - rect.x).abs() > 0.5
                || (p.y - rect.y).abs() > 0.5
                || (p.width - rect.width).abs() > 0.5
                || (p.height - rect.height).abs() > 0.5
                || (prev_scale - scale_factor).abs() > 0.001
        }
    }
}

// ---------------------------------------------------------------------------
// 视频区鼠标活动（0.6.23）：mpv mouse-pos -> player-pointer-activity
// ---------------------------------------------------------------------------

/// 解析 mouse-pos property-change 的 data：{"x":..,"y":..,"hover":bool}
/// （mpv 0.40 IPC 实测格式；observe 后先推一帧当前值，合成 mouse
/// 命令触发 property-change 时 hover=false——嵌入子窗形态下 hover
/// 语义不可靠，故不拿 hover 做硬门：坐标变化本身只在鼠标位于 mpv
/// 窗口上时发生，移出窗口不会再有变化事件）。
pub fn parse_mouse_pos(data: &Value) -> Option<(f64, f64, bool)> {
    let x = data.get("x")?.as_f64()?;
    let y = data.get("y")?.as_f64()?;
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    let hover = data.get("hover").and_then(|h| h.as_bool()).unwrap_or(false);
    Some((x, y, hover))
}

/// mouse-pos 节流门（纯逻辑，可单测）：首次采样只建基线不发；
/// 相对上次已发坐标移动 >=2px 且距上次发送 >=200ms 才发。
/// 未发时不更新基线，慢速漂移可累积到阈值；不刷日志、不动
/// player-state 快照 seq（独立事件 player-pointer-activity）。
#[derive(Debug, Default)]
pub struct MousePosGate {
    last_sent: Option<(f64, f64)>,
    last_emit_ms: u64,
}

impl MousePosGate {
    pub fn should_emit(&mut self, x: f64, y: f64, now_ms: u64) -> bool {
        let Some((lx, ly)) = self.last_sent else {
            self.last_sent = Some((x, y));
            self.last_emit_ms = now_ms;
            return false;
        };
        if (x - lx).abs() < 2.0 && (y - ly).abs() < 2.0 {
            return false;
        }
        if now_ms.saturating_sub(self.last_emit_ms) < 200 {
            return false;
        }
        self.last_sent = Some((x, y));
        self.last_emit_ms = now_ms;
        true
    }
}

/// CSS px rect -> 父窗口客户区物理 px rect（纯逻辑，可单测）。
/// WebView2 getBoundingClientRect 是 CSS px，SetWindowPos 子窗口坐标
/// 是物理 px，两者靠 scale 换算；150% 缩放（DPI 144，真机实测）下
/// scale 错一点，y/高度就整体偏移，表现为视频被推上去。
/// scale 非法（<=0/NaN）按 1 处理；宽高至少 1px，防 SetWindowPos 收到 0。
pub fn physical_rect(rect: VideoRect, scale_factor: f64) -> (i32, i32, i32, i32) {
    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    (
        (rect.x * scale).round() as i32,
        (rect.y * scale).round() as i32,
        (rect.width * scale).round().max(1.0) as i32,
        (rect.height * scale).round().max(1.0) as i32,
    )
}

/// 物理 rect 钳制到主窗口客户区内（纯逻辑，可单测，0.5.6）。
/// 全屏进出瞬间前端上报的是旧尺寸 rect（真机日志：client 已缩回
/// 1280x800、css 仍 2544x1260），子窗口被 SetWindowPos 成远超父窗口
/// 的尺寸，mpv VO 跟着 resize 到异常尺寸。钳制后最多贴满客户区，
/// 前端下一拍上报正确 rect 即恢复。
pub fn clamp_rect(
    rect: (i32, i32, i32, i32),
    client: Option<(i32, i32)>,
) -> (i32, i32, i32, i32) {
    let (x, y, w, h) = rect;
    let Some((cw, ch)) = client.filter(|(cw, ch)| *cw > 0 && *ch > 0) else {
        return (x.max(0), y.max(0), w.max(1), h.max(1));
    };
    let x = x.clamp(0, cw - 1);
    let y = y.clamp(0, ch - 1);
    (x, y, w.clamp(1, cw - x), h.clamp(1, ch - y))
}

/// 生效 scale 决策（纯逻辑，可单测）：reported = Tauri window.scale_factor()，
/// dpi_scale = GetDpiForWindow(main_hwnd)/96（Windows 兜底校验）。
/// 两者都有效时取 max：reported 低报（150% 屏上报 1.0）是视频被推上去
/// 的嫌疑根因，DPI 是 Win32 坐标系的地面真相，宁可信大的那个；
/// reported 更高时（窗口在高 DPI 屏、DPI 查询滞后）也不被拉低。
/// 日志同时记录两者，真机对不上时能直接看出谁在撒谎。
pub fn resolve_scale(reported: f64, dpi_scale: Option<f64>) -> f64 {
    let reported = if reported.is_finite() && reported > 0.0 {
        Some(reported)
    } else {
        None
    };
    let dpi_scale = dpi_scale.filter(|s| s.is_finite() && *s > 0.0);
    match (reported, dpi_scale) {
        (Some(r), Some(d)) => r.max(d),
        (Some(r), None) => r,
        (None, Some(d)) => d,
        (None, None) => 1.0,
    }
}

/// 前端上报视频矩形（CSS px）。保存并立即应用到 mpv 子窗口（Windows）。
pub fn set_video_rect(state: &AppState, rect: VideoRect, scale_factor: f64) {
    // DPI 兜底校验：scale_factor 是否可信拿 GetDpiForWindow 对一遍
    #[cfg(windows)]
    let dpi_scale = {
        let main_hwnd = state.player.lock().unwrap().main_hwnd;
        main_hwnd.and_then(win::dpi_scale)
    };
    #[cfg(not(windows))]
    let dpi_scale: Option<f64> = None;
    let effective_scale = resolve_scale(scale_factor, dpi_scale);
    // 停播后迟到的 rect 上报不得复活子窗（DS P1：校验与写
    // last_rect 必须同一把锁，否则 stop 在中间 cancel 后 rect
    // 仍写回并 SWP_SHOWWINDOW 重新显示子窗）。
    let (mpv_hwnd, main_hwnd, standalone, changed, epoch) = {
        let mut player = state.player.lock().unwrap();
        if !player.rect_accepting
            || player.session.as_ref().map(|s| s.intentional_stop).unwrap_or(false)
        {
            return;
        }
        let changed = rect_changed(player.last_rect, player.last_scale, rect, effective_scale);
        player.last_rect = Some(rect);
        player.last_scale = effective_scale;
        (
            player.mpv_hwnd,
            player.main_hwnd,
            player.standalone,
            changed,
            player.play_epoch,
        )
    };
    if changed {
        #[cfg(windows)]
        let client_size = main_hwnd.and_then(win::client_size);
        #[cfg(not(windows))]
        let client_size: Option<(i32, i32)> = None;
        let raw = physical_rect(rect, effective_scale);
        let (px, py, pw, ph) = clamp_rect(raw, client_size);
        if (px, py, pw, ph) != raw {
            util::log(&format!(
                "[mpv] rect 超出客户区已钳制 raw={raw:?} clamped=({px},{py},{pw}x{ph}) client={client_size:?}（全屏切换瞬间旧 rect）"
            ));
        }
        let client = client_size
            .map(|(w, h)| format!("{w}x{h}"))
            .unwrap_or_else(|| "-".to_string());
        util::log(&format!(
            "[mpv] set_video_rect css=({:.1},{:.1},{:.1}x{:.1}) scale_reported={:.3} scale_dpi={} scale_used={:.3} physical=({px},{py},{pw}x{ph}) client={client} standalone={standalone}",
            rect.x,
            rect.y,
            rect.width,
            rect.height,
            scale_factor,
            dpi_scale
                .map(|s| format!("{s:.3}"))
                .unwrap_or_else(|| "-".to_string()),
            effective_scale
        ));
    }
    if standalone {
        // 独立窗口/纹理模式：不做子窗口定位（纹理 resize 由主进程
        // 拦截 set_video_rect 后调 libmpv.resize，rect 已在上方记录）
        return;
    }
    #[cfg(windows)]
    {
        let hwnd = match mpv_hwnd {
            Some(h) => Some(h),
            None => main_hwnd.and_then(|main| {
                let found = win::find_mpv_child(main);
                if let Some(h) = found {
                    state.player.lock().unwrap().mpv_hwnd = Some(h);
                }
                found
            }),
        };
        if let Some(hwnd) = hwnd {
            // DS P1：apply 前再验 epoch，期间被 stop 取消只藏不显
            if play_cancelled(state, epoch) {
                win::hide_window(hwnd);
            } else {
                win::apply_rect(hwnd, main_hwnd, rect, effective_scale);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (mpv_hwnd, main_hwnd, standalone);
    }
}

// ---------------------------------------------------------------------------
// 启动播放（降级链）
// ---------------------------------------------------------------------------

/// 一次启动尝试的模式。降级顺序固定：嵌入 gpu-next -> 独立窗口 gpu-next
/// -> 独立窗口 gpu（兼容模式）。任一步 IPC 连上即成功。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    EmbeddedGpuNext,
    StandaloneGpuNext,
    StandaloneGpu,
}

impl LaunchMode {
    pub fn label(&self) -> &'static str {
        match self {
            LaunchMode::EmbeddedGpuNext => "嵌入窗口+gpu-next",
            LaunchMode::StandaloneGpuNext => "独立窗口+gpu-next",
            LaunchMode::StandaloneGpu => "独立窗口+gpu(兼容)",
        }
    }
    pub fn embedded(&self) -> bool {
        matches!(self, LaunchMode::EmbeddedGpuNext)
    }
    pub fn vo(&self) -> &'static str {
        match self {
            LaunchMode::StandaloneGpu => "gpu",
            _ => "gpu-next",
        }
    }
}

/// 降级计划（纯逻辑）：主窗口 HWND 无效（0）时直接跳过嵌入尝试，
/// 免得 mpv 拿着假 wid 启动即退、白等一轮。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn launch_plan(main_hwnd: isize) -> Vec<LaunchMode> {
    let mut plan = Vec::new();
    if main_hwnd != 0 {
        plan.push(LaunchMode::EmbeddedGpuNext);
    }
    plan.push(LaunchMode::StandaloneGpuNext);
    plan.push(LaunchMode::StandaloneGpu);
    plan
}

/// start 成功结果：是否嵌入；降级到独立窗口时给前端一句人话提示
/// （PlayResultDto.notice，前端可 toast，忽略也不影响播放）。
#[cfg_attr(not(windows), allow(dead_code))]
pub struct StartOutcome {
    pub embedded: bool,
    pub notice: Option<String>,
}

/// IPC 管道名：pid + 随机后缀。旧版只有 pid，上一轮 mpv 若残留未退
/// 还占着同名管道，新 mpv 建管失败/连到旧进程都会表现为 IPC 超时。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pipe_name(pid: u32, rand_hex: &str) -> String {
    format!(r"\\.\pipe\nep-emby-mpv-{pid}-{rand_hex}")
}

/// 过滤 glsl-shaders 列表里不存在的文件（纯逻辑，exists 注入便于单测）。
/// anime4k::build_glsl_shaders_arg 已按存在性过滤，这里在启动前再验一遍：
/// 打包缺文件/路径失效时宁可不挂着色器，也别让 mpv 因坏路径出问题。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn filter_shader_paths(arg: &str, sep: char, exists: impl Fn(&str) -> bool) -> String {
    arg.split(sep)
        .map(|p| p.trim())
        .filter(|p| !p.is_empty() && exists(p))
        .collect::<Vec<_>>()
        .join(&sep.to_string())
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct MpvArgsInput<'a> {
    pub mode: LaunchMode,
    pub main_hwnd: isize,
    pub pipe_path: &'a str,
    pub cache_dir: Option<&'a std::path::Path>,
    pub log_file: Option<&'a std::path::Path>,
    pub cache_mb: i64,
    pub title: &'a str,
    pub start_sec: f64,
    pub glsl_shaders_arg: &'a str,
    pub url: &'a str,
    /// 本地代理（0.5.1）：Some 时加 --http-proxy，http/socks5 均透传
    /// 给 ffmpeg lavf（socks5 由 lavf tcp 协议支持）。
    pub proxy: Option<&'a str>,
    /// thumbfast.lua 路径（0.5.5）：Some 且嵌入模式才加载脚本
    pub thumbfast_script: Option<&'a std::path::Path>,
    /// 视频/字幕设置（0.5.7）
    pub hwdec: &'a str,
    pub vo_override: Option<&'a str>,
    pub gpu_adapter: &'a str,
    pub sdr_to_hdr: bool,
    pub sub_style: &'a str,
    pub sub_font: &'a str,
    pub sub_color: &'a str,
    /// 键鼠绑定文件（0.6.4）：嵌入模式点击/空格落在 mpv 子窗口上，
    /// DOM 收不到；绑定 cycle pause 等让 mpv 直接响应，状态事件同步 UI。
    pub input_conf: Option<&'a std::path::Path>,
}

/// 拼 mpv 命令行参数（纯逻辑，可单测）。所有参数走 Command::args 逐个传，
/// Rust std 在 Windows 上做 CreateProcess 引用，中文标题/空格路径安全；
/// 唯一要小心的是 mpv 自己的列表型选项（glsl-shaders 以 ';' 分隔，
/// 安装路径含 ';' 会拆坏——极罕见，filter 后仍原样传，日志里能看到）。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn build_mpv_args(input: &MpvArgsInput) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    // 隔离用户 %APPDATA%\mpv\mpv.conf 与 portable_config：用户自己的
    // vo/wid/input-ipc-server 配置若被读进来，会直接顶掉我们的参数。
    args.push("--no-config".to_string());
    args.push(format!("--input-ipc-server={}", input.pipe_path));
    if let Some(log) = input.log_file {
        args.push(format!("--log-file={}", log.display()));
    }
    if input.mode.embedded() {
        args.push(format!("--wid={}", input.main_hwnd));
        // 嵌入模式必加：keepaspect-window 默认 yes 时 mpv 会按视频宽高比
        // 自己 resize 窗口，与我们 SetWindowPos 定位的子窗口 rect 打架，
        // 表现为视频被推上去/上下留黑边位置不对。关掉后窗口尺寸完全
        // 由前端上报的 rect 决定，mpv 只在窗口内做 keepaspect 适配。
        // 独立窗口不加：窗口跟随视频比例是正常桌面播放器行为。
        args.push("--keepaspect-window=no".to_string());
    }
    args.push("--force-window=yes".to_string());
    // idle 先起进程建 IPC，再用 loadfile 灌流：流 403/404 时能从
    // IPC end-file error 拿到原因，进程不会直接消失。
    // 注意不要加 --terminal=no：mpv 参数解析错误会被它吞掉，
    // stderr 捕获不到、log-file 还没初始化，真机就是这样瞎了两版。
    args.push("--idle=yes".to_string());
    // 独立窗口给 OSC，窗口本身可操作；嵌入模式控件在我们的 UI 上
    args.push(if input.mode.embedded() { "--osc=no" } else { "--osc=yes" }.to_string());
    args.push("--osd-level=0".to_string());
    args.push("--input-default-bindings=no".to_string());
    // 0.6.4 暂停无法播放根因之一：嵌入模式 mpv 子窗口盖住 video-area，
    // 点击画面/空格都落在 mpv 上，旧参数 vo-keyboard=no 且无绑定，
    // 操作被吞。开 vo-keyboard + 自定义 input.conf（空格/左键 cycle
    // pause、方向键 seek/音量、滚轮音量），mpv 状态事件同步回 UI。
    args.push("--input-vo-keyboard=yes".to_string());
    if let Some(conf) = input.input_conf {
        args.push(format!("--input-conf={}", conf.display()));
    }
    args.push("--keep-open=yes".to_string());
    args.push("--ytdl=no".to_string());
    // thumbfast 时轴预览（嵌入模式）：脚本在 mpv 内 overlay 渲染，
    // 前端 hover 经 IPC 发 thumb/clear。network=yes 必须开（直串流），
    // 尺寸 320x180。独立窗口 OSC 不调用 thumbfast，不加载。
    if input.mode.embedded() {
        if let Some(script) = input.thumbfast_script {
            args.push(format!("--script={}", script.display()));
            args.push("--script-opts=thumbfast-network=yes,thumbfast-max_width=320,thumbfast-max_height=180".to_string());
        }
    }
    if let Some(proxy) = input.proxy {
        if !proxy.trim().is_empty() {
            args.push(format!("--http-proxy={}", proxy.trim()));
        }
    }
    args.push(format!("--vo={}", input.vo_override.unwrap_or_else(|| input.mode.vo())));
    args.push(format!("--hwdec={}", match input.hwdec {
        "d3d11-copy" => "d3d11va-copy",
        "d3d11" => "d3d11va",
        "no" => "no",
        _ => "auto-safe",
    }));
    if !input.gpu_adapter.trim().is_empty() {
        args.push(format!("--d3d11-adapter={}", input.gpu_adapter.trim()));
    }
    if input.sdr_to_hdr {
        args.push("--inverse-tone-mapping=yes".to_string());
        args.push("--target-peak=1000".to_string());
    }
    // 主字幕样式（副字幕 mpv 无独立样式选项，跟随主样式）
    if !input.sub_font.trim().is_empty() {
        args.push(format!("--sub-font={}", input.sub_font.trim()));
    }
    if !input.sub_color.trim().is_empty() {
        args.push(format!("--sub-color={}", input.sub_color.trim()));
    }
    match input.sub_style {
        "box" => {
            args.push("--sub-border-style=background-box".to_string());
            args.push("--sub-back-color=#99000000".to_string());
            args.push("--sub-ass-override=force".to_string());
        }
        "outline" => {
            args.push("--sub-border-style=outline-and-shadow".to_string());
            args.push("--sub-border-size=2".to_string());
            args.push("--sub-shadow-offset=1".to_string());
            args.push("--sub-ass-override=force".to_string());
        }
        _ => {}
    }
    // 弹幕 ASS 走 secondary-sid：mpv 默认 --secondary-sub-ass-override=strip
    // 会抹掉 ASS 的 \\move/\\pos/\\an 定位标签，弹幕全堆屏幕中央不滚动
    // （0.6.4 NC 实测复现+验证）。=no 保留 ASS 原始定位；双字幕副轨
    // 是普通字幕时同样保留其自带样式，无副作用。
    args.push("--secondary-sub-ass-override=no".to_string());
    args.push("--cache=yes".to_string());
    // 缓冲调优（0.5.5）：预读 60s、缓存上限 180s、起播不等满缓冲，
    // 慢服直串首帧更快、抖动时不断流。
    args.push("--demuxer-readahead-secs=30".to_string());
    args.push("--cache-secs=120".to_string());
    // 0.6.5 周期卡顿（真机日志：cache 满 180s 仍每 ~4s Audio underrun
    // + Dropped，排除网络/弹幕/Anime4K）：audio-buffer 默认 0.2s 太小，
    // wasapi 欠载即卡；25fps 片源在 144Hz 屏上 audio 同步周期性 judder，
    // display-resample 平滑。framedrop=vo 保音频时钟不被慢帧拖住。
    args.push("--audio-buffer=1".to_string());
    args.push("--video-sync=display-resample".to_string());
    args.push("--framedrop=vo".to_string());
    args.push("--cache-pause-initial=no".to_string());
    if let Some(dir) = input.cache_dir {
        args.push(format!("--demuxer-cache-dir={}", dir.display()));
    }
    args.push(format!("--demuxer-max-bytes={}MiB", input.cache_mb.max(64)));
    args.push(format!(
        "--demuxer-max-back-bytes={}MiB",
        (input.cache_mb / 4).max(32)
    ));
    if !input.mode.embedded() {
        args.push("--autofit=90%".to_string());
    }
    args.push(format!("--title={}", input.title));
    if !input.glsl_shaders_arg.is_empty() {
        args.push(format!("--glsl-shaders={}", input.glsl_shaders_arg));
    }
    // URL 与 start 不走命令行：IPC 连上后 loadfile 传入
    // （见 loadfile_command），避免流秒退带走整个进程。
    let _ = input.url;
    let _ = input.start_sec;
    args
}

/// IPC loadfile 命令（纯逻辑，可单测）：start>1s 时带 start 选项。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn loadfile_command(url: &str, start_sec: f64) -> Value {
    if start_sec > 1.0 {
        json!(["loadfile", url, "replace", -1, format!("start={start_sec:.3}")])
    } else {
        json!(["loadfile", url, "replace"])
    }
}

/// 从 mpv stderr / file_error 文本里识别 HTTP 403/404（纯逻辑，可单测）。
/// 实测形态："[curl] HTTP error 404"、"HTTP error 403 Forbidden"、
/// "Server returned 404 Not Found"。只认 http/returned 语境里的状态码，
/// URL 路径里恰好带 404 字样不误报。
pub fn http_error_code(text: &str) -> Option<u16> {
    let lower = text.to_ascii_lowercase();
    // 只认明确语境："http error/status/版本号/空格+码"、"returned 码"。
    // "https://host/404/..." 里的 http 后跟 s，不命中任何标记。
    for marker in ["http error", "http status", "http/", "http ", "returned "] {
        let mut from = 0;
        while let Some(pos) = lower[from..].find(marker) {
            let start = from + pos + marker.len();
            let window = &lower[start..lower.len().min(start + 16)];
            for tok in window.split(|c: char| !c.is_ascii_digit()) {
                if tok == "404" {
                    return Some(404);
                }
                if tok == "403" {
                    return Some(403);
                }
            }
            from = start;
        }
    }
    None
}

/// mpv stderr 状态行判定（纯逻辑，可单测）：播放中每秒刷的
/// "AV: 00:46:23 / 01:29:50 (52%) A-V: 0.000 Cache: 829s/910MB" 类行
/// （真机 yiemby.log 590 行全是它，错误行被淹没）。这类行进日志时
/// 30 秒节流一条（保留心跳+Cache 增长证据），错误行不受影响；
/// HTTP 403/404 识别在过滤之前跑，不受节流影响。
pub fn is_mpv_status_line(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("AV:")
        || line.starts_with("A-V:")
        || line.starts_with("Cache:")
        || line.starts_with("A:")
        || line.starts_with("V:")
}

/// 换形态重试决策（纯逻辑，可单测）：仅 HTTP 403/404 且还有未试候选时
/// 返回下一候选下标。下标只增、候选有限，天然不无限重试、不重复同一 URL
/// （候选链构建时已按 URL 去重）。
pub fn next_candidate_index(
    http_code: Option<u16>,
    current_index: usize,
    candidate_count: usize,
) -> Option<usize> {
    match http_code {
        Some(403) | Some(404) if current_index + 1 < candidate_count => {
            Some(current_index + 1)
        }
        _ => None,
    }
}

/// 参数日志版：空格拼接 + URL/api_key 脱敏 + 截断（纯逻辑，可单测）。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn format_args_for_log(args: &[String]) -> String {
    util::truncate(&util::redact_text(&args.join(" ")), 1200)
}

#[cfg(not(windows))]
pub fn start(
    _app: &AppHandle,
    _state: &AppState,
    _session: SessionInfo,
    _req: PlayRequest,
    _epoch: u64,
) -> Result<StartOutcome, String> {
    Err("mpv 内嵌播放仅支持 Windows 平台，当前平台无法播放".to_string())
}

#[cfg(windows)]
pub fn start(
    app: &AppHandle,
    state: &AppState,
    session: SessionInfo,
    req: PlayRequest,
    epoch: u64,
) -> Result<StartOutcome, String> {
    use std::os::windows::process::CommandExt;

    let first_candidate = req.candidates.first().cloned().ok_or_else(|| {
        util::log("[mpv] 播放候选链为空，无法播放");
        "服务器未给出可播放地址".to_string()
    })?;
    let mpv_path = find_mpv(state.resource_dir.as_deref()).ok_or_else(|| {
        util::log("[mpv] 未找到 mpv.exe（resource 目录/程序同目录/PATH 都没有）");
        "未找到播放器内核 mpv.exe，请确认安装包完整".to_string()
    })?;
    // 启动前环境诊断进 yiemby.log：exe 大小、同目录 d3dcompiler、
    // System32 vulkan-1.dll（shinchiro 构建对它有硬导入，缺失时进程
    // 加载即退、管道永远建不出来，退出码 0xC0000135）。
    let mpv_size = std::fs::metadata(&mpv_path).map(|m| m.len()).unwrap_or(0);
    let d3d = mpv_path
        .parent()
        .map(|d| d.join("d3dcompiler_43.dll").is_file())
        .unwrap_or(false);
    let vulkan = std::env::var_os("SystemRoot")
        .map(|root| {
            std::path::PathBuf::from(root)
                .join("System32")
                .join("vulkan-1.dll")
                .is_file()
        })
        .unwrap_or(false);
    util::log(&format!(
        "[mpv] mpv={} 大小={} d3dcompiler_43.dll={} vulkan-1.dll={} Anime4K={} 流={}",
        mpv_path.display(),
        mpv_size,
        if d3d { "有" } else { "无" },
        if vulkan { "有" } else { "无" },
        req.anime4k_mode,
        util::redact_url(&first_candidate.url)
    ));
    util::log(&format!(
        "[mpv] 候选链 {} 种: [{}]，先试 {}",
        req.candidates.len(),
        req.candidates
            .iter()
            .map(|c| c.kind.as_str())
            .collect::<Vec<_>>()
            .join(" > "),
        first_candidate.kind
    ));

    let (hwdec, gpu_adapter, sdr_to_hdr, sub_style, sub_font, sub_color, play_cache_dir, play_cache_keep) = {
        let cfg = state.config.lock().unwrap();
        let st = &cfg.settings;
        (st.hwdec.clone(), st.gpu_adapter.clone(), st.sdr_to_hdr,
         st.sub_style.clone(), st.sub_font.clone(), st.sub_color.clone(),
         st.play_cache_dir.clone(), st.play_cache_keep)
    };
    // cache-dir 预创建；失败就省略该参数（mpv 用默认缓存目录），不拦播放
    let cache_dir = if play_cache_dir.trim().is_empty() {
        state.cache_dir.join("mpv-cache")
    } else {
        std::path::PathBuf::from(play_cache_dir.trim())
    };
    let _ = play_cache_keep; // 保留开关：关时由清理逻辑处理，播放不删
    let cache_dir = match std::fs::create_dir_all(&cache_dir) {
        Ok(()) if cache_dir.is_dir() => Some(cache_dir),
        other => {
            util::log(&format!(
                "[mpv] 创建缓存目录失败 {:?}: {:?}，省略 --cache-dir",
                cache_dir, other.err()
            ));
            None
        }
    };
    // mpv.log 放 app 数据目录（与 yiemby.log 同处）；目录建不出来就省略
    let log_file = match std::fs::create_dir_all(state.logs_dir()) {
        Ok(()) => Some(state.logs_dir().join("mpv.log")),
        Err(e) => {
            util::log(&format!("[mpv] 创建数据目录失败: {e}，省略 --log-file"));
            None
        }
    };
    // 着色器路径启动前再验存在性（打包缺失时不传坏路径）
    let glsl_arg = filter_shader_paths(&req.glsl_shaders_arg, ';', |p| {
        std::path::Path::new(p).is_file()
    });
    if glsl_arg != req.glsl_shaders_arg {
        util::log(&format!(
            "[mpv] Anime4K 着色器有路径不存在，已过滤: 原={:?} 现={:?}",
            req.glsl_shaders_arg, glsl_arg
        ));
    }

    if req.main_hwnd == 0 {
        util::log("[mpv] 主窗口 HWND 为 0，跳过嵌入尝试，直接独立窗口");
    }
    // 0.6.2：进度条缩略图预览已移除，不再加载 thumbfast 脚本
    let thumbfast: Option<std::path::PathBuf> = None;
    // 键鼠绑定文件写缓存目录（数据目录整理：cache/input.conf）
    let input_conf = {
        let dir = state.cache_dir.clone();
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("input.conf");
        let body = "SPACE cycle pause\nk cycle pause\nMBTN_LEFT cycle pause\nLEFT seek -10\nRIGHT seek 10\nUP add volume 5\nDOWN add volume -5\nWHEEL_UP add volume 5\nWHEEL_DOWN add volume -5\n";
        match std::fs::write(&p, body) { Ok(()) => Some(p), Err(_) => None }
    };
    let plan = launch_plan(req.main_hwnd);
    let mut last_exit_code: Option<i32> = None;
    let mut last_reason = String::new();

    for (idx, mode) in plan.iter().enumerate() {
        // 0.6.21：启动前已被关闭取消就不再 spawn，免得子窗建到详情页
        if play_cancelled(state, epoch) {
            util::log("[mpv] 启动前播放已取消，中止启动");
            return Err("播放已取消".to_string());
        }
        let pipe_path = pipe_name(std::process::id(), &util::random_hex(6));
        let args = build_mpv_args(&MpvArgsInput {
            mode: *mode,
            main_hwnd: req.main_hwnd,
            pipe_path: &pipe_path,
            cache_dir: cache_dir.as_deref(),
            log_file: log_file.as_deref(),
            cache_mb: req.cache_mb,
            title: &req.title,
            start_sec: req.start_sec,
            glsl_shaders_arg: &glsl_arg,
            url: &first_candidate.url,
            proxy: crate::util::current_proxy().as_deref(),
            thumbfast_script: thumbfast.as_deref(),
            hwdec: req.hwdec_override.as_deref().unwrap_or(&hwdec),
            vo_override: req.vo_override.as_deref(),
            gpu_adapter: &gpu_adapter,
            sdr_to_hdr,
            sub_style: &sub_style,
            sub_font: &sub_font,
            sub_color: &sub_color,
            input_conf: input_conf.as_deref(),
        });
        util::log(&format!(
            "[mpv] 启动尝试 {}/{} [{}] 参数: {}",
            idx + 1,
            plan.len(),
            mode.label(),
            format_args_for_log(&args)
        ));

        let mut cmd = std::process::Command::new(&mpv_path);
        cmd.args(&args);
        // 代理双保险：--http-proxy 之外再注入子进程环境变量，
        // ffmpeg lavf 部分协议/重定向只认 env（flclash 实测视频不走代理）
        match crate::util::current_proxy() {
            Some(proxy) => {
                util::log(&format!("[proxy] mpv 走代理 {} (--http-proxy + env)", util::redact_userinfo(&proxy)));
                cmd.env("http_proxy", &proxy)
                    .env("https_proxy", &proxy)
                    .env("HTTP_PROXY", &proxy)
                    .env("HTTPS_PROXY", &proxy)
                    .env("all_proxy", &proxy);
            }
            None => util::log("[proxy] mpv 直连（未启用代理或地址无效）"),
        }
        // 捕获 stdout/stderr：参数解析错误只打 stderr 且发生在
        // log-file 初始化之前，不捕获就什么都看不到。
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
        // CREATE_NO_WINDOW：不弹控制台黑框
        cmd.creation_flags(0x0800_0000);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                util::log(&format!("[mpv] 尝试 {} spawn 失败: {e}", idx + 1));
                last_reason = format!("spawn 失败: {e}");
                continue;
            }
        };

        // Job Object 绑生命周期（0.5.6）：app 闪退/被杀时 mpv 与
        // thumbfast 子进程一并回收；句柄随会话持有，finalize 时关闭。
        #[cfg(windows)]
        let job_handle = win::assign_job(&child);
        #[cfg(not(windows))]
        let job_handle: Option<isize> = None;
        if job_handle.is_none() {
            util::log("[mpv] Job Object 绑定失败，app 异常退出时可能残留 mpv/thumbfast 进程");
        }

        // stderr/stdout 转发线程：逐行脱敏进 yiemby.log。stderr 另记录
        // HTTP 403/404（带 generation），end-file error 时靠它决定是否
        // 换下一种候选形态重试（0.2.3）。
        fn spawn_log_pipe<R: std::io::Read + Send + 'static>(
            pipe: Option<R>,
            recorder: Option<(AppState, u64)>,
        ) {
            if let Some(pipe) = pipe {
                std::thread::spawn(move || {
                    use std::io::{BufRead, BufReader};
                    // 状态行（AV:/Cache: 每秒刷屏）30 秒节流一条进日志；
                    // HTTP 403/404 识别在节流之前，换形态重试不受影响。
                    let mut last_status_log: Option<std::time::Instant> = None;
                    for line in BufReader::new(pipe).lines() {
                        if let Ok(line) = line {
                            let line = line.trim();
                            if !line.is_empty() {
                                if let Some((state, generation)) = &recorder {
                                    if let Some(code) = http_error_code(line) {
                                        state.player.lock().unwrap().last_http_error =
                                            Some((
                                                *generation,
                                                code,
                                                std::time::Instant::now(),
                                            ));
                                    }
                                }
                                if is_mpv_status_line(line) {
                                    let now = std::time::Instant::now();
                                    let throttled = last_status_log
                                        .map(|t| {
                                            now.duration_since(t)
                                                < std::time::Duration::from_secs(30)
                                        })
                                        .unwrap_or(false);
                                    if throttled {
                                        continue;
                                    }
                                    last_status_log = Some(now);
                                }
                                util::log(&format!(
                                    "[mpv][stderr] {}",
                                    util::truncate(&util::redact_text(line), 500)
                                ));
                            }
                        }
                    }
                });
            }
        }
        spawn_log_pipe(child.stdout.take(), None);
        spawn_log_pipe(
            child.stderr.take(),
            Some((state.clone(), session.generation)),
        );

        // 连接 IPC：最长等 10 秒，期间轮询子进程，退出立即失败带退出码
        let pipe = match connect_pipe(state, epoch, &mut child, &pipe_path, std::time::Duration::from_secs(10)) {
            Ok(p) => p,
            Err(fail) if fail.cancelled => {
                // 关闭取消：立即杀进程+隐藏子窗，不走降级重试
                let _ = child.kill();
                let _ = child.wait();
                close_job_handle(job_handle);
                if req.main_hwnd != 0 {
                    win::hide_mpv_children(req.main_hwnd);
                }
                util::log("[mpv] 启动中播放已取消，进程已销毁、子窗已隐藏");
                return Err("播放已取消".to_string());
            }
            Err(fail) => {
                let code = fail.exit_code.or_else(|| {
                    let _ = child.kill();
                    child.wait().ok().and_then(|s| s.code())
                });
                last_exit_code = code;
                last_reason = fail.reason.clone();
                util::log(&format!(
                    "[mpv] 尝试 {}/{} [{}] 失败: {} 退出码={}",
                    idx + 1,
                    plan.len(),
                    mode.label(),
                    fail.reason,
                    code.map(|c| format!("{c} (0x{:08X})", c as u32))
                        .unwrap_or_else(|| "未知".to_string())
                ));
                if let Some(log) = &log_file {
                    let tail = util::log_tail_redacted(log, 40, 6000);
                    if !tail.is_empty() {
                        util::log(&format!("[mpv] mpv.log 尾部: {tail}"));
                    }
                }
                close_job_handle(job_handle);
                continue;
            }
        };
        let reader_pipe = match pipe.try_clone() {
            Ok(p) => p,
            Err(e) => {
                util::log(&format!("[mpv] 尝试 {} 克隆 IPC 管道失败: {e}", idx + 1));
                last_reason = format!("克隆 IPC 管道失败: {e}");
                let _ = child.kill();
                let _ = child.wait();
                close_job_handle(job_handle);
                continue;
            }
        };

        // 0.6.21：装会话前最后核对取消——stop 时会话未建它看不到，
        // 这里若已取消直接销毁，绝不把子窗留给详情页。
        if play_cancelled(state, epoch) {
            let _ = child.kill();
            let _ = child.wait();
            close_job_handle(job_handle);
            if req.main_hwnd != 0 {
                win::hide_mpv_children(req.main_hwnd);
            }
            util::log("[mpv] 装会话前播放已取消，进程已销毁、子窗已隐藏");
            return Err("播放已取消".to_string());
        }
        // ---- 本步成功 ----
        let embedded = mode.embedded();
        util::log(&format!(
            "[mpv] 启动成功 [{}]{}",
            mode.label(),
            if embedded { "" } else { "（已降级独立窗口）" }
        ));
        let generation = session.generation;
        {
            let mut player = state.player.lock().unwrap();
            player.state = PlayerStateEvent::default();
            player.machine.apply(
                session.generation,
                PlayEvent::Start {
                    start_sec: req.start_sec,
                    duration_sec: session.duration_sec,
                },
                now_ms(),
            );
            player.sync_snapshot();
            util::log(&format!(
                "[state] gen={} seq={} idle->loading reason=start pos={:.1} dur={:.1}",
                session.generation, player.machine.seq, req.start_sec, session.duration_sec
            ));
            player.engine = "wid".to_string();
            player.pending_texture_actions.clear();
            player.texture_req = None;
            player.session = Some(session);
            // 0.6.24 IPC 写队列：专职线程串行写管道（见 send_command）
            let (ipc_tx, ipc_rx) = std::sync::mpsc::sync_channel::<String>(64);
            let ipc_dead = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            spawn_ipc_writer(pipe, ipc_rx, ipc_dead.clone(), generation);
            player.ipc_writer = Some(ipc_tx);
            player.ipc_dead = ipc_dead;
            player.child = Some(child);
            player.job_handle = job_handle;
            player.mpv_hwnd = None;
            player.main_hwnd = if embedded { Some(req.main_hwnd) } else { None };
            player.standalone = !embedded;
            player.anime4k_mode = req.anime4k_mode.clone();
            player.video_width = req.video_width;
            player.stream_candidates = req.candidates.clone();
            player.stream_candidate_index = 0;
            player.stream_start_sec = req.start_sec;
            player.last_http_error = None;
        }
        // observe 属性
        for (id, name) in [
            (1, "time-pos"),
            (2, "duration"),
            (3, "pause"),
            (4, "volume"),
            (5, "speed"),
            (6, "aid"),
            (7, "sid"),
            (8, "paused-for-cache"),
            // 0.4.0 实时速率/缓冲：重要度低，property-change 不标 important，
            // 靠 250ms 节流随 player-state 一起发，不单独刷事件
            (9, "cache-speed"),
            (10, "demuxer-cache-duration"),
            (11, "track-list"),
            (12, "secondary-sid"),
            // 0.6.23 视频区鼠标唤出：子窗吞 DOM mousemove，靠它上报
            (13, "mouse-pos"),
        ] {
            let _ = send_command(state, json!(["observe_property", id, name]));
        }
        // idle 进程已建 IPC，现在灌流；流失败走 end-file error 事件
        util::log(&format!(
            "[mpv] IPC 已连，loadfile 形态={} (1/{}) start={:.1}s 流={}",
            first_candidate.kind,
            req.candidates.len(),
            req.start_sec,
            util::redact_url(&first_candidate.url)
        ));
        if let Err(e) =
            send_command(state, loadfile_command(&first_candidate.url, req.start_sec))
        {
            util::log(&format!("[mpv] loadfile 发送失败: {e}"));
            finalize_session(state, Some(app), Some(generation), None, false);
            return Err("播放器加载命令发送失败，请重试".to_string());
        }
        {
            let app = app.clone();
            let state = state.clone();
            std::thread::spawn(move || ipc_reader_loop(app, state, generation, reader_pipe));
        }
        if embedded {
            let state = state.clone();
            std::thread::spawn(move || locate_child_loop(state, generation));
        }
        {
            let state = state.clone();
            crate::imgproxy::set_playing(true);
                std::thread::spawn(move || progress_loop(state, generation));
        }
        let notice = if embedded {
            None
        } else if *mode == LaunchMode::StandaloneGpu {
            Some("嵌入播放失败，已以独立窗口兼容模式播放".to_string())
        } else {
            Some("嵌入播放失败，已以独立窗口播放".to_string())
        };
        return Ok(StartOutcome { embedded, notice });
    }

    util::log(&format!(
        "[mpv] 全部 {} 种启动方式均失败，最后原因: {last_reason}",
        plan.len()
    ));
    Err(match last_exit_code {
        Some(code) => format!(
            "播放器内核启动失败（mpv 退出码 {code}），详情见数据目录 yiemby.log / mpv.log"
        ),
        None => "播放器内核启动失败，详情见数据目录 yiemby.log / mpv.log".to_string(),
    })
}

#[cfg(windows)]
struct ConnectFail {
    reason: String,
    exit_code: Option<i32>,
    cancelled: bool,
}

/// 连接 IPC 命名管道：mpv 建管需要时间，轮询重试至超时；
/// 期间子进程若已退出立即返回（带退出码），不傻等满超时。
#[cfg(windows)]
fn connect_pipe(
    state: &AppState,
    epoch: u64,
    child: &mut std::process::Child,
    pipe_path: &str,
    timeout: std::time::Duration,
) -> Result<std::fs::File, ConnectFail> {
    let started = std::time::Instant::now();
    loop {
        // 0.6.21：等 IPC 期间用户关闭立即中止，不等满 10 秒
        if play_cancelled(state, epoch) {
            return Err(ConnectFail {
                reason: "播放已取消".to_string(),
                exit_code: None,
                cancelled: true,
            });
        }
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(pipe_path)
        {
            Ok(file) => return Ok(file),
            Err(e) => {
                if let Ok(Some(status)) = child.try_wait() {
                    return Err(ConnectFail {
                        reason: format!(
                            "mpv 进程已退出（{}ms 后，管道未建成: {e}）",
                            started.elapsed().as_millis()
                        ),
                        exit_code: status.code(),
                        cancelled: false,
                    });
                }
                if started.elapsed() >= timeout {
                    return Err(ConnectFail {
                        reason: format!(
                            "连接 IPC 管道超时（{} 秒，mpv 进程仍在运行但未建管: {e}）",
                            timeout.as_secs()
                        ),
                        exit_code: None,
                        cancelled: false,
                    });
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

#[cfg(windows)]
fn locate_child_loop(state: AppState, generation: u64) {
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let (main_hwnd, rect, scale, alive) = {
            let player = state.player.lock().unwrap();
            (
                player.main_hwnd,
                player.last_rect,
                player.last_scale,
                player
                    .session
                    .as_ref()
                    .map(|s| s.generation == generation)
                    .unwrap_or(false),
            )
        };
        if !alive {
            return;
        }
        if let Some(main) = main_hwnd {
            if let Some(child) = win::find_mpv_child(main) {
                state.player.lock().unwrap().mpv_hwnd = Some(child);
                if let Some(rect) = rect {
                    win::apply_rect(child, Some(main), rect, scale);
                }
                return;
            }
        }
    }
    util::log("[mpv] 10 秒内未找到 mpv 子窗口，视频区域定位可能不准");
}

fn progress_loop(state: AppState, generation: u64) {
    // 1s tick：上报节流/补报/seek 超时决策全在状态机
    // （旧版固定 sleep 15s，暂停/seek 的最后状态可能迟到 15s）
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        if !tick_progress_report(&state, generation) {
            return;
        }
    }
}

/// 取出 stderr 记录的 HTTP 403/404（消费即清，避免旧记录误触发下一次）。
/// 只认本代会话、60 秒内的记录。
#[cfg(windows)]
fn take_http_error(state: &AppState, generation: u64) -> Option<u16> {
    let mut player = state.player.lock().unwrap();
    match player.last_http_error.take() {
        Some((gen, code, at))
            if gen == generation && at.elapsed() < std::time::Duration::from_secs(60) =>
        {
            Some(code)
        }
        _ => None,
    }
}

#[cfg(windows)]
fn ipc_reader_loop(
    app: AppHandle,
    state: AppState,
    generation: u64,
    pipe: std::fs::File,
) {
    use std::io::{BufRead, BufReader};
    let reader = BufReader::new(pipe);
    let mut last_emit = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(1))
        .unwrap_or_else(std::time::Instant::now);
    let mut ended_naturally = false;
    let mut mouse_gate = MousePosGate::default();
    let ipc_started = std::time::Instant::now();

    for line in reader.lines() {
        let Ok(line) = line else { break };
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match v.get("event").and_then(|e| e.as_str()) {
            Some("property-change") => {
                let name = v.get("name").and_then(|n| n.as_str()).unwrap_or("");
                let data = v.get("data").cloned().unwrap_or(Value::Null);
                // 会话已被新播放取代时，旧读线程直接退出
                if current_generation(&state) != Some(generation) {
                    return;
                }
                // 状态机字段（pos/dur/pause/buffering）先过状态机；
                // 音量/速率/轨道/徽标是非状态机字段，直写快照+bump seq
                let mut important = false;
                let mut skip_state_emit = false;
                let mut want_pause_report: Option<bool> = None;
                match name {
                    "time-pos" => {
                        if let Some(pos) = data.as_f64() {
                            let out = apply_event(&state, generation, PlayEvent::Position(pos));
                            important = out.important;
                        }
                    }
                    "duration" => {
                        if let Some(dur) = data.as_f64() {
                            important = apply_event(&state, generation, PlayEvent::Duration(dur)).important;
                        }
                    }
                    "pause" => {
                        if let Some(p) = data.as_bool() {
                            let out = apply_event(&state, generation, PlayEvent::PauseChanged(p));
                            important = out.important;
                            if out.want_report {
                                // 命令与 input.conf 按键暂停都汇到这里上报
                                // （旧版按键暂停要等 15s 周期才同步服务器）
                                want_pause_report = Some(p);
                                util::log(&format!("[pause] mpv 状态变化 paused={p}"));
                            }
                        }
                    }
                    "paused-for-cache" => {
                        if let Some(b) = data.as_bool() {
                            important = apply_event(&state, generation, PlayEvent::BufferingChanged(b)).important;
                        }
                    }
                    "volume" | "speed" | "aid" | "sid" | "secondary-sid"
                    | "cache-speed" | "demuxer-cache-duration" => {
                        let mut player = state.player.lock().unwrap();
                        match name {
                            "volume" => if let Some(vol) = data.as_f64() { player.state.volume = vol; },
                            "speed" => if let Some(sp) = data.as_f64() { player.state.speed = sp; important = true; },
                            "aid" => { player.state.audio_track = parse_track_id(&data); important = true; },
                            "sid" => { player.state.subtitle_track = parse_track_id(&data); important = true; },
                            "secondary-sid" => { player.state.secondary_subtitle_track = parse_track_id(&data); important = true; },
                            "cache-speed" => player.state.cache_speed_bps = nonneg_f64(&data),
                            _ => player.state.buffer_sec = nonneg_f64(&data),
                        }
                        // 任何字段变化都推进 seq：否则同 seq 快照被
                        // 前端守卫丢弃（暂停时改音量同步不到 UI）
                        player.machine.bump_seq();
                        player.sync_snapshot();
                    }
                    "track-list" => {
                        // 弹幕 ASS 轨注入后在此认领：外挂字幕轨
                        // title=yiemby-danmu -> secondary-sid（0.6.2）
                        let found = data.as_array().and_then(|tracks| {
                            tracks.iter().find(|t| {
                                t.get("type").and_then(|x| x.as_str()) == Some("sub")
                                    && t.get("title").and_then(|x| x.as_str()) == Some("yiemby-danmu")
                            }).and_then(|t| t.get("id")).and_then(|x| x.as_i64())
                        });
                        if let Some(id) = found {
                            // DS P2：与弹幕/副字幕命令共用 danmu_lock，
                            // 读 wanted 到下发 secondary-sid 原子化。
                            let danmu_lock = state.player.lock().unwrap().danmu_lock.clone();
                            let _danmu_guard = danmu_lock.lock().unwrap();
                            let wanted = {
                                let mut player = state.player.lock().unwrap();
                                if player.danmu_track_id != Some(id) {
                                    player.danmu_track_id = Some(id);
                                    util::log(&format!("[danmu] ASS 轨已认领 id={id}"));
                                }
                                player.danmu_wanted
                            };
                            if wanted {
                                let _ = set_property(&state, "secondary-sid", json!(id));
                            }
                        }
                    }
                    "mouse-pos" => {
                        // 独立事件，不进状态机、不 bump 快照 seq；
                        // 节流后发 player-pointer-activity 唤出控件
                        skip_state_emit = true;
                        if let Some((x, y, hover)) = parse_mouse_pos(&data) {
                            let now_ms = ipc_started.elapsed().as_millis() as u64;
                            if mouse_gate.should_emit(x, y, now_ms) {
                                let _ = app.emit(
                                    "player-pointer-activity",
                                    &json!({ "x": x, "y": y, "hover": hover, "source": "mpv" }),
                                );
                            }
                        }
                    }
                    _ => {}
                }
                if let Some(p) = want_pause_report {
                    request_progress_report(&state, "pause-change", Some(p));
                }
                // 节流：重要变化立即发，time-pos 至多 4 次/秒
                if !skip_state_emit && (important || last_emit.elapsed() >= std::time::Duration::from_millis(250)) {
                    last_emit = std::time::Instant::now();
                    let event = state.player.lock().unwrap().state.clone();
                    let _ = app.emit("player-state", &event);
                }
            }
            Some("playback-restart") => {
                // 首帧已渲染（黑屏看门狗信号）；seek 后触发则 seek 完成
                let was_first = state.player.lock().unwrap().machine.first_frame;
                if !was_first {
                    util::log("[mpv] 首帧已渲染 (playback-restart)");
                }
                apply_event(&state, generation, PlayEvent::FirstFrame);
                let event = state.player.lock().unwrap().state.clone();
                let _ = app.emit("player-state", &event);
            }
            Some("file-loaded") => {
                let (kind, idx, total) = {
                    let mut player = state.player.lock().unwrap();
                    player.last_http_error = None;
                    (
                        player
                            .stream_candidates
                            .get(player.stream_candidate_index)
                            .map(|c| c.kind.clone())
                            .unwrap_or_default(),
                        player.stream_candidate_index + 1,
                        player.stream_candidates.len(),
                    )
                };
                // 状态机 loaded：loading 期排队的 seek/pause 在此落地
                apply_event(&state, generation, PlayEvent::FileLoaded);
                util::log(&format!("[mpv] 流打开成功 形态={kind} ({idx}/{total})"));
                let event = state.player.lock().unwrap().state.clone();
                let _ = app.emit("player-state", &event);
            }
            Some("end-file") => {
                let reason = v.get("reason").and_then(|r| r.as_str()).unwrap_or("");
                if reason == "eof" {
                    ended_naturally = true;
                    // 先落 Ended 终态+发快照，前端据 phase 知道播完，
                    // 再 finalize（发 player-ended/销毁/上报）
                    apply_event(&state, generation, PlayEvent::Eof);
                    let event = state.player.lock().unwrap().state.clone();
                    let _ = app.emit("player-state", &event);
                    let duration = {
                        let player = state.player.lock().unwrap();
                        if player.machine.duration_sec > 0.0 {
                            player.machine.duration_sec
                        } else {
                            player.session.as_ref().map(|s| s.duration_sec).unwrap_or(player.state.duration_sec)
                        }
                    };
                    let app2 = app.clone();
                    let state2 = state.clone();
                    std::thread::spawn(move || {
                        finalize_session(
                            &state2,
                            Some(&app2),
                            Some(generation),
                            Some(duration),
                            true,
                        );
                    });
                } else if reason == "error" {
                    let file_error = v
                        .get("file_error")
                        .and_then(|e| e.as_str())
                        .unwrap_or("")
                        .to_string();
                    // HTTP 403/404 判定：优先 stderr 记录（实测
                    // "[curl] HTTP error 404"，file_error 只有
                    // "loading failed"），file_error 本身含状态码也认。
                    // stderr 线程与 IPC 线程异步，end-file 可能先到：
                    // 没记录时短等最多 2s 再判定（仅错误路径，全量 DS P2）。
                    let mut http_code = http_error_code(&file_error).or_else(|| {
                        take_http_error(&state, generation)
                    });
                    if http_code.is_none() {
                        for _ in 0..20 {
                            std::thread::sleep(std::time::Duration::from_millis(100));
                            http_code = take_http_error(&state, generation);
                            if http_code.is_some() {
                                break;
                            }
                        }
                    }
                    // 换形态重试：还有未试候选就 loadfile 下一种
                    // （保持 start 位置；已播过则不回退），不报错、
                    // 不结束会话。下标只增，全部试完才走下面报错。
                    let retry = {
                        let mut player = state.player.lock().unwrap();
                        let current = player
                            .session
                            .as_ref()
                            .map(|s| {
                                s.generation == generation && !s.stopped_reported
                            })
                            .unwrap_or(false);
                        if current {
                            next_candidate_index(
                                http_code,
                                player.stream_candidate_index,
                                player.stream_candidates.len(),
                            )
                            .map(|next| {
                                let failed_kind = player
                                    .stream_candidates
                                    .get(player.stream_candidate_index)
                                    .map(|c| c.kind.clone())
                                    .unwrap_or_default();
                                player.stream_candidate_index = next;
                                let candidate =
                                    player.stream_candidates[next].clone();
                                if let Some(session) = player.session.as_mut() {
                                    session.play_method =
                                        candidate.play_method.clone();
                                }
                                let resume_sec = player
                                    .state
                                    .position_sec
                                    .max(player.stream_start_sec);
                                (
                                    failed_kind,
                                    candidate,
                                    next,
                                    player.stream_candidates.len(),
                                    resume_sec,
                                )
                            })
                        } else {
                            None
                        }
                    };
                    if let Some((failed_kind, candidate, next, total, resume_sec)) =
                        retry
                    {
                        util::log(&format!(
                            "[mpv] 形态 {failed_kind} 打开失败 HTTP {}（end-file error: {}），换下一种形态 {} ({}/{}) loadfile start={:.1}s 流={}",
                            http_code.unwrap_or(0),
                            util::redact_text(&file_error),
                            candidate.kind,
                            next + 1,
                            total,
                            resume_sec,
                            util::redact_url(&candidate.url)
                        ));
                        apply_event(
                            &state,
                            generation,
                            PlayEvent::CandidateRetry { resume_sec },
                        );
                        match send_command(
                            &state,
                            loadfile_command(&candidate.url, resume_sec),
                        ) {
                            Ok(()) => continue,
                            Err(e) => {
                                util::log(&format!(
                                    "[mpv] 换形态 {} loadfile 发送失败: {e}",
                                    candidate.kind
                                ));
                            }
                        }
                    } else {
                        let (tried, total) = {
                            let player = state.player.lock().unwrap();
                            (
                                player.stream_candidate_index + 1,
                                player.stream_candidates.len(),
                            )
                        };
                        util::log(&format!(
                            "[mpv] end-file error: {}（HTTP {:?}，候选已试 {}/{}，不再重试）",
                            util::redact_text(&file_error),
                            http_code,
                            tried.min(total.max(1)),
                            total
                        ));
                    }
                    apply_event(&state, generation, PlayEvent::EndError);
                    let _ = app.emit(
                        "player-error",
                        json!({ "message": "播放失败：服务器流打开出错，请重试或换一集" }),
                    );
                    let state2 = state.clone();
                    std::thread::spawn(move || {
                        finalize_session(&state2, None, Some(generation), None, false);
                    });
                }
            }
            _ => {}
        }
    }

    // 管道关闭：mpv 已退出。若会话还在且不是自然播完/手动停止，视为异常退出。
    if !ended_naturally {
        let still_current = {
            let player = state.player.lock().unwrap();
            player
                .session
                .as_ref()
                .map(|s| s.generation == generation && !s.stopped_reported && !s.intentional_stop)
                .unwrap_or(false)
        };
        if still_current {
            // 异常退出留证（0.5.6）：退出码 + mpv.log 尾部进 yiemby.log，
            // 否则下次闪退还是只有「进程消失」四个字。
            let exit_desc = {
                let mut player = state.player.lock().unwrap();
                match player.child.as_mut() {
                    Some(child) => {
                        let mut desc = "未知（进程句柄仍在）".to_string();
                        for _ in 0..20 {
                            match child.try_wait() {
                                Ok(Some(status)) => {
                                    desc = format!(
                                        "code={:?} (0x{:08X})",
                                        status.code(),
                                        status.code().unwrap_or(0) as u32
                                    );
                                    break;
                                }
                                Ok(None) => {
                                    std::thread::sleep(std::time::Duration::from_millis(100))
                                }
                                Err(e) => {
                                    desc = format!("try_wait 失败: {e}");
                                    break;
                                }
                            }
                        }
                        desc
                    }
                    None => "无子进程句柄".to_string(),
                }
            };
            util::log(&format!("[mpv] 异常退出 generation={generation} {exit_desc}"));
            let tail = util::log_tail_redacted(&state.logs_dir().join("mpv.log"), 40, 6000);
            if !tail.is_empty() {
                util::log(&format!("[mpv] 异常退出 mpv.log 尾部: {tail}"));
            }
            apply_event(&state, generation, PlayEvent::EndError);
            let _ = app.emit(
                "player-error",
                json!({ "message": "播放内核异常退出，已停止播放（日志见数据目录 yiemby.log）" }),
            );
            finalize_session(&state, Some(&app), Some(generation), None, false);
        }
    }
}

/// cache-speed / demuxer-cache-duration 属性值 -> 非负 f64（纯逻辑，可单测）。
/// mpv 无缓存/未加载时给 null（property unavailable），归 0 而不是保留旧值，
/// 前端速率显示不挂着一个早已过期的数字。
#[cfg_attr(not(windows), allow(dead_code))]
pub fn nonneg_f64(data: &Value) -> f64 {
    data.as_f64()
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0)
}

/// aid/sid 属性值：数字 / "no" / false / 数字字符串 -> i64（-1 表示无/关）
fn parse_track_id(data: &Value) -> i64 {
    if let Some(n) = data.as_i64() {
        return n;
    }
    if let Some(f) = data.as_f64() {
        return f as i64;
    }
    if let Some(s) = data.as_str() {
        return s.parse::<i64>().unwrap_or(-1);
    }
    -1
}

// ---------------------------------------------------------------------------
// 纹理引擎（0.7.0-beta.1 electron-libmpv）：Rust 仍是状态/上报权威。
// play 只建会话+上报，内部计划（候选 URL 链等）经 PlayResultDto 的
// __texture_plan 交 Electron 主进程剥离执行，渲染层永不见 api_key URL。
// libmpv 属性/事件由主进程节流转发 texture_event 喂同一状态机；
// player_cmd 的落地动作经 pending_texture_actions 队列返回主进程。
// ---------------------------------------------------------------------------

pub fn hwdec_mpv_value(setting: &str) -> &'static str {
    match setting {
        "d3d11-copy" => "d3d11va-copy",
        "d3d11" => "d3d11va",
        "no" => "no",
        _ => "auto-safe",
    }
}

pub fn drain_texture_actions(state: &AppState) -> Vec<Value> {
    std::mem::take(&mut state.player.lock().unwrap().pending_texture_actions)
}

pub fn current_engine(state: &AppState) -> String {
    state.player.lock().unwrap().engine.clone()
}

/// 纹理模式启动：装会话、状态机 Start、候选链、进度上报线程，
/// 返回给主进程的内部计划。跨平台（Linux 软件帧验收也走这里）。
pub fn start_texture(
    _app: &AppHandle,
    state: &AppState,
    mut session: SessionInfo,
    req: PlayRequest,
    epoch: u64,
) -> Result<(StartOutcome, Value), String> {
    if play_cancelled(state, epoch) {
        return Err("播放已取消".to_string());
    }
    if req.candidates.is_empty() {
        return Err("服务器未给出可播放地址".to_string());
    }
    session.engine = "texture".to_string();
    let generation = session.generation;
    let (hwdec, gpu_adapter, sdr_to_hdr, hdr_output, sub_style, sub_font, sub_color,
         sub2_style, sub2_font, sub2_color) = {
        let cfg = state.config.lock().unwrap();
        let s = &cfg.settings;
        (s.hwdec.clone(), s.gpu_adapter.clone(), s.sdr_to_hdr, s.hdr_output,
         s.sub_style.clone(), s.sub_font.clone(), s.sub_color.clone(),
         s.sub2_style.clone(), s.sub2_font.clone(), s.sub2_color.clone())
    };
    let hwdec_setting = req.hwdec_override.clone().unwrap_or(hwdec);
    #[cfg(windows)]
    let glsl_sep = ';';
    #[cfg(not(windows))]
    let glsl_sep = ':';
    let glsl_paths: Vec<String> = req.glsl_shaders_arg.split(glsl_sep)
        .map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    let plan = json!({
        "engine": "texture",
        "generation": generation,
        "title": req.title,
        "candidates": req.candidates.iter().map(|c| json!({
            "kind": c.kind, "play_method": c.play_method, "url": c.url,
        })).collect::<Vec<_>>(),
        "start_sec": req.start_sec,
        "duration_sec": session.duration_sec,
        "cache_mb": req.cache_mb,
        "glsl_paths": glsl_paths,
        "anime4k_mode": req.anime4k_mode,
        "video_width": req.video_width,
        "hwdec": hwdec_mpv_value(&hwdec_setting),
        "hwdec_setting": hwdec_setting,
        "gpu_adapter": gpu_adapter,
        "hdr_output": hdr_output,
        "sdr_to_hdr": sdr_to_hdr,
        "proxy": crate::util::current_proxy(),
        "sub": { "style": sub_style, "font": sub_font, "color": sub_color },
        "sub2": { "style": sub2_style, "font": sub2_font, "color": sub2_color },
        "vo_override": req.vo_override,
    });
    {
        let mut player = state.player.lock().unwrap();
        player.state = PlayerStateEvent::default();
        player.machine.apply(generation, PlayEvent::Start {
            start_sec: req.start_sec, duration_sec: session.duration_sec,
        }, now_ms());
        player.sync_snapshot();
        player.engine = "texture".to_string();
        player.pending_texture_actions.clear();
        player.texture_req = Some(TextureReqSnapshot {
            candidates: req.candidates.clone(),
            title: req.title.clone(),
            cache_mb: req.cache_mb,
            glsl_shaders_arg: req.glsl_shaders_arg.clone(),
            anime4k_mode: req.anime4k_mode.clone(),
            video_width: req.video_width,
            vo_override: req.vo_override.clone(),
            hwdec_override: req.hwdec_override.clone(),
        });
        player.session = Some(session);
        player.child = None;
        player.ipc_writer = None;
        player.mpv_hwnd = None;
        player.main_hwnd = if req.main_hwnd != 0 { Some(req.main_hwnd) } else { None };
        player.standalone = true; // set_video_rect 不定位子窗
        player.anime4k_mode = req.anime4k_mode.clone();
        player.video_width = req.video_width;
        player.stream_candidates = req.candidates.clone();
        player.stream_candidate_index = 0;
        player.stream_start_sec = req.start_sec;
        player.last_http_error = None;
        player.last_texture_emit = None;
    }
    crate::imgproxy::set_playing(true);
    {
        let state = state.clone();
        std::thread::spawn(move || progress_loop(state, generation));
    }
    util::log(&format!(
        "[texture] 会话已建 gen={generation} 候选 {} 种 start={:.1}s Anime4K={} hwdec={} hdr_output={hdr_output}",
        req.candidates.len(), req.start_sec, req.anime4k_mode,
        hwdec_mpv_value(&hwdec_setting),
    ));
    Ok((StartOutcome { embedded: true, notice: None }, plan))
}

fn emit_texture_state(app: &AppHandle, state: &AppState, force: bool) {
    let event = {
        let mut player = state.player.lock().unwrap();
        let now = std::time::Instant::now();
        let due = player.last_texture_emit
            .map(|t| now.duration_since(t) >= std::time::Duration::from_millis(250))
            .unwrap_or(true);
        if !force && !due { return; }
        player.last_texture_emit = Some(now);
        player.state.clone()
    };
    let _ = app.emit("player-state", &event);
}

/// 主进程转发的 libmpv 事件/属性。返回待执行动作（换候选 loadfile、
/// 状态机落地 seek/pause、弹幕轨认领 secondary-sid 等）。
/// args: {generation, type, name, value, reason, http_code, file_error, tracks}
pub fn texture_event(app: &AppHandle, state: &AppState, args: &Value) -> Result<Value, String> {
    let generation = args.get("generation").and_then(|v| v.as_u64()).unwrap_or(0);
    let ty = args.get("type").and_then(|v| v.as_str()).unwrap_or("");
    // 旧代/已停播事件直接丢弃（换集竞态）
    if current_generation(state) != Some(generation) {
        return Ok(json!({ "actions": [] }));
    }
    if current_engine(state) != "texture" {
        return Ok(json!({ "actions": [] }));
    }
    match ty {
        "property" => {
            let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let data = args.get("value").cloned().unwrap_or(Value::Null);
            let mut important = false;
            let mut want_pause_report: Option<bool> = None;
            match name {
                "time-pos" => if let Some(pos) = data.as_f64() {
                    important = apply_event(state, generation, PlayEvent::Position(pos)).important;
                },
                "duration" => if let Some(dur) = data.as_f64() {
                    important = apply_event(state, generation, PlayEvent::Duration(dur)).important;
                },
                "pause" => if let Some(p) = data.as_bool() {
                    let out = apply_event(state, generation, PlayEvent::PauseChanged(p));
                    important = out.important;
                    if out.want_report { want_pause_report = Some(p); }
                },
                "paused-for-cache" => if let Some(b) = data.as_bool() {
                    important = apply_event(state, generation, PlayEvent::BufferingChanged(b)).important;
                },
                "volume" | "speed" | "aid" | "sid" | "secondary-sid"
                | "cache-speed" | "demuxer-cache-duration" => {
                    let mut player = state.player.lock().unwrap();
                    match name {
                        "volume" => if let Some(v) = data.as_f64() { player.state.volume = v; },
                        "speed" => if let Some(v) = data.as_f64() { player.state.speed = v; important = true; },
                        "aid" => { player.state.audio_track = parse_track_id(&data); important = true; },
                        "sid" => { player.state.subtitle_track = parse_track_id(&data); important = true; },
                        "secondary-sid" => { player.state.secondary_subtitle_track = parse_track_id(&data); important = true; },
                        "cache-speed" => player.state.cache_speed_bps = nonneg_f64(&data),
                        _ => player.state.buffer_sec = nonneg_f64(&data),
                    }
                    player.machine.bump_seq();
                    player.sync_snapshot();
                }
                _ => {}
            }
            if let Some(p) = want_pause_report {
                request_progress_report(state, "pause-change", Some(p));
            }
            emit_texture_state(app, state, important);
        }
        "file-loaded" => {
            apply_event(state, generation, PlayEvent::FileLoaded);
            util::log("[texture] file-loaded");
            emit_texture_state(app, state, true);
        }
        "playback-restart" => {
            let was_first = state.player.lock().unwrap().machine.first_frame;
            if !was_first { util::log("[texture] 首帧已渲染 (playback-restart)"); }
            apply_event(state, generation, PlayEvent::FirstFrame);
            emit_texture_state(app, state, true);
        }
        "track-list" => {
            let tracks = args.get("tracks").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let found = tracks.iter().find(|t| {
                t.get("type").and_then(|x| x.as_str()) == Some("sub")
                    && t.get("title").and_then(|x| x.as_str()) == Some("yiemby-danmu")
            }).and_then(|t| t.get("id")).and_then(|x| x.as_i64());
            if let Some(id) = found {
                let danmu_lock = state.player.lock().unwrap().danmu_lock.clone();
                let _guard = danmu_lock.lock().unwrap();
                let wanted = {
                    let mut player = state.player.lock().unwrap();
                    if player.danmu_track_id != Some(id) {
                        player.danmu_track_id = Some(id);
                        util::log(&format!("[texture][danmu] ASS 轨已认领 id={id}"));
                    }
                    player.danmu_wanted
                };
                if wanted {
                    let _ = set_property(state, "secondary-sid", json!(id));
                }
            }
        }
        "end-file" => {
            let reason = args.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            if reason == "eof" {
                apply_event(state, generation, PlayEvent::Eof);
                emit_texture_state(app, state, true);
                let duration = {
                    let player = state.player.lock().unwrap();
                    if player.machine.duration_sec > 0.0 { player.machine.duration_sec }
                    else { player.session.as_ref().map(|s| s.duration_sec).unwrap_or(0.0) }
                };
                let app2 = app.clone();
                let state2 = state.clone();
                std::thread::spawn(move || {
                    finalize_session(&state2, Some(&app2), Some(generation), Some(duration), true);
                });
            } else if reason == "error" {
                let file_error = args.get("file_error").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let http_code = args.get("http_code").and_then(|v| v.as_u64())
                    .map(|c| c as u16).or_else(|| http_error_code(&file_error));
                // 未 loaded 就打开失败：403/404 明确换链；码未知也换
                // （libmpv 日志未必给 HTTP 码，候选有限不无限重试）。
                // 已 loaded 后出错不换链（保位置也救不回，报人话）。
                let retry = {
                    let mut player = state.player.lock().unwrap();
                    let current = player.session.as_ref()
                        .map(|s| s.generation == generation && !s.stopped_reported)
                        .unwrap_or(false);
                    let loaded = player.machine.loaded;
                    if current && !loaded && player.stream_candidate_index + 1 < player.stream_candidates.len() {
                        let next = player.stream_candidate_index + 1;
                        let failed_kind = player.stream_candidates[player.stream_candidate_index].kind.clone();
                        player.stream_candidate_index = next;
                        let candidate = player.stream_candidates[next].clone();
                        if let Some(s) = player.session.as_mut() {
                            s.play_method = candidate.play_method.clone();
                        }
                        let resume_sec = player.state.position_sec.max(player.stream_start_sec);
                        Some((failed_kind, candidate, next, player.stream_candidates.len(), resume_sec))
                    } else { None }
                };
                if let Some((failed_kind, candidate, next, total, resume_sec)) = retry {
                    util::log(&format!(
                        "[texture] 形态 {failed_kind} 打开失败 HTTP {:?}，换下一种形态 {} ({}/{}) start={:.1}s",
                        http_code, candidate.kind, next + 1, total, resume_sec,
                    ));
                    apply_event(state, generation, PlayEvent::CandidateRetry { resume_sec });
                    // loadfile 动作带候选 URL，只回主进程
                    state.player.lock().unwrap().pending_texture_actions.push(json!({
                        "texture_loadfile": {
                            "url": candidate.url, "kind": candidate.kind,
                            "start_sec": resume_sec, "index": next,
                        }
                    }));
                    emit_texture_state(app, state, true);
                } else {
                    util::log(&format!(
                        "[texture] end-file error: {} HTTP {:?}",
                        util::truncate(&util::redact_text(&file_error), 300), http_code,
                    ));
                    apply_event(state, generation, PlayEvent::EndError);
                    let _ = app.emit("player-error",
                        json!({ "message": "播放失败：服务器流打开出错，请重试或换一集" }));
                    let state2 = state.clone();
                    std::thread::spawn(move || {
                        finalize_session(&state2, None, Some(generation), None, false);
                    });
                }
            }
        }
        other => {
            util::log(&format!("[texture] 未知事件类型 {other}，忽略"));
        }
    }
    Ok(json!({ "actions": drain_texture_actions(state) }))
}


// ---------------------------------------------------------------------------
// Win32 子窗口查找与定位
// ---------------------------------------------------------------------------

#[cfg(windows)]
mod win {
    use super::{physical_rect, VideoRect};
    use std::ffi::c_void;

    // Raw Win32 FFI instead of the `windows` crate: Tauri already pulls a
    // different windows-core version, and mixing two HWND types breaks the
    // build. These few functions are stable C ABI.
    type Hwnd = *mut c_void;
    #[repr(C)]
    #[derive(Default)]
    struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
    type EnumProc = unsafe extern "system" fn(Hwnd, isize) -> i32;
    #[link(name = "user32")]
    extern "system" {
        fn EnumChildWindows(parent: Hwnd, proc: Option<EnumProc>, lparam: isize) -> i32;
        fn GetClassNameW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
        fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
        fn GetDpiForWindow(hwnd: Hwnd) -> u32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
        fn ShowWindowAsync(hwnd: Hwnd, cmd: i32) -> i32;
        fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    }
    const HWND_TOP: Hwnd = std::ptr::null_mut();
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SWP_SHOWWINDOW: u32 = 0x0040;

    struct ChildInfo { hwnd: isize, class_name: String, area: i64, visible: bool }

    unsafe extern "system" fn enum_proc(hwnd: Hwnd, lparam: isize) -> i32 {
        let children = &mut *(lparam as *mut Vec<ChildInfo>);
        let mut buf = [0u16; 256];
        let len = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let class_name = if len > 0 { String::from_utf16_lossy(&buf[..len as usize]) } else { String::new() };
        let mut rect = Rect::default();
        let _ = GetWindowRect(hwnd, &mut rect);
        let area = (rect.right - rect.left) as i64 * (rect.bottom - rect.top) as i64;
        children.push(ChildInfo { hwnd: hwnd as isize, class_name, area, visible: IsWindowVisible(hwnd) != 0 });
        1
    }

    pub fn find_mpv_child(main_hwnd: isize) -> Option<isize> {
        let mut children: Vec<ChildInfo> = Vec::new();
        unsafe { let _ = EnumChildWindows(main_hwnd as Hwnd, Some(enum_proc), &mut children as *mut Vec<ChildInfo> as isize); }
        // 诊断：子窗口清单只记一次进 yiemby.log（set_video_rect 会反复
        // 调用本函数，每次都记会把日志刷爆）。
        static LOGGED_CHILDREN: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !LOGGED_CHILDREN.swap(true, std::sync::atomic::Ordering::SeqCst) {
            for c in &children {
                crate::util::log(&format!(
                    "[mpv] child hwnd={:#x} class={:?} area={} visible={}",
                    c.hwnd, c.class_name, c.area, c.visible
                ));
            }
        }
        if let Some(mpv) = children.iter().find(|c| c.class_name.to_ascii_lowercase().contains("mpv")) {
            return Some(mpv.hwnd);
        }
        children.iter().filter(|c| c.visible && c.area > 0)
            .filter(|c| { let class = c.class_name.to_ascii_lowercase();
                !class.contains("chrome") && !class.contains("webview") && !class.contains("intermediate") })
            .max_by_key(|c| c.area).map(|c| c.hwnd)
    }

    /// 主窗口 DPI -> scale（144/96=1.5）；查不到（返回 0）给 None。
    pub fn dpi_scale(main_hwnd: isize) -> Option<f64> {
        let dpi = unsafe { GetDpiForWindow(main_hwnd as Hwnd) };
        if dpi == 0 { None } else { Some(dpi as f64 / 96.0) }
    }

    /// 主窗口客户区物理尺寸（日志对账用：physical rect 应落在客户区内）。
    pub fn client_size(main_hwnd: isize) -> Option<(i32, i32)> {
        let mut rect = Rect::default();
        let ok = unsafe { GetClientRect(main_hwnd as Hwnd, &mut rect) };
        if ok == 0 { None } else { Some((rect.right - rect.left, rect.bottom - rect.top)) }
    }

    // ---- Job Object（0.5.6）：mpv + thumbfast 子进程绑 app 生命周期 ----
    #[repr(C)]
    #[derive(Default)]
    struct BasicLimitInfo {
        per_process_user_time: i64,
        per_job_user_time: i64,
        limit_flags: u32,
        min_working_set: usize,
        max_working_set: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimitInfo {
        basic: BasicLimitInfo,
        io: [u64; 6],
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory: usize,
        peak_job_memory: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attrs: *mut c_void, name: *const u16) -> Hwnd;
        fn SetInformationJobObject(job: Hwnd, class: i32, info: *mut c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: Hwnd, process: Hwnd) -> i32;
        fn CloseHandle(handle: Hwnd) -> i32;
    }
    /// 建 KILL_ON_JOB_CLOSE 的 Job 并把子进程塞进去；返回 job 句柄
    /// （调用方必须持有到子进程退出后再 close_job，否则立即杀进程）。
    /// app 崩溃/被杀时 OS 关句柄，mpv 与 thumbfast 子进程一并被杀，
    /// 不留占着流连接的孤儿。失败返回 None（不拦播放）。
    pub fn assign_job(child: &std::process::Child) -> Option<isize> {
        use std::os::windows::io::AsRawHandle;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info = ExtendedLimitInfo::default();
            info.basic.limit_flags = 0x0000_2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            // JobObjectExtendedLimitInformation = 9
            if SetInformationJobObject(
                job,
                9,
                &mut info as *mut _ as *mut c_void,
                std::mem::size_of::<ExtendedLimitInfo>() as u32,
            ) == 0
            {
                CloseHandle(job);
                return None;
            }
            if AssignProcessToJobObject(job, child.as_raw_handle() as Hwnd) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(job as isize)
        }
    }
    pub fn close_job(job: isize) {
        unsafe { CloseHandle(job as Hwnd); }
    }

    /// 隐藏 mpv 子窗并投递 WM_CLOSE：跨进程 ShowWindow 有效，
    /// 残留画面先消失，进程随后由 kill/Job 回收。
    pub fn hide_window(hwnd: isize) {
        // 0.6.21 全异步：目标窗口线程卡住（mpv 打开流）时同步
        // ShowWindow/SetWindowPos 会等它泵消息，藏窗迟到数十秒。
        // ShowWindowAsync + SWP_ASYNCWINDOWPOS 立即返回。
        unsafe {
            let _ = ShowWindowAsync(hwnd as Hwnd, 0); // SW_HIDE
            // 清 rect：缩到 0 并移出客户区，残留帧无处可画
            let _ = SetWindowPos(hwnd as Hwnd, HWND_TOP, -32000, -32000, 0, 0,
                SWP_NOACTIVATE | 0x0080 /* SWP_HIDEWINDOW */ | 0x4000 /* SWP_ASYNCWINDOWPOS */);
            let _ = PostMessageW(hwnd as Hwnd, 0x0010, 0, 0); // WM_CLOSE
        }
    }

    /// 枚举主窗子窗隐藏 mpv 子窗（mpv_hwnd 丢失/过期时的兜底销毁）。
    pub fn hide_mpv_children(main_hwnd: isize) {
        if let Some(child) = find_mpv_child(main_hwnd) {
            hide_window(child);
        }
    }

    pub fn apply_rect(mpv_hwnd: isize, main_hwnd: Option<isize>, rect: VideoRect, scale_factor: f64) {
        let client = main_hwnd.and_then(client_size);
        let (x, y, width, height) =
            super::clamp_rect(physical_rect(rect, scale_factor), client);
        // 0.6.23 SWP_ASYNCWINDOWPOS：mpv 线程忙（打开流/切集）时
        // 同步 SetWindowPos 会阻塞 sidecar 的 rect 处理；异步投递
        // 到子窗线程队列，z-order（HWND_TOP）/显示语义不变，与
        // hide_window 的异步藏窗同队列 FIFO，不会乱序复活。
        unsafe { let _ = SetWindowPos(mpv_hwnd as Hwnd, HWND_TOP, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW | 0x4000 /* SWP_ASYNCWINDOWPOS */); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn sample_args(mode: LaunchMode) -> Vec<String> {
        build_mpv_args(&MpvArgsInput {
            mode,
            main_hwnd: 12345,
            pipe_path: r"\\.\pipe\nep-emby-mpv-1-abcdef",
            cache_dir: Some(Path::new(r"C:\Users\Simon\AppData\Local\cache\mpv-cache")),
            log_file: Some(Path::new(r"C:\Users\Simon\AppData\Roaming\lol.1e.nepemby\mpv.log")),
            cache_mb: 1024,
            title: "测试 影片",
            start_sec: 0.0,
            glsl_shaders_arg: "",
            url: "https://video.1e.lol/Videos/1/stream.mkv?api_key=SECRET",
            proxy: None,
            thumbfast_script: None,
            hwdec: "auto", vo_override: None, gpu_adapter: "", sdr_to_hdr: false,
            sub_style: "outline", sub_font: "", sub_color: "", input_conf: None,
        })
    }

    #[test]
    fn launch_plan_order_and_zero_hwnd() {
        assert_eq!(
            launch_plan(999),
            vec![
                LaunchMode::EmbeddedGpuNext,
                LaunchMode::StandaloneGpuNext,
                LaunchMode::StandaloneGpu
            ]
        );
        // HWND 无效跳过嵌入
        assert_eq!(
            launch_plan(0),
            vec![LaunchMode::StandaloneGpuNext, LaunchMode::StandaloneGpu]
        );
    }

    #[test]
    fn clamp_rect_to_client() {
        // 全屏退出瞬间旧 rect：client 已 1280x800，rect 还是 2544x1260
        assert_eq!(clamp_rect((0, 58, 2544, 1260), Some((1280, 800))), (0, 58, 1280, 742));
        // 正常 rect 不动
        assert_eq!(clamp_rect((0, 58, 1280, 629), Some((1280, 800))), (0, 58, 1280, 629));
        // 负坐标/零尺寸兜底；无 client 只做非负钳制
        assert_eq!(clamp_rect((-5, -5, 0, 0), Some((1280, 800))), (0, 0, 1, 1));
        assert_eq!(clamp_rect((0, 58, 2544, 1260), None), (0, 58, 2544, 1260));
        assert_eq!(clamp_rect((2000, 900, 100, 100), Some((1280, 800))), (1279, 799, 1, 1));
    }

    #[test]
    fn pipe_name_random_suffix() {
        let a = pipe_name(4242, "aaaaaa");
        let b = pipe_name(4242, "bbbbbb");
        assert_ne!(a, b);
        assert!(a.starts_with(r"\\.\pipe\nep-emby-mpv-4242-"));
    }

    #[test]
    fn thumbfast_args_only_embedded_and_command_shape() {
        let mut input = MpvArgsInput {
            mode: LaunchMode::EmbeddedGpuNext, main_hwnd: 1, pipe_path: "p",
            cache_dir: None, log_file: None, cache_mb: 512, title: "t",
            start_sec: 0.0, glsl_shaders_arg: "", url: "", proxy: None,
            thumbfast_script: Some(Path::new(r"C:\app\mpv-scripts\thumbfast.lua")),
            hwdec: "auto", vo_override: None, gpu_adapter: "", sdr_to_hdr: false,
            sub_style: "outline", sub_font: "", sub_color: "",
            input_conf: None,
        };
        let args = build_mpv_args(&input);
        assert!(args.iter().any(|a| a.starts_with("--script=") && a.ends_with("thumbfast.lua")));
        assert!(args.iter().any(|a| a.contains("thumbfast-network=yes")));
        input.mode = LaunchMode::StandaloneGpuNext;
        let args = build_mpv_args(&input);
        assert!(!args.iter().any(|a| a.starts_with("--script=")));
        assert_eq!(thumbfast_command(12.5, 100, 200),
            json!(["script-message-to", "thumbfast", "thumb", "12.500", "100", "200"]));
        assert_eq!(thumbfast_command(-1.0, 0, 0),
            json!(["script-message-to", "thumbfast", "clear"]));
    }

    #[test]
    fn embedded_args_have_wid_gpu_next_log_and_no_config() {
        let args = sample_args(LaunchMode::EmbeddedGpuNext);
        assert!(args.contains(&"--wid=12345".to_string()));
        assert!(args.contains(&"--vo=gpu-next".to_string()));
        assert!(args.contains(&"--no-config".to_string()));
        assert!(args.iter().any(|a| a.starts_with("--log-file=") && a.ends_with("mpv.log")));
        assert!(args.iter().any(|a| a.starts_with("--demuxer-cache-dir=")));
        // --cache-dir 是 mpv 已移除的旧选项名，传了参数解析秒退（0.2.2 根因）
        assert!(!args.iter().any(|a| a.starts_with("--cache-dir=")));
        assert!(args.contains(&"--idle=yes".to_string()));
        assert!(args.contains(&"--keep-open=yes".to_string()));
        // --terminal=no 会吞参数解析错误，禁止加
        assert!(!args.iter().any(|a| a.starts_with("--terminal")));
        assert!(args.contains(&"--osc=no".to_string()));
        // 嵌入必加 keepaspect-window=no：不加 mpv 按视频比例自己 resize
        // 子窗口，与 SetWindowPos 的 rect 打架，视频被推上去（0.4.0 修）
        assert!(args.contains(&"--keepaspect-window=no".to_string()));
        // 空着色器不传该参数
        assert!(!args.iter().any(|a| a.starts_with("--glsl-shaders")));
        // idle 架构：URL/start 不走命令行，IPC loadfile 传入
        assert!(!args.iter().any(|a| a.contains("api_key")));
        assert!(!args.iter().any(|a| a.starts_with("--start")));
    }

    #[test]
    fn standalone_args_drop_wid_and_gpu_fallback_vo() {
        let args = sample_args(LaunchMode::StandaloneGpuNext);
        assert!(!args.iter().any(|a| a.starts_with("--wid")));
        assert!(args.contains(&"--vo=gpu-next".to_string()));
        assert!(args.contains(&"--osc=yes".to_string()));
        // 独立窗口不加 keepaspect-window=no，窗口跟随视频比例
        assert!(!args.iter().any(|a| a.starts_with("--keepaspect-window")));
        let args = sample_args(LaunchMode::StandaloneGpu);
        assert!(!args.iter().any(|a| a.starts_with("--wid")));
        assert!(args.contains(&"--vo=gpu".to_string()));
        assert!(!args.iter().any(|a| a.starts_with("--keepaspect-window")));
    }

    #[test]
    fn mouse_pos_parse_and_gate() {
        // mpv 0.40 IPC 实测格式
        assert_eq!(
            parse_mouse_pos(&json!({"x": 100, "y": 80, "hover": false})),
            Some((100.0, 80.0, false))
        );
        assert_eq!(
            parse_mouse_pos(&json!({"x": 1.5, "y": 2.5, "hover": true})),
            Some((1.5, 2.5, true))
        );
        assert_eq!(parse_mouse_pos(&Value::Null), None);
        assert_eq!(parse_mouse_pos(&json!({"x": "a", "y": 1})), None);

        let mut gate = MousePosGate::default();
        // 首次采样只建基线（observe 后 mpv 先推当前值，不能误唤）
        assert!(!gate.should_emit(0.0, 0.0, 0));
        // 移动 >=2px 且过节流窗 -> 发
        assert!(gate.should_emit(100.0, 80.0, 300));
        // 200ms 内再动 -> 节流挡住，且不更新基线
        assert!(!gate.should_emit(300.0, 200.0, 400));
        // 过窗后同坐标仍相对基线移动 -> 发
        assert!(gate.should_emit(300.0, 200.0, 550));
        // 微动 <2px 不发；慢漂移累积到 >=2px 发
        assert!(!gate.should_emit(301.0, 200.0, 900));
        assert!(gate.should_emit(302.0, 200.0, 1100));
        // 静止重复上报不发
        assert!(!gate.should_emit(302.0, 200.0, 2000));
    }

    #[test]
    fn rect_changed_only_on_real_change() {
        let rect = VideoRect { x: 0.0, y: 64.0, width: 1280.0, height: 656.0 };
        // 首次上报算变化（要记日志）
        assert!(rect_changed(None, 1.0, rect, 1.0));
        // 同值重复上报不算（防刷屏）
        assert!(!rect_changed(Some(rect), 1.25, rect, 1.25));
        // 亚像素抖动不算
        let jitter = VideoRect { y: 64.3, ..rect };
        assert!(!rect_changed(Some(rect), 1.0, jitter, 1.0));
        // y 实质移动（视频被推上去类问题）算
        let moved = VideoRect { y: 0.0, ..rect };
        assert!(rect_changed(Some(rect), 1.0, moved, 1.0));
        // scale 变化（拖到不同 DPI 显示器）算
        assert!(rect_changed(Some(rect), 1.0, rect, 1.5));
    }

    #[test]
    fn physical_rect_three_dpi_scales() {
        // 播放页典型 rect：顶部 64 CSS px 控件区下方的视频区
        let rect = VideoRect { x: 0.0, y: 64.0, width: 1280.0, height: 656.0 };
        // 100%（DPI 96）
        assert_eq!(physical_rect(rect, 1.0), (0, 64, 1280, 656));
        // 125%（DPI 120）
        assert_eq!(physical_rect(rect, 1.25), (0, 80, 1600, 820));
        // 150%（DPI 144，真机 Intel UHD 实测档位）
        assert_eq!(physical_rect(rect, 1.5), (0, 96, 1920, 984));
        // 分数坐标四舍五入；宽高至少 1px；非法 scale 按 1
        let frac = VideoRect { x: 10.4, y: 10.6, width: 0.2, height: 100.0 };
        assert_eq!(physical_rect(frac, 1.0), (10, 11, 1, 100));
        assert_eq!(physical_rect(rect, 0.0), (0, 64, 1280, 656));
        assert_eq!(physical_rect(rect, f64::NAN), (0, 64, 1280, 656));
    }

    #[test]
    fn resolve_scale_dpi_fallback() {
        // reported 低报（150% 屏报 1.0）-> 信 DPI，修视频被推上去
        assert_eq!(resolve_scale(1.0, Some(1.5)), 1.5);
        // 两者一致
        assert_eq!(resolve_scale(1.5, Some(1.5)), 1.5);
        // reported 更高不被 DPI 查询滞后拉低
        assert_eq!(resolve_scale(2.0, Some(1.5)), 2.0);
        // 无 DPI 校验（非 Windows/查不到）信 reported
        assert_eq!(resolve_scale(1.25, None), 1.25);
        // reported 非法靠 DPI 兜底；都非法回 1
        assert_eq!(resolve_scale(0.0, Some(1.25)), 1.25);
        assert_eq!(resolve_scale(f64::NAN, Some(1.5)), 1.5);
        assert_eq!(resolve_scale(0.0, None), 1.0);
    }

    #[test]
    fn mpv_status_line_filter() {
        // 真机 yiemby.log 实测状态行
        assert!(is_mpv_status_line(
            "AV: 00:46:23 / 01:29:50 (52%) A-V:  0.000 Cache: 829s/910MB"
        ));
        assert!(is_mpv_status_line("AV: 00:01:00 / 00:24:00 (4%) (Paused)"));
        assert!(is_mpv_status_line("Cache: 0.7s/1MB"));
        assert!(is_mpv_status_line("A-V: -0.000"));
        assert!(is_mpv_status_line("  AV: 00:00:01 / 00:24:00"));
        // 错误/信息行保留
        assert!(!is_mpv_status_line("[curl] HTTP error 404"));
        assert!(!is_mpv_status_line("Failed to open https://x/stream.mkv."));
        assert!(!is_mpv_status_line("[ffmpeg] HTTP/1.1 403 Forbidden"));
        assert!(!is_mpv_status_line("AV sync error: something"));
        assert!(!is_mpv_status_line(""));
    }

    #[test]
    fn nonneg_f64_cache_props() {
        assert_eq!(nonneg_f64(&json!(1234567.0)), 1234567.0);
        assert_eq!(nonneg_f64(&json!(42)), 42.0);
        // mpv property unavailable 给 null -> 0，不保留旧速率
        assert_eq!(nonneg_f64(&Value::Null), 0.0);
        assert_eq!(nonneg_f64(&json!(-5.0)), 0.0);
        assert_eq!(nonneg_f64(&json!("fast")), 0.0);
    }

    #[test]
    fn loadfile_command_start_option() {
        let c = loadfile_command("https://x/stream.mkv", 2783.0);
        assert_eq!(c[0], "loadfile");
        assert_eq!(c[4], "start=2783.000");
        let c = loadfile_command("https://x/stream.mkv", 0.0);
        assert_eq!(c.as_array().unwrap().len(), 3);
    }

    #[test]
    fn args_log_redacts_api_key() {
        let line = format_args_for_log(&sample_args(LaunchMode::EmbeddedGpuNext));
        assert!(!line.contains("SECRET"), "{line}");
        assert!(!line.contains("api_key"));
        assert!(line.contains("--wid=12345"));
    }

    #[test]
    fn filter_shader_paths_drops_missing() {
        let arg = r"C:\shaders\a.glsl;C:\shaders\missing.glsl;C:\shaders\b.glsl";
        let kept = filter_shader_paths(arg, ';', |p| !p.contains("missing"));
        assert_eq!(kept, r"C:\shaders\a.glsl;C:\shaders\b.glsl");
        assert_eq!(filter_shader_paths("", ';', |_| true), "");
        assert_eq!(filter_shader_paths(r"C:\x.glsl", ';', |_| false), "");
    }
    #[test]
    fn http_error_code_from_mpv_stderr() {
        // 真机实测形态
        assert_eq!(http_error_code("[curl] HTTP error 404"), Some(404));
        assert_eq!(http_error_code("HTTP error 403 Forbidden"), Some(403));
        assert_eq!(http_error_code("Server returned 404 Not Found"), Some(404));
        assert_eq!(http_error_code("[ffmpeg] HTTP/1.1 403 Forbidden"), Some(403));
        // 非 HTTP 语境不误报：URL 路径带 404、普通错误
        assert_eq!(
            http_error_code("Failed to open https://x.example.com/404/movie.mkv."),
            None
        );
        assert_eq!(http_error_code("loading failed"), None);
        assert_eq!(http_error_code("HTTP error 500"), None);
        assert_eq!(http_error_code(""), None);
    }

    #[test]
    fn friendly_ipc_error_never_raw_232() {
        // 0.6.24 真机裸报形态
        assert_eq!(
            friendly_ipc_error("向 mpv 发送命令失败: 管道正在被关闭。 (os error 232)"),
            "播放器连接已断开，请重试播放"
        );
        assert_eq!(friendly_ipc_error("Broken pipe (os error 32)"), "播放器连接已断开，请重试播放");
        assert_eq!(friendly_ipc_error("os error 109"), "播放器连接已断开，请重试播放");
        assert_eq!(friendly_ipc_error("something else"), "播放器命令发送失败，请重试");
        assert!(!friendly_ipc_error("os error 232").contains("232"));
    }

    #[test]
    fn ipc_command_name_only_first_element() {
        assert_eq!(ipc_command_name(&json!(["loadfile", "https://x/?api_key=SECRET"])), "loadfile");
        assert_eq!(ipc_command_name(&json!(["set_property", "pause", true])), "set_property");
        assert_eq!(ipc_command_name(&json!([])), "?");
    }

    #[test]
    fn next_candidate_only_on_403_404_and_bounded() {
        assert_eq!(next_candidate_index(Some(404), 0, 3), Some(1));
        assert_eq!(next_candidate_index(Some(403), 1, 3), Some(2));
        // 全部试完不再重试
        assert_eq!(next_candidate_index(Some(404), 2, 3), None);
        assert_eq!(next_candidate_index(Some(404), 0, 1), None);
        // 非 403/404 不换形态
        assert_eq!(next_candidate_index(Some(500), 0, 3), None);
        assert_eq!(next_candidate_index(None, 0, 3), None);
    }

    #[test]
    fn texture_hwdec_mapping() {
        assert_eq!(hwdec_mpv_value("auto"), "auto-safe");
        assert_eq!(hwdec_mpv_value("d3d11-copy"), "d3d11va-copy");
        assert_eq!(hwdec_mpv_value("d3d11"), "d3d11va");
        assert_eq!(hwdec_mpv_value("no"), "no");
        assert_eq!(hwdec_mpv_value("bogus"), "auto-safe");
    }

    #[test]
    fn texture_send_command_queues_actions() {
        // 纹理模式 send_command 入队不走 IPC；drain 后清空
        let st = crate::state::AppState {
            config: std::sync::Arc::new(std::sync::Mutex::new(crate::config::Config::default())),
            config_path: PathBuf::from("/tmp/x/config.json"),
            config_dir: PathBuf::from("/tmp/x"),
            cache_dir: PathBuf::from("/tmp/x/cache"),
            resource_dir: None,
            player: std::sync::Arc::new(std::sync::Mutex::new(crate::state::PlayerShared::default())),
            next_cache: std::sync::Arc::new(std::sync::Mutex::new(None)),
            suppress_close_until: std::sync::Arc::new(std::sync::Mutex::new(None)),
            closing: std::sync::Arc::new(std::sync::Mutex::new(false)),
            user_close_requested: std::sync::Arc::new(std::sync::Mutex::new(false)),
        };
        {
            let mut player = st.player.lock().unwrap();
            player.engine = "texture".to_string();
            player.session = Some(crate::state::SessionInfo {
                generation: 7, item_id: "1".into(), title: "t".into(),
                server: crate::config::StoredServer {
                    id: "s1".into(), name: "test".into(),
                    address: "http://127.0.0.1:8096/emby".into(),
                    username: "u".into(), user_id: "uid".into(),
                    token: "tok".into(), server_name: None, custom_name: None,
                },
                media_source_id: None, play_session_id: None,
                play_method: "DirectPlay".into(), duration_sec: 100.0,
                is_episode: false, tmdb_id: None, season_number: None,
                episode_number: None, stopped_reported: false,
                intentional_stop: false, engine: "texture".into(),
            });
        }
        set_property(&st, "pause", json!(true)).unwrap();
        send_command(&st, json!(["seek", 42.0, "absolute"])).unwrap();
        let actions = drain_texture_actions(&st);
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0][0], "set_property");
        assert_eq!(actions[1][0], "seek");
        assert!(drain_texture_actions(&st).is_empty());
        // 控制直达对账抑制：主进程已执行，动作不再入队防双执行；
        // guard 释放后恢复入队（线程池复用不漏抑制）
        {
            let _guard = suppress_texture_actions_guard();
            set_property(&st, "pause", json!(false)).unwrap();
            send_command(&st, json!(["seek", 10.0, "absolute"])).unwrap();
            assert!(drain_texture_actions(&st).is_empty());
        }
        set_property(&st, "volume", json!(80)).unwrap();
        assert_eq!(drain_texture_actions(&st).len(), 1);
    }
}
