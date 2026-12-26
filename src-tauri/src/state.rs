//! 全局状态。所有字段都是 Arc / 可克隆句柄，方便 mpv IPC 读线程、
//! 进度上报线程、下一集预取线程共享同一份状态。

use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::config::{Config, StoredServer};
use crate::emby::StreamCandidate;
use crate::playstate::PlayMachine;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Mutex<Config>>,
    pub config_path: PathBuf,
    /// app 数据目录（config.json / yiemby.log / mpv.log 所在）
    #[cfg_attr(not(windows), allow(dead_code))]
    pub config_dir: PathBuf,
    pub cache_dir: PathBuf,
    /// Tauri resource 目录（打包后含 mpv/ 与 shaders/）；开发期可能为空
    pub resource_dir: Option<PathBuf>,
    pub player: Arc<Mutex<PlayerShared>>,
    /// 下一集 PlaybackInfo 预取缓存（简单实现：只缓存最近一集）
    pub next_cache: Arc<Mutex<Option<CachedPlayback>>>,
    /// mpv --wid 嵌入退出时会向父窗口发 WM_CLOSE（0.5.1 真机 bug：
    /// 关播放页整应用退出）。手动停播/自然结束时把此时间设为 now+2s，
    /// 窗口 CloseRequested 落在此窗口内且非用户真关窗时拦截。
    pub suppress_close_until: Arc<Mutex<Option<std::time::Instant>>>,
    /// 用户真点了窗口关闭（CloseRequested 已放行）：此后 mpv 的
    /// WM_CLOSE 不再拦截，避免把真关窗吞掉。
    pub closing: Arc<Mutex<bool>>,
    /// 用户经自绘关闭按钮显式请求关窗（request_close 命令置位，0.5.6）。
    /// 播放中收到 CloseRequested 且此标志未置位 = mpv 异常退出发的
    /// WM_CLOSE（或 Alt+F4），一律拦截回收会话，绝不整应用闪退。
    pub user_close_requested: Arc<Mutex<bool>>,
}

impl AppState {
    /// 日志目录（0.6.4 数据目录整理）：config 根只留 config.json，
    /// yiemby.log/mpv.log 在 logs/；缓存另在 cache_dir（LOCALAPPDATA）。
    pub fn logs_dir(&self) -> PathBuf { self.config_dir.join("logs") }

    pub fn save_config(&self) {
        let cfg = self.config.lock().unwrap();
        if let Err(e) = cfg.save(&self.config_path) {
            eprintln!("[config] 保存失败: {e}");
        }
    }

    pub fn active_server(&self) -> Result<StoredServer, String> {
        self.config
            .lock()
            .unwrap()
            .active_server()
            .ok_or_else(|| "尚未添加或选择服务器，请先添加 Emby 服务器".to_string())
    }

    pub fn device_id(&self) -> String {
        self.config.lock().unwrap().device_id.clone()
    }
}

/// 前端上报的视频区域（CSS px，相对 WebView 客户区左上角）
#[derive(Debug, Clone, Copy)]
pub struct VideoRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 一次播放会话的上下文（进度上报 / DuckLog / 结束处理共用）
#[derive(Debug, Clone)]
pub struct SessionInfo {
    pub generation: u64,
    pub item_id: String,
    pub title: String,
    /// 播放当时所用服务器的快照（中途切换服务器也不影响上报）
    pub server: StoredServer,
    pub media_source_id: Option<String>,
    pub play_session_id: Option<String>,
    /// "DirectPlay" | "DirectStream" | "Transcode"
    pub play_method: String,
    pub duration_sec: f64,
    pub is_episode: bool,
    /// movie 为影片 tmdb id；episode 为剧集（show）的 tmdb id
    pub tmdb_id: Option<i64>,
    pub season_number: Option<i64>,
    pub episode_number: Option<i64>,
    /// 已上报 Stopped，避免自然结束与手动停止重复上报
    pub stopped_reported: bool,
    /// 主动停播（返回/换集/关窗）：mpv 退出属正常流程，读线程不报 player-error
    pub intentional_stop: bool,
    /// "texture" | "wid"（0.7.0-beta.1）
    pub engine: String,
}

/// 纹理会话快照：纹理初始化失败回退 wid 时重建 PlayRequest 用
/// （候选链含 api_key URL，只在 Rust/主进程内流转，绝不进渲染层/日志）。
#[derive(Debug, Clone)]
pub struct TextureReqSnapshot {
    pub candidates: Vec<StreamCandidate>,
    pub title: String,
    pub cache_mb: i64,
    pub glsl_shaders_arg: String,
    pub anime4k_mode: String,
    pub video_width: i64,
    pub vo_override: Option<String>,
    pub hwdec_override: Option<String>,
}

/// player-state 事件载荷（契约形状）
#[derive(Debug, Clone, Serialize)]
pub struct PlayerStateEvent {
    pub position_sec: f64,
    pub duration_sec: f64,
    pub paused: bool,
    pub volume: f64,
    pub speed: f64,
    pub audio_track: i64,
    pub subtitle_track: i64,
    pub buffering: bool,
    /// mpv file-loaded 已到达（0.5.1：前端据此排队加载期操作）
    pub loaded: bool,
    /// 首帧已渲染（mpv playback-restart；黑屏看门狗据此换 vo/hwdec 重试）
    pub first_frame: bool,
    /// 实时下载速率（字节/秒，mpv cache-speed；0.4.0，前端自行格式化 MB/s）
    pub cache_speed_bps: f64,
    /// 已缓冲时长（秒，mpv demuxer-cache-duration；0.4.0）
    pub buffer_sec: f64,
    /// 副字幕轨（-1=关；前端一直读这个字段，0.6.6 前真实快照缺失）
    pub secondary_subtitle_track: i64,
    /// 状态机相位（0.6.6 Batch1）：idle/loading/playing/paused/
    /// buffering/seeking/ended/stopping/error，前端只读快照
    pub phase: String,
    /// 快照序号（同 generation 内单调递增，前端丢弃旧快照）
    pub seq: u64,
    /// 播放代次（换集/重播自增）
    pub generation: u64,
    pub eof: bool,
    pub seeking: bool,
    /// 本次续播起始位置（回同步基准）
    pub start_sec: f64,
}

impl Default for PlayerStateEvent {
    fn default() -> Self {
        Self {
            position_sec: 0.0,
            duration_sec: 0.0,
            paused: false,
            volume: 100.0,
            speed: 1.0,
            audio_track: -1,
            subtitle_track: -1,
            buffering: false,
            loaded: false,
            first_frame: false,
            cache_speed_bps: 0.0,
            buffer_sec: 0.0,
            secondary_subtitle_track: -1,
            phase: "idle".to_string(),
            seq: 0,
            generation: 0,
            eof: false,
            seeking: false,
            start_sec: 0.0,
        }
    }
}

pub struct PlayerShared {
    pub session: Option<SessionInfo>,
    pub state: PlayerStateEvent,
    /// mpv JSON IPC 写队列发送端（0.6.24）：命令只入队，专职写线程
    /// 串行写命名管道。调用方/读线程永不阻塞在管道写上——真机日志
    /// resume 写阻塞持锁，后续 pause/seek 全排队、mpv 收不到任何
    /// 命令，停播关管道后排队命令集体报 os error 232 裸错。
    pub ipc_writer: Option<std::sync::mpsc::SyncSender<String>>,
    /// IPC 写线程已报错（管道断开）：后续命令立即中文报错，不再排队
    pub ipc_dead: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub child: Option<std::process::Child>,
    /// mpv 的 Job Object 句柄（KILL_ON_JOB_CLOSE，0.5.6）：app 崩溃/
    /// 被杀时 OS 关闭句柄，连带杀掉 mpv 与其 thumbfast 子进程，不留孤儿。
    pub job_handle: Option<isize>,
    /// mpv 子窗口 HWND（以 isize 存，避免跨平台类型问题）；仅 Windows 有值
    pub mpv_hwnd: Option<isize>,
    /// 主窗口 HWND（mpv --wid 的父窗口）；仅 Windows 有值
    pub main_hwnd: Option<isize>,
    pub last_rect: Option<VideoRect>,
    /// 最近一次 set_video_rect 时的窗口 scale factor（CSS px -> 物理 px）
    pub last_scale: f64,
    /// 每次 play 自增，旧线程靠它判断自己是否已过期
    pub generation: u64,
    /// 当前 Anime4K 档位（"off"|"fast"|"hq"），热切换与日志用
    pub anime4k_mode: String,
    /// 当前源视频宽度（Anime4K 分辨率适配与热切换重算链用）
    pub video_width: i64,
    /// mpv 是否降级为独立窗口播放（嵌入失败时）：true 时不做子窗口定位，
    /// set_video_rect 直接跳过，避免把独立窗口拽到主窗口坐标上。
    pub standalone: bool,
    /// 播放 URL 候选链（0.2.3）：DirectStreamUrl > TranscodingUrl >
    /// Path > 自拼。当前形态打开失败（stderr HTTP 404/403）时按序换下一种。
    pub stream_candidates: Vec<StreamCandidate>,
    /// 当前正在试的候选下标（只增不减，保证不重复、不无限重试）
    pub stream_candidate_index: usize,
    /// 本次播放的起始位置秒（换形态重试时保持 start）
    pub stream_start_sec: f64,
    /// 最近一次 mpv stderr 里的 HTTP 404/403：(generation, 状态码, 时刻)。
    /// end-file error 时靠它决定是否换候选形态；消费后即清。
    pub last_http_error: Option<(u64, u16, std::time::Instant)>,
    /// 弹幕 ASS 轨（0.6.2）：前端注入后置 true，track-list 到达时
    /// 把 yiemby-danmu 外挂轨设为 secondary-sid；关弹幕置 false 并摘轨。
    pub danmu_wanted: bool,
    pub danmu_track_id: Option<i64>,
    /// 用户选的副字幕轨（-1=关，0.6.17）：mpv secondary-sid 只有一个
    /// 槽位，弹幕与双字幕副轨共用。弹幕开着时它占槽，副字幕选择先
    /// 记在这里不下发，关弹幕时自动恢复——不再谁后下发谁赢互相冲掉。
    pub desired_secondary: i64,
    /// 弹幕/副字幕仲裁串行锁（DS P2）：player_cmd 每命令一线程，
    /// 快速开关弹幕时 danmu_ass/danmu_clear/secondary 选择对
    /// secondary-sid 的写必须串行，否则最终显示轨与状态不一致。
    /// 注意：只在不持有 player 锁时获取，避免锁序死锁。
    pub danmu_lock: std::sync::Arc<std::sync::Mutex<()>>,
    /// 播放状态机（0.6.6 Batch1 单一事实源）：state 快照的
    /// phase/pos/paused/buffering/loaded 等字段由此同步
    pub machine: PlayMachine,
    /// 播放取消代次（0.6.21）：每次 stop_current 自增。play 在途
    /// （拉详情/PlaybackInfo/启动 mpv 期间）用户点关闭时会话可能
    /// 还没建，stop 看不到会话直接返回，在途 play 随后把 mpv 子窗
    /// 建到详情页上成黑层残留。play 捕获代次、各阶段核对，
    /// 变了就中止且不建窗/立即销毁。
    pub play_epoch: u64,
    /// 是否接受 set_video_rect（0.6.21）：停播后迟到 rect 不得
    /// 复活子窗（旧守卫只看 session.intentional_stop，会话已清时
    /// 漏放，还会 find_mpv_child 把残留子窗重新 show）。
    pub rect_accepting: bool,
    /// 当前引擎 "texture"|"wid"（无会话时为上次值，默认 wid 兼容旧路径）
    pub engine: String,
    /// 纹理模式待主进程执行的 mpv 动作队列（命令数组 JSON）：
    /// player_cmd/texture_event 返回时 drain 给主进程，渲染层看不到。
    pub pending_texture_actions: Vec<serde_json::Value>,
    /// 控制直达对账序号（0.7.4-beta.1）：主进程单调递增，sidecar
    /// 按 seq 去重防重放；seek 合并造成的序号空缺允许（只判 <=）。
    pub last_direct_seq: u64,
    pub texture_req: Option<TextureReqSnapshot>,
    pub last_texture_emit: Option<std::time::Instant>,
}

impl PlayerShared {
    /// 停播取消（0.6.21 纯逻辑）：自增代次、停收 rect、清 rect。
    pub fn cancel_play(&mut self) {
        self.play_epoch = self.play_epoch.wrapping_add(1);
        self.rect_accepting = false;
        self.last_rect = None;
    }
    /// 新 play 捕获代次并重新接受 rect。
    pub fn begin_play_epoch(&mut self) -> u64 {
        self.rect_accepting = true;
        self.play_epoch
    }
    pub fn play_cancelled(&self, epoch: u64) -> bool {
        self.play_epoch != epoch
    }
    /// 把状态机事实同步进对外快照（音量/速率/轨道/速率徽标等
    /// 非状态机字段保留原值）。每次 apply 后调用。
    pub fn sync_snapshot(&mut self) {
        let m = &self.machine;
        self.state.position_sec = m.position_sec;
        self.state.duration_sec = m.duration_sec;
        self.state.paused = m.paused;
        self.state.buffering = m.buffering;
        self.state.loaded = m.loaded;
        self.state.first_frame = m.first_frame;
        self.state.phase = m.phase.as_str().to_string();
        self.state.seq = m.seq;
        self.state.generation = m.generation;
        self.state.eof = m.eof;
        self.state.seeking = m.seeking;
        self.state.start_sec = m.start_sec;
    }
}

impl Default for PlayerShared {
    fn default() -> Self {
        Self {
            session: None,
            state: PlayerStateEvent::default(),
            ipc_writer: None,
            ipc_dead: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            child: None,
            job_handle: None,
            mpv_hwnd: None,
            main_hwnd: None,
            last_rect: None,
            last_scale: 1.0,
            generation: 0,
            anime4k_mode: "off".to_string(),
            video_width: 0,
            standalone: false,
            stream_candidates: Vec::new(),
            stream_candidate_index: 0,
            danmu_wanted: false,
            danmu_track_id: None,
            desired_secondary: -1,
            danmu_lock: std::sync::Arc::new(std::sync::Mutex::new(())),
            stream_start_sec: 0.0,
            last_http_error: None,
            machine: PlayMachine::default(),
            play_epoch: 0,
            rect_accepting: true,
            engine: "wid".to_string(),
            pending_texture_actions: Vec::new(),
            last_direct_seq: 0,
            texture_req: None,
            last_texture_emit: None,
        }
    }
}

/// 下一集预取缓存：PlaybackInfo 原始响应 + 抓取时间。
/// 注意 PlaySessionId 可能有时效，缓存超过 10 分钟不用（见 commands::play）。
pub struct CachedPlayback {
    pub item_id: String,
    pub playback_info: serde_json::Value,
    pub fetched_at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_play_invalidates_inflight_epoch_and_rect() {
        let mut p = PlayerShared::default();
        let epoch = p.begin_play_epoch();
        assert!(!p.play_cancelled(epoch));
        assert!(p.rect_accepting);
        // 加载期关闭：会话未建也必须让在途 play 失效、rect 停收
        p.cancel_play();
        assert!(p.play_cancelled(epoch));
        assert!(!p.rect_accepting);
        assert!(p.last_rect.is_none());
        // 下一次 play 捕获新代次，不被上一次取消误伤
        let epoch2 = p.begin_play_epoch();
        assert!(!p.play_cancelled(epoch2));
        assert!(p.rect_accepting);
    }
}
