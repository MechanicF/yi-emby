//! 播放状态机（0.6.6 Batch1，借 jellyfin-mpv-shim 的状态表思路，
//! Rust 重写、不抄代码）：sidecar 内维护 mpv 状态的单一事实源。
//!
//! - 所有 mpv property-change / 事件 / 前端命令意图先过状态机，
//!   前端只读快照（player-state，带 generation+seq 防旧事件覆盖）。
//! - 转换顺序集中在此：loading 期 pause/seek 记意图、loaded 后落地；
//!   seek 有 seeking 相位、playback-restart/到位/超时才退出；
//!   EOF/停止/错误是终态，终态后忽略 pause/seek/position 噪声。
//! - 进度上报节流集中在此：暂停/seek 触发上报（最小间隔 3s，
//!   被节流的不丢、到期补报 trailing），周期 15s，暂停且位置
//!   未变不重复上报。旧实现节流直接丢弃，服务器 paused 标志
//!   会长期停在旧值（回同步痛点之一）。
//! - 续播回同步：loaded 后首个 position 与 start 偏差 >2s 且
//!   用户没 seek 过、只纠一次（loadfile start 偶发被流忽略时）。
//! 纯逻辑、无 IO，时间以 now_ms 注入，全部可单测。

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Loading,
    Playing,
    Paused,
    Buffering,
    Seeking,
    Ended,
    Stopping,
    Error,
}

impl Phase {
    pub fn as_str(&self) -> &'static str {
        match self {
            Phase::Idle => "idle",
            Phase::Loading => "loading",
            Phase::Playing => "playing",
            Phase::Paused => "paused",
            Phase::Buffering => "buffering",
            Phase::Seeking => "seeking",
            Phase::Ended => "ended",
            Phase::Stopping => "stopping",
            Phase::Error => "error",
        }
    }
    pub fn is_terminal(&self) -> bool {
        matches!(self, Phase::Ended | Phase::Stopping | Phase::Error | Phase::Idle)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// 新会话开始（generation 已由调用方自增）
    Start { start_sec: f64, duration_sec: f64 },
    FileLoaded,
    FirstFrame,
    /// mpv pause 属性变化（命令与 input.conf 按键都汇到这里）
    PauseChanged(bool),
    /// 前端/mpv 意图：显式设暂停（toggle 在调用方按 desired 展开）
    PauseIntent(bool),
    BufferingChanged(bool),
    Position(f64),
    Duration(f64),
    /// seek 意图（绝对目标秒，已由调用方换算）
    SeekIntent(f64),
    /// 换候选形态重试：回 Loading，保持位置
    CandidateRetry { resume_sec: f64 },
    Eof,
    EndError,
    StopRequested,
}

/// 状态机给调用方的落地动作（IO 在 mpv.rs/commands.rs 做）
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    None,
    /// loaded 后落地 loading 期排队的 seek
    SeekTo(f64),
    /// loaded 后落地 loading 期排队的 pause 意图
    SetPause(bool),
    /// 续播位置纠偏（只一次）
    ResyncSeek(f64),
    /// loading 期 seek+pause 意图同时排队：seek 后再设暂停（DS P2）
    SeekThenPause(f64, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// 相位真变化才有（结构化日志据此打）
    pub transition: Option<(Phase, Phase, &'static str)>,
    /// 是否值得立即发快照（重要变化不等 250ms 节流）
    pub important: bool,
    pub action: Action,
    /// 本事件是否触发一次进度上报请求（仍过节流决策）
    pub want_report: bool,
    /// 事件被守卫拒绝（旧 generation/终态噪声），调用方只记日志
    pub rejected: bool,
}

impl Outcome {
    fn rejected() -> Self {
        Self { transition: None, important: false, action: Action::None, want_report: false, rejected: true }
    }
}

pub const REPORT_MIN_INTERVAL_MS: u64 = 3_000;
pub const REPORT_PERIOD_MS: u64 = 15_000;
pub const SEEK_TIMEOUT_MS: u64 = 5_000;
pub const RESYNC_TOLERANCE_SEC: f64 = 2.0;

#[derive(Debug, Clone)]
pub struct PlayMachine {
    pub phase: Phase,
    pub generation: u64,
    pub seq: u64,
    pub position_sec: f64,
    pub duration_sec: f64,
    pub paused: bool,
    pub buffering: bool,
    pub loaded: bool,
    pub first_frame: bool,
    pub eof: bool,
    pub seeking: bool,
    pub start_sec: f64,
    /// 最近一次 pause 意图（toggle 按它展开，防快照未回时连点翻错）
    desired_paused: Option<bool>,
    pending_seek: Option<f64>,
    pub seek_target: Option<f64>,
    seek_since_ms: u64,
    user_seeked: bool,
    resync_done: bool,
    loaded_position_seen: bool,
    last_report_ms: Option<u64>,
    last_report_pos: f64,
    last_report_paused: bool,
    pending_report: bool,
    paused_skip_count: u32,
}

impl Default for PlayMachine {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            generation: 0,
            seq: 0,
            position_sec: 0.0,
            duration_sec: 0.0,
            paused: false,
            buffering: false,
            loaded: false,
            first_frame: false,
            eof: false,
            seeking: false,
            start_sec: 0.0,
            desired_paused: None,
            pending_seek: None,
            seek_target: None,
            seek_since_ms: 0,
            user_seeked: false,
            resync_done: false,
            loaded_position_seen: false,
            last_report_ms: None,
            last_report_pos: 0.0,
            last_report_paused: false,
            pending_report: false,
            paused_skip_count: 0,
        }
    }
}

impl PlayMachine {
    fn recompute(&mut self) {
        if self.phase.is_terminal() {
            return;
        }
        self.phase = if !self.loaded {
            Phase::Loading
        } else if self.seeking {
            Phase::Seeking
        } else if self.buffering && !self.paused {
            Phase::Buffering
        } else if self.paused {
            Phase::Paused
        } else {
            Phase::Playing
        };
    }

    /// 应用一个事件。generation 与当前会话不符一律拒绝（Start 除外，
    /// 它就是来换代的）。返回 Outcome 供调用方发快照/打日志/落地。
    pub fn apply(&mut self, generation: u64, ev: Event, now_ms: u64) -> Outcome {
        let from = self.phase;
        let mut important = false;
        let mut action = Action::None;
        let mut want_report = false;
        let reason: &'static str = match ev {
            Event::Start { start_sec, duration_sec } => {
                let seq = self.seq;
                *self = PlayMachine {
                    generation,
                    seq,
                    phase: Phase::Loading,
                    position_sec: start_sec.max(0.0),
                    duration_sec: duration_sec.max(0.0),
                    start_sec: start_sec.max(0.0),
                    ..PlayMachine::default()
                };
                important = true;
                "start"
            }
            _ if generation != self.generation => return Outcome::rejected(),
            Event::FileLoaded => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                self.loaded = true;
                self.buffering = false;
                important = true;
                // loading 期排队的意图按 seek→pause 顺序落地
                if let Some(t) = self.pending_seek.take() {
                    self.seeking = true;
                    self.seek_target = Some(t);
                    self.seek_since_ms = now_ms;
                    action = match self.desired_paused {
                        Some(p) if p != self.paused => Action::SeekThenPause(t, p),
                        _ => Action::SeekTo(t),
                    };
                } else if let Some(p) = self.desired_paused {
                    if p != self.paused {
                        action = Action::SetPause(p);
                    }
                }
                self.recompute();
                "file-loaded"
            }
            Event::FirstFrame => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                let was_seeking = self.seeking;
                self.first_frame = true;
                // playback-restart 只可能在 file-loaded 后发生：file-loaded
                // 事件若丢失（纹理真机实证画面已出仍报加载），首帧即
                // 证明已加载，清 loading/buffering 防永久误报。
                self.loaded = true;
                self.buffering = false;
                important = true;
                if was_seeking {
                    // playback-restart = seek 后首帧，seek 完成
                    self.seeking = false;
                    self.seek_target = None;
                    important = true;
                }
                self.recompute();
                if was_seeking { "seek-done" } else { "first-frame" }
            }
            Event::PauseChanged(p) => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                let changed = self.paused != p;
                self.paused = p;
                self.desired_paused = Some(p);
                important = changed;
                want_report = changed && self.loaded;
                self.recompute();
                "pause-changed"
            }
            Event::PauseIntent(p) => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                self.desired_paused = Some(p);
                important = true;
                // loading 期只记意图，loaded 后由 FileLoaded 落地；
                // 已 loaded 时调用方直接发 mpv，等 PauseChanged 回来
                // 才改 paused 快照（单一事实源，不乐观翻转）。
                "pause-intent"
            }
            Event::BufferingChanged(b) => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                important = self.buffering != b;
                self.buffering = b;
                self.recompute();
                "buffering"
            }
            Event::Position(pos) => {
                if self.phase.is_terminal() || !pos.is_finite() || pos < 0.0 {
                    return Outcome::rejected();
                }
                // 进度推进即证明已加载（续播 seek 时 file-loaded 可迟到
                // 16s、帧先出）：清 loading/buffering 防永久误报。
                if pos > self.position_sec + 0.5 && !self.paused {
                    if !self.loaded { important = true; }
                    self.loaded = true;
                    self.buffering = false;
                    self.recompute();
                }
                self.position_sec = pos;
                if self.loaded && !self.loaded_position_seen {
                    self.loaded_position_seen = true;
                    // 续播回同步：首个真实位置偏离 start 太多且用户
                    // 没 seek、没排队 seek 时纠一次
                    if self.start_sec > 0.0 && !self.resync_done && !self.user_seeked
                        && self.pending_seek.is_none() && !self.seeking
                        && (pos - self.start_sec).abs() > RESYNC_TOLERANCE_SEC
                    {
                        self.resync_done = true;
                        self.seeking = true;
                        self.seek_target = Some(self.start_sec);
                        self.seek_since_ms = now_ms;
                        action = Action::ResyncSeek(self.start_sec);
                        important = true;
                        self.recompute();
                        self.seq += 1;
                        return Outcome {
                            transition: (from != self.phase).then_some((from, self.phase, "resync")),
                            important, action, want_report: false, rejected: false,
                        };
                    }
                }
                if self.seeking {
                    if let Some(t) = self.seek_target {
                        if (pos - t).abs() <= 1.5 {
                            self.seeking = false;
                            self.seek_target = None;
                            important = true;
                            self.recompute();
                        }
                    }
                }
                "position"
            }
            Event::Duration(d) => {
                if self.phase.is_terminal() || !d.is_finite() || d <= 0.0 {
                    return Outcome::rejected();
                }
                important = (self.duration_sec - d).abs() > 0.5;
                self.duration_sec = d;
                "duration"
            }
            Event::SeekIntent(target) => {
                if self.phase.is_terminal() || !target.is_finite() {
                    return Outcome::rejected();
                }
                let t = if self.duration_sec > 0.0 {
                    target.clamp(0.0, self.duration_sec)
                } else {
                    target.max(0.0)
                };
                self.user_seeked = true;
                important = true;
                // seek 上报只走 deferred/tick 带新位置，不立即报旧位置
                want_report = false;
                if !self.loaded {
                    // loading 期排队（只留最新），loaded 后落地
                    self.pending_seek = Some(t);
                    action = Action::None;
                } else if (self.position_sec - t).abs() <= 1.5 {
                    // 控制直达：seek 已先执行、位置事件可能先于对账
                    // 到达，位置已在目标就不再挂 seeking 相位等超时
                    // （暂停态 seek 后位置不变，无新 Position 事件清）。
                    self.seeking = false;
                    self.seek_target = None;
                    action = Action::SeekTo(t);
                    self.recompute();
                } else {
                    self.seeking = true;
                    self.seek_target = Some(t);
                    self.seek_since_ms = now_ms;
                    action = Action::SeekTo(t);
                    self.recompute();
                }
                "seek-intent"
            }
            Event::CandidateRetry { resume_sec } => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                self.loaded = false;
                self.first_frame = false;
                self.buffering = false;
                self.seeking = false;
                self.seek_target = None;
                self.loaded_position_seen = false;
                self.resync_done = false;
                self.position_sec = resume_sec.max(0.0);
                self.start_sec = resume_sec.max(0.0);
                important = true;
                self.recompute();
                "candidate-retry"
            }
            Event::Eof => {
                // Stopping/Error 后迟到 EOF 不得改相位（DS P2）
                if self.phase.is_terminal() { return Outcome::rejected(); }
                self.eof = true;
                self.seeking = false;
                self.buffering = false;
                if self.duration_sec > 0.0 {
                    self.position_sec = self.duration_sec;
                }
                self.phase = Phase::Ended;
                important = true;
                "eof"
            }
            Event::EndError => {
                if self.phase.is_terminal() { return Outcome::rejected(); }
                self.seeking = false;
                self.buffering = false;
                self.phase = Phase::Error;
                important = true;
                "end-error"
            }
            Event::StopRequested => {
                if matches!(self.phase, Phase::Stopping | Phase::Idle) {
                    return Outcome::rejected();
                }
                // 终态（Ended/Error）后 stop 是回收，不改相位
                if !self.phase.is_terminal() {
                    self.phase = Phase::Stopping;
                }
                self.seeking = false;
                self.buffering = false;
                important = true;
                "stop"
            }
        };
        self.seq += 1;
        Outcome {
            transition: (from != self.phase).then_some((from, self.phase, reason)),
            important,
            action,
            want_report,
            rejected: false,
        }
    }

    /// toggle 展开：按最近意图（而非可能滞后的快照）取反，并记意图。
    pub fn toggle_intent(&mut self, generation: u64, now_ms: u64) -> Option<bool> {
        if generation != self.generation || self.phase.is_terminal() {
            return None;
        }
        let target = !self.desired_paused.unwrap_or(self.paused);
        self.apply(generation, Event::PauseIntent(target), now_ms);
        Some(target)
    }

    /// 周期 tick：seek 超时退出 seeking；上报到期决策。
    /// 返回 true 表示现在该上报一次进度（调用方上报后 mark_reported）。
    pub fn tick(&mut self, now_ms: u64) -> bool {
        if self.seeking && now_ms.saturating_sub(self.seek_since_ms) >= SEEK_TIMEOUT_MS {
            self.seeking = false;
            self.seek_target = None;
            self.recompute();
            self.seq += 1;
        }
        if self.phase.is_terminal() || !self.loaded {
            return false;
        }
        match self.last_report_ms {
            None => true,
            Some(last) => {
                let elapsed = now_ms.saturating_sub(last);
                if self.pending_report && elapsed >= REPORT_MIN_INTERVAL_MS {
                    true
                } else if elapsed >= REPORT_PERIOD_MS {
                    // 暂停且位置/暂停标志都没变：不重复上报刷服务器；
                    // 但最多跳 3 个周期（60s 必报一次），上报 HTTP
                    // 失败时靠它自愈，不会永久停在旧状态
                    if self.paused && self.last_report_paused
                        && (self.position_sec - self.last_report_pos).abs() < 0.5
                    {
                        self.paused_skip_count += 1;
                        self.paused_skip_count >= 4
                    } else {
                        true
                    }
                } else {
                    false
                }
            }
        }
    }

    /// 事件触发的上报请求过节流：够间隔立即报，否则记 pending
    /// 由 tick 到期补报（trailing，不丢最后一次状态）。
    pub fn request_report(&mut self, now_ms: u64) -> bool {
        if self.phase.is_terminal() || !self.loaded {
            return false;
        }
        match self.last_report_ms {
            None => true,
            Some(last) if now_ms.saturating_sub(last) >= REPORT_MIN_INTERVAL_MS => true,
            Some(_) => {
                self.pending_report = true;
                false
            }
        }
    }

    /// 非状态机字段（音量/轨道等）变化时推进快照序号，
    /// 否则前端 seq 守卫会把这类重要快照当旧事件丢掉。
    pub fn bump_seq(&mut self) {
        self.seq += 1;
    }

    /// seek 后上报：位置马上要变，立即报会报旧位置；
    /// 只记 pending，由 tick 在最小间隔到期后带新位置补报。
    pub fn request_report_deferred(&mut self) {
        if !self.phase.is_terminal() && self.loaded {
            self.pending_report = true;
        }
    }

    pub fn mark_reported(&mut self, now_ms: u64) {
        self.paused_skip_count = 0;
        self.last_report_ms = Some(now_ms);
        self.last_report_pos = self.position_sec;
        self.last_report_paused = self.paused;
        self.pending_report = false;
    }

    /// 会话回收后回 Idle，保留 generation/seq 单调性防旧事件复活。
    pub fn reset_idle(&mut self) {
        let (generation, seq) = (self.generation, self.seq + 1);
        *self = PlayMachine { generation, seq, ..PlayMachine::default() };
    }

    /// 结构化转换日志一行（调用方 util::log）
    pub fn transition_log(&self, from: Phase, to: Phase, reason: &str) -> String {
        format!(
            "[state] gen={} seq={} {}->{} reason={} pos={:.1} dur={:.1} paused={} buffering={} loaded={}",
            self.generation, self.seq, from.as_str(), to.as_str(), reason,
            self.position_sec, self.duration_sec, self.paused, self.buffering, self.loaded
        )
    }
}

/// 单调毫秒时钟（进程内），状态机时间注入用。
pub fn now_ms() -> u64 {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn started() -> PlayMachine {
        let mut m = PlayMachine::default();
        m.apply(1, Event::Start { start_sec: 100.0, duration_sec: 1000.0 }, 0);
        m
    }
    fn loaded() -> PlayMachine {
        let mut m = started();
        m.apply(1, Event::FileLoaded, 10);
        m.apply(1, Event::Position(100.2), 20);
        m
    }

    #[test]
    fn first_frame_without_file_loaded_clears_loading() {
        let mut m = started();
        m.apply(1, Event::BufferingChanged(true), 5);
        let out = m.apply(1, Event::FirstFrame, 10);
        assert!(out.important);
        assert!(m.loaded && m.first_frame && !m.buffering);
        assert_eq!(m.phase, Phase::Playing);
    }

    #[test]
    fn advancing_position_without_file_loaded_clears_loading() {
        // 真机：续播 seek file-loaded 迟到 16s，进度先推进
        let mut m = started();
        m.apply(1, Event::BufferingChanged(true), 5);
        let out = m.apply(1, Event::Position(101.0), 10);
        assert!(out.important);
        assert!(m.loaded && !m.buffering);
        assert_eq!(m.phase, Phase::Playing);
    }

    #[test]
    fn lifecycle_loading_playing_paused_buffering() {
        let mut m = started();
        assert_eq!(m.phase, Phase::Loading);
        m.apply(1, Event::FileLoaded, 10);
        assert_eq!(m.phase, Phase::Playing);
        m.apply(1, Event::PauseChanged(true), 20);
        assert_eq!(m.phase, Phase::Paused);
        // 暂停中缓冲不抢相位，缓冲标志仍在快照里
        m.apply(1, Event::BufferingChanged(true), 30);
        assert_eq!(m.phase, Phase::Paused);
        assert!(m.buffering);
        m.apply(1, Event::PauseChanged(false), 40);
        assert_eq!(m.phase, Phase::Buffering);
        m.apply(1, Event::BufferingChanged(false), 50);
        assert_eq!(m.phase, Phase::Playing);
    }

    #[test]
    fn stale_generation_rejected() {
        let mut m = loaded();
        let out = m.apply(99, Event::PauseChanged(true), 100);
        assert!(out.rejected);
        assert!(!m.paused);
        // 新 Start 换代后旧代事件同样拒绝
        m.apply(2, Event::Start { start_sec: 0.0, duration_sec: 10.0 }, 200);
        assert!(m.apply(1, Event::Position(5.0), 300).rejected);
    }

    #[test]
    fn loading_pause_and_seek_queue_then_land() {
        let mut m = started();
        m.apply(1, Event::PauseIntent(true), 5);
        let out = m.apply(1, Event::SeekIntent(300.0), 6);
        assert_eq!(out.action, Action::None);
        assert_eq!(m.phase, Phase::Loading);
        let out = m.apply(1, Event::FileLoaded, 10);
        assert_eq!(out.action, Action::SeekThenPause(300.0, true));
        assert_eq!(m.phase, Phase::Seeking);
        // seek 完成（playback-restart）后相位回落
        m.apply(1, Event::FirstFrame, 20);
        assert_eq!(m.phase, Phase::Playing);
    }

    #[test]
    fn seek_clamps_and_completes_on_arrival_or_timeout() {
        let mut m = loaded();
        let out = m.apply(1, Event::SeekIntent(99999.0), 100);
        assert_eq!(out.action, Action::SeekTo(1000.0));
        assert_eq!(m.phase, Phase::Seeking);
        m.apply(1, Event::Position(999.0), 200);
        assert_eq!(m.phase, Phase::Playing);
        m.apply(1, Event::SeekIntent(10.0), 300);
        assert_eq!(m.phase, Phase::Seeking);
        m.tick(300 + SEEK_TIMEOUT_MS);
        assert_eq!(m.phase, Phase::Playing);
    }

    #[test]
    fn seek_intent_already_at_target_not_seeking() {
        // 控制直达对账迟到：位置已到目标，意图到达不挂 seeking
        let mut m = loaded();
        m.apply(1, Event::Position(300.0), 100);
        let out = m.apply(1, Event::SeekIntent(300.5), 110);
        assert_eq!(out.action, Action::SeekTo(300.5));
        assert_eq!(m.phase, Phase::Playing);
        assert!(!m.seeking);
    }

    #[test]
    fn toggle_uses_intent_not_stale_snapshot() {
        let mut m = loaded();
        // 快照 paused=false，连点两次 toggle（mpv 回报未到）应回到 false
        assert_eq!(m.toggle_intent(1, 100), Some(true));
        assert_eq!(m.toggle_intent(1, 110), Some(false));
        assert_eq!(m.toggle_intent(1, 120), Some(true));
        // mpv 回报确认后以事实为准
        m.apply(1, Event::PauseChanged(true), 130);
        assert_eq!(m.toggle_intent(1, 140), Some(false));
    }

    #[test]
    fn eof_terminal_ignores_noise() {
        let mut m = loaded();
        m.apply(1, Event::Eof, 100);
        assert_eq!(m.phase, Phase::Ended);
        assert_eq!(m.position_sec, 1000.0);
        assert!(m.apply(1, Event::PauseChanged(true), 110).rejected);
        assert!(m.apply(1, Event::SeekIntent(0.0), 120).rejected);
        assert!(m.apply(1, Event::Position(3.0), 130).rejected);
        // Ended 后 stop 是回收，不改相位
        m.apply(1, Event::StopRequested, 140);
        assert_eq!(m.phase, Phase::Ended);
    }

    #[test]
    fn stop_from_loading_and_playing() {
        let mut m = started();
        m.apply(1, Event::StopRequested, 10);
        assert_eq!(m.phase, Phase::Stopping);
        assert!(m.apply(1, Event::FileLoaded, 20).rejected);
        let mut m = loaded();
        m.apply(1, Event::StopRequested, 10);
        assert_eq!(m.phase, Phase::Stopping);
        assert_eq!(m.toggle_intent(1, 20), None);
    }

    #[test]
    fn report_throttle_trailing_not_dropped() {
        let mut m = loaded();
        assert!(m.request_report(1_000));
        m.mark_reported(1_000);
        // 3s 内连点暂停：请求被节流但记 pending
        assert!(!m.request_report(1_500));
        assert!(!m.tick(2_000));
        // 到期补报（旧实现这里直接丢，服务器状态停在旧值）
        assert!(m.tick(1_000 + REPORT_MIN_INTERVAL_MS));
        m.mark_reported(4_000);
        assert!(!m.tick(5_000));
    }

    #[test]
    fn report_periodic_and_paused_dedupe() {
        let mut m = loaded();
        m.mark_reported(0);
        assert!(!m.tick(REPORT_PERIOD_MS - 1));
        assert!(m.tick(REPORT_PERIOD_MS));
        // 暂停且位置未变：周期上报跳过
        m.apply(1, Event::PauseChanged(true), REPORT_PERIOD_MS);
        m.mark_reported(REPORT_PERIOD_MS);
        assert!(!m.tick(REPORT_PERIOD_MS * 2));
        // 暂停中 seek 到别处：位置变了，周期上报恢复
        m.apply(1, Event::Position(500.0), REPORT_PERIOD_MS * 2);
        assert!(m.tick(REPORT_PERIOD_MS * 2));
        // 暂停无变化最多跳 3 周期，第 4 周期必报（HTTP 失败自愈）
        m.mark_reported(REPORT_PERIOD_MS * 2);
        assert!(!m.tick(REPORT_PERIOD_MS * 3));
        assert!(!m.tick(REPORT_PERIOD_MS * 4));
        assert!(!m.tick(REPORT_PERIOD_MS * 5));
        assert!(m.tick(REPORT_PERIOD_MS * 6));
    }

    #[test]
    fn resync_once_when_resume_position_drifts() {
        let mut m = started(); // start=100
        m.apply(1, Event::FileLoaded, 10);
        let out = m.apply(1, Event::Position(0.5), 20); // 流忽略 start
        assert_eq!(out.action, Action::ResyncSeek(100.0));
        m.apply(1, Event::FirstFrame, 30);
        // 只纠一次
        let out = m.apply(1, Event::Position(1.0), 40);
        assert_eq!(out.action, Action::None);
    }

    #[test]
    fn no_resync_when_user_seeked_or_position_close() {
        let mut m = started();
        m.apply(1, Event::SeekIntent(500.0), 5);
        m.apply(1, Event::FileLoaded, 10);
        let out = m.apply(1, Event::Position(0.5), 20);
        assert_eq!(out.action, Action::None);
        let mut m = started();
        m.apply(1, Event::FileLoaded, 10);
        let out = m.apply(1, Event::Position(101.5), 20);
        assert_eq!(out.action, Action::None);
    }

    #[test]
    fn candidate_retry_back_to_loading_keeps_position() {
        let mut m = loaded();
        m.apply(1, Event::PauseChanged(true), 50);
        m.apply(1, Event::CandidateRetry { resume_sec: 123.0 }, 60);
        assert_eq!(m.phase, Phase::Loading);
        assert_eq!(m.position_sec, 123.0);
        assert!(!m.loaded);
        m.apply(1, Event::FileLoaded, 70);
        assert_eq!(m.phase, Phase::Paused);
    }

    #[test]
    fn seq_monotonic_and_reset_keeps_generation() {
        let mut m = loaded();
        let s1 = m.seq;
        m.apply(1, Event::Position(101.0), 100);
        assert!(m.seq > s1);
        m.reset_idle();
        assert_eq!(m.phase, Phase::Idle);
        assert_eq!(m.generation, 1);
        assert!(m.seq > s1);
    }

    #[test]
    fn loading_seek_and_pause_both_land() {
        let mut m = started();
        m.apply(1, Event::PauseIntent(true), 5);
        m.apply(1, Event::SeekIntent(300.0), 6);
        let out = m.apply(1, Event::FileLoaded, 10);
        assert_eq!(out.action, Action::SeekThenPause(300.0, true));
    }

    #[test]
    fn late_eof_after_stop_or_error_rejected() {
        let mut m = loaded();
        m.apply(1, Event::StopRequested, 50);
        assert!(m.apply(1, Event::Eof, 60).rejected);
        assert_eq!(m.phase, Phase::Stopping);
        let mut m = loaded();
        m.apply(1, Event::EndError, 50);
        assert!(m.apply(1, Event::Eof, 60).rejected);
        assert_eq!(m.phase, Phase::Error);
        // Error 后 stop 不改相位
        m.apply(1, Event::StopRequested, 70);
        assert_eq!(m.phase, Phase::Error);
    }

    #[test]
    fn transition_log_is_structured() {
        let mut m = loaded();
        let out = m.apply(1, Event::PauseChanged(true), 50);
        let (from, to, reason) = out.transition.unwrap();
        let line = m.transition_log(from, to, reason);
        assert!(line.starts_with("[state] gen=1 seq="), "{line}");
        assert!(line.contains("playing->paused reason=pause-changed"), "{line}");
        assert!(line.contains("paused=true"), "{line}");
    }

    #[test]
    fn pause_change_wants_report_only_when_loaded() {
        let mut m = started();
        assert!(!m.apply(1, Event::PauseChanged(true), 5).want_report);
        let mut m = loaded();
        assert!(m.apply(1, Event::PauseChanged(true), 50).want_report);
        // 同值重复回报不触发
        assert!(!m.apply(1, Event::PauseChanged(true), 60).want_report);
    }
}
