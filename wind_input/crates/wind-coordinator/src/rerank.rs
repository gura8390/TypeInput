//! 外置 Transformer 整句重排客户端与生命周期管理（零推理库链接）。
//!
//! 严格遵循四条边界：
//! - 推理彻底外置：通过独立子进程 `wind_rerank_worker.exe` (stdin/stdout NDJSON) 通信；
//! - 零轮询与闲置卸载：不打长句时不拉起 worker，闲置超过 `idle_unload_secs`（默认 120s）worker 自动退出释放内存；
//! - 提前预热：组合态达到第 4 音节时异步发送 `warmup`；
//! - 绝不卡键：短词（<6 音节）0ms 直通；提交等待硬超时 `timeout_ms`（默认 300ms），超时或异常立即兜底直通 `candidates[0]`。

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 上下文最大保留字符数（防止过长前文拖慢 Prefill）。
const MAX_LEFT_CONTEXT_CHARS: usize = 20;
/// 超过 10 秒无新上屏自动清空 `left_context`，避免跨段污染。
const CONTEXT_EXPIRE_SECS: u64 = 10;
/// 系统内存占用达到此百分比时，即使未到闲置时长也提前卸载 worker。
const EARLY_UNLOAD_MEMORY_LOAD: u32 = 85;
/// 使用电池时，worker 闲置超过此时长即卸载（比默认 120 秒更早）。
const BATTERY_IDLE_UNLOAD_SECS: u64 = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RerankConfig {
    pub enabled: bool,
    pub min_syllables: usize,
    pub warmup_syllables: usize,
    pub max_candidates: usize,
    pub timeout_ms: u64,
    pub idle_unload_secs: u64,
    pub dll_dir: String,
    pub model_path: String,
    pub worker_path: String,
}

impl Default for RerankConfig {
    fn default() -> Self {
        let base = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        Self {
            enabled: true,
            min_syllables: 6,
            warmup_syllables: 4,
            max_candidates: 5,
            timeout_ms: 300,
            idle_unload_secs: 120,
            dll_dir: base.join("runtime").join("llama").display().to_string(),
            model_path: base
                .join("models")
                .join("qwen2.5-0.5b-instruct-q4_k_m.gguf")
                .display()
                .to_string(),
            worker_path: base.join("wind_rerank_worker.exe").display().to_string(),
        }
    }
}

impl RerankConfig {
    fn config_file_path() -> Option<PathBuf> {
        wind_config::Config::user_config_dir().map(|d| d.join("rerank.json"))
    }

    pub fn load_or_default() -> Self {
        let mut cfg = Self::default();
        if let Some(path) = Self::config_file_path()
            && let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(saved) = serde_json::from_str::<RerankConfig>(&text)
        {
            cfg = saved;
        }
        // 允许环境变量覆盖（便于隔离测试）
        if let Ok(v) = std::env::var("WIND_RERANK_ENABLED") {
            cfg.enabled = v != "0" && !v.eq_ignore_ascii_case("false");
        }
        if let Ok(v) = std::env::var("WIND_RERANK_MODEL") {
            cfg.model_path = v;
        }
        if let Ok(v) = std::env::var("WIND_RERANK_DLL_DIR") {
            cfg.dll_dir = v;
        }
        if let Ok(v) = std::env::var("WIND_RERANK_WORKER") {
            cfg.worker_path = v;
        }
        if let Ok(v) = std::env::var("WIND_RERANK_TIMEOUT_MS")
            && let Ok(ms) = v.parse::<u64>()
        {
            cfg.timeout_ms = ms;
        }
        cfg
    }

    pub fn save(&self) -> anyhow::Result<()> {
        if let Some(path) = Self::config_file_path() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let text = serde_json::to_string_pretty(self)?;
            std::fs::write(path, text)?;
        }
        Ok(())
    }

    pub fn assets_ready(&self) -> bool {
        Path::new(&self.worker_path).is_file()
            && Path::new(&self.model_path).is_file()
            && Path::new(&self.dll_dir).join("llama.dll").is_file()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RerankDecision {
    pub best_index: usize,
    pub raw_text: String,
    pub chosen_text: String,
    pub scores: Vec<f32>,
    pub elapsed_ms: f64,
    pub changed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RerankStatus {
    pub enabled: bool,
    pub assets_ready: bool,
    pub worker_alive: bool,
    pub model_loaded: bool,
    pub min_syllables: usize,
    pub warmup_syllables: usize,
    pub timeout_ms: u64,
    pub idle_unload_secs: u64,
    pub model_path: String,
    pub total_requests: u64,
    pub changed_count: u64,
    pub timeout_count: u64,
    pub last_decision: Option<RerankDecision>,
    pub left_context: String,
}

#[derive(Debug, Deserialize)]
struct WorkerReply {
    req_id: u64,
    ok: bool,
    #[serde(default)]
    ready: Option<bool>,
    #[serde(default)]
    best_index: Option<usize>,
    #[serde(default)]
    scores: Option<Vec<f32>>,
    #[serde(default)]
    elapsed_ms: Option<f64>,
    #[serde(default)]
    error: Option<String>,
}

struct WorkerProcess {
    child: Child,
    stdin: ChildStdin,
    reply_rx: mpsc::Receiver<WorkerReply>,
    model_loaded: bool,
}

impl WorkerProcess {
    fn spawn(cfg: &RerankConfig) -> anyhow::Result<Self> {
        let mut cmd = Command::new(&cfg.worker_path);
        cmd.arg("--dll-dir")
            .arg(&cfg.dll_dir)
            .arg("--model")
            .arg(&cfg.model_path)
            .arg("--idle-secs")
            .arg(cfg.idle_unload_secs.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow::anyhow!("无法获取 worker stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow::anyhow!("无法获取 worker stdout"))?;

        let (reply_tx, reply_rx) = mpsc::channel::<WorkerReply>();
        std::thread::Builder::new()
            .name("rerank-worker-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let mut line = String::new();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            if let Ok(rep) = serde_json::from_str::<WorkerReply>(trimmed)
                                && reply_tx.send(rep).is_err()
                            {
                                break;
                            }
                        }
                    }
                }
            })?;

        // 等待启动问候帧（最多 2 秒）
        let _ = reply_rx.recv_timeout(Duration::from_secs(2));
        info!("已拉起外置 Transformer 重排 worker (pid={})", child.id());
        Ok(Self {
            child,
            stdin,
            reply_rx,
            model_loaded: false,
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn send_json(&mut self, value: &serde_json::Value) -> anyhow::Result<()> {
        let line = serde_json::to_string(value)?;
        writeln!(self.stdin, "{line}")?;
        self.stdin.flush()?;
        Ok(())
    }

    fn shutdown(mut self) {
        let _ = self.send_json(&serde_json::json!({ "op": "shutdown", "req_id": 0 }));
        let _ = self.child.wait();
    }
}

enum WorkerJob {
    Warmup,
    Rerank {
        req_id: u64,
        syllables: Vec<String>,
        candidates: Vec<String>,
        left_context: String,
        timeout: Duration,
        reply: mpsc::SyncSender<Result<RerankDecision, String>>,
    },
    Shutdown,
}

struct SharedState {
    cfg: RerankConfig,
    left_context: String,
    last_commit_at: Option<Instant>,
    total_requests: u64,
    changed_count: u64,
    timeout_count: u64,
    last_decision: Option<RerankDecision>,
    worker_alive: bool,
    model_loaded: bool,
    next_req_id: u64,
    last_warmup_at: Option<Instant>,
    last_activity_at: Option<Instant>,
}

pub struct RerankService {
    shared: Arc<Mutex<SharedState>>,
    job_tx: mpsc::Sender<WorkerJob>,
}

static INSTANCE: OnceLock<RerankService> = OnceLock::new();

pub fn service() -> &'static RerankService {
    INSTANCE.get_or_init(RerankService::new)
}

impl RerankService {
    fn new() -> Self {
        let cfg = RerankConfig::load_or_default();
        let shared = Arc::new(Mutex::new(SharedState {
            cfg,
            left_context: String::new(),
            last_commit_at: None,
            total_requests: 0,
            changed_count: 0,
            timeout_count: 0,
            last_decision: None,
            worker_alive: false,
            model_loaded: false,
            next_req_id: 1,
            last_warmup_at: None,
            last_activity_at: None,
        }));

        let (job_tx, job_rx) = mpsc::channel::<WorkerJob>();
        let shared_bg = shared.clone();

        let _ = std::thread::Builder::new()
            .name("rerank-manager".into())
            .spawn(move || run_manager_loop(shared_bg, job_rx));

        Self { shared, job_tx }
    }

    pub fn config(&self) -> RerankConfig {
        self.shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cfg
            .clone()
    }

    pub fn update_config<F: FnOnce(&mut RerankConfig)>(
        &self,
        f: F,
    ) -> anyhow::Result<RerankConfig> {
        let cfg = {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut s.cfg);
            s.cfg.clone()
        };
        cfg.save()?;
        Ok(cfg)
    }

    pub fn status(&self) -> RerankStatus {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        // 超过 10 秒无新上屏自动清空前文，状态查询也立即反映，不等下一次提交。
        if s.last_commit_at
            .is_some_and(|t| t.elapsed() > Duration::from_secs(CONTEXT_EXPIRE_SECS))
        {
            s.left_context.clear();
            s.last_commit_at = None;
        }
        RerankStatus {
            enabled: s.cfg.enabled,
            assets_ready: s.cfg.assets_ready(),
            worker_alive: s.worker_alive,
            model_loaded: s.model_loaded,
            min_syllables: s.cfg.min_syllables,
            warmup_syllables: s.cfg.warmup_syllables,
            timeout_ms: s.cfg.timeout_ms,
            idle_unload_secs: s.cfg.idle_unload_secs,
            model_path: s.cfg.model_path.clone(),
            total_requests: s.total_requests,
            changed_count: s.changed_count,
            timeout_count: s.timeout_count,
            last_decision: s.last_decision.clone(),
            left_context: s.left_context.clone(),
        }
    }

    /// 组合态音节数达到阈值（默认 4）时异步预热 worker，藏掉冷启动延迟。
    pub fn notify_syllable_count(&self, syllable_count: usize) {
        let should_warmup = {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if !should_warmup(
                s.cfg.enabled,
                s.cfg.warmup_syllables,
                syllable_count,
                s.model_loaded,
                s.cfg.assets_ready(),
            ) {
                false
            } else {
                // 3 秒内不重复发预热信号
                let too_soon = s
                    .last_warmup_at
                    .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
                if too_soon {
                    false
                } else {
                    s.last_warmup_at = Some(Instant::now());
                    true
                }
            }
        };
        if should_warmup {
            let _ = self.job_tx.send(WorkerJob::Warmup);
        }
    }

    /// 在整句 commit 出口尝试重排候选；短词、关闭、未就绪或超时均返回 `None`（0ms 兜底直通）。
    pub fn try_rerank(
        &self,
        syllables: &[String],
        candidates: &[String],
    ) -> Option<RerankDecision> {
        if candidates.len() < 2 {
            return None;
        }
        let (req_id, timeout, left_context, max_cands) = {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if !s.cfg.enabled || syllables.len() < s.cfg.min_syllables || !s.cfg.assets_ready() {
                return None;
            }
            if s.last_commit_at
                .is_some_and(|t| t.elapsed() > Duration::from_secs(CONTEXT_EXPIRE_SECS))
            {
                s.left_context.clear();
            }
            let id = s.next_req_id;
            s.next_req_id = s.next_req_id.wrapping_add(1);
            s.total_requests += 1;
            (
                id,
                Duration::from_millis(s.cfg.timeout_ms),
                s.left_context.clone(),
                s.cfg.max_candidates.max(2),
            )
        };

        let slice: Vec<String> = candidates.iter().take(max_cands).cloned().collect();
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if self
            .job_tx
            .send(WorkerJob::Rerank {
                req_id,
                syllables: syllables.to_vec(),
                candidates: slice,
                left_context,
                timeout,
                reply: reply_tx,
            })
            .is_err()
        {
            return None;
        }

        match reply_rx.recv_timeout(timeout) {
            Ok(Ok(decision)) => {
                let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                if decision.changed {
                    s.changed_count += 1;
                }
                s.last_decision = Some(decision.clone());
                Some(decision)
            }
            Ok(Err(err)) => {
                warn!("Transformer 重排返回错误，回退首选: {err}");
                None
            }
            Err(_) => {
                let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                s.timeout_count += 1;
                debug!(
                    "Transformer 重排超过 {}ms 超时，兜底直通首选",
                    timeout.as_millis()
                );
                None
            }
        }
    }

    /// 供 MCP 端到端测试直调的重排接口（允许指定超时与自定义前文，跳过最小音节门槛）。
    pub fn rerank_direct(
        &self,
        syllables: Vec<String>,
        candidates: Vec<String>,
        left_context: String,
        timeout_ms: u64,
    ) -> Result<RerankDecision, String> {
        if candidates.len() < 2 {
            return Err("至少需要 2 条候选句才能执行重排".to_string());
        }
        let req_id = {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if !s.cfg.assets_ready() {
                return Err(format!(
                    "重排运行库或模型未就绪（worker={}, model={}, dll_dir={}）",
                    s.cfg.worker_path, s.cfg.model_path, s.cfg.dll_dir
                ));
            }
            let id = s.next_req_id;
            s.next_req_id = s.next_req_id.wrapping_add(1);
            s.total_requests += 1;
            id
        };

        let timeout = Duration::from_millis(timeout_ms.max(100));
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        self.job_tx
            .send(WorkerJob::Rerank {
                req_id,
                syllables,
                candidates,
                left_context,
                timeout,
                reply: reply_tx,
            })
            .map_err(|_| "重排管理线程未运行".to_string())?;

        match reply_rx.recv_timeout(timeout) {
            Ok(Ok(decision)) => {
                let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                if decision.changed {
                    s.changed_count += 1;
                }
                s.last_decision = Some(decision.clone());
                Ok(decision)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => {
                let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
                s.timeout_count += 1;
                Err(format!("重排超过 {}ms 超时", timeout.as_millis()))
            }
        }
    }

    /// 记录最近上屏文本以供下一句语境消歧（最多保留 20 字）。
    pub fn note_committed_text(&self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.last_commit_at
            .is_some_and(|t| t.elapsed() > Duration::from_secs(CONTEXT_EXPIRE_SECS))
        {
            s.left_context.clear();
        }
        s.left_context.push_str(text);
        let char_count = s.left_context.chars().count();
        if char_count > MAX_LEFT_CONTEXT_CHARS {
            let skip = char_count - MAX_LEFT_CONTEXT_CHARS;
            s.left_context = s.left_context.chars().skip(skip).collect();
        }
        s.last_commit_at = Some(Instant::now());
    }

    /// 焦点切换或光标跳转时立即清空前文上下文，防止脏数据污染。
    pub fn clear_context(&self) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        s.left_context.clear();
        s.last_commit_at = None;
    }

    /// 服务退出前优雅关闭 worker 子进程。
    pub fn shutdown(&self) {
        let _ = self.job_tx.send(WorkerJob::Shutdown);
    }
}

fn run_manager_loop(shared: Arc<Mutex<SharedState>>, job_rx: mpsc::Receiver<WorkerJob>) {
    let mut worker: Option<WorkerProcess> = None;

    loop {
        // 零轮询阻塞等待任务；每 10 秒同步一次 worker 存活状态（检测 120s 闲置自动退出）
        let job = match job_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(j) => j,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut early_reason = None;
                if let Some(w) = worker.as_mut() {
                    if !w.is_alive() {
                        worker = None;
                        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                        s.worker_alive = false;
                        s.model_loaded = false;
                        info!("外置 Transformer 重排 worker 已闲置退出，内存已释放");
                    } else {
                        let idle = {
                            let s = shared.lock().unwrap_or_else(|e| e.into_inner());
                            s.last_activity_at
                                .map(|t| t.elapsed())
                                .unwrap_or(Duration::ZERO)
                        };
                        early_reason =
                            early_unload_reason(is_on_battery(), memory_load_percent(), idle);
                    }
                }
                if let Some(reason) = early_reason {
                    if let Some(w) = worker.take() {
                        w.shutdown();
                    }
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.worker_alive = false;
                    s.model_loaded = false;
                    info!(reason, "外置 Transformer 重排 worker 已提前卸载");
                }
                let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                if s.last_commit_at
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(CONTEXT_EXPIRE_SECS))
                {
                    s.left_context.clear();
                    s.last_commit_at = None;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        // 清理已自行退出的 worker
        if let Some(w) = worker.as_mut()
            && !w.is_alive()
        {
            worker = None;
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.worker_alive = false;
            s.model_loaded = false;
        }

        if matches!(&job, WorkerJob::Warmup | WorkerJob::Rerank { .. }) {
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            s.last_activity_at = Some(Instant::now());
        }

        match job {
            WorkerJob::Shutdown => {
                if let Some(w) = worker.take() {
                    w.shutdown();
                }
                let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                s.worker_alive = false;
                s.model_loaded = false;
                break;
            }
            WorkerJob::Warmup => {
                let cfg = shared.lock().unwrap_or_else(|e| e.into_inner()).cfg.clone();
                if worker.is_none() {
                    match WorkerProcess::spawn(&cfg) {
                        Ok(w) => {
                            worker = Some(w);
                            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                            s.worker_alive = true;
                        }
                        Err(e) => {
                            warn!("拉起 Transformer worker 失败: {e}");
                            continue;
                        }
                    }
                }
                if let Some(w) = worker.as_mut() {
                    if w.model_loaded {
                        continue;
                    }
                    if w.send_json(&serde_json::json!({ "op": "warmup", "req_id": 0 }))
                        .is_ok()
                        && let Ok(rep) = w.reply_rx.recv_timeout(Duration::from_secs(15))
                    {
                        let loaded = rep.ok && rep.ready.unwrap_or(false);
                        w.model_loaded = loaded;
                        let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                        s.model_loaded = loaded;
                        if loaded {
                            info!(
                                "Transformer 重排模型预热完成 ({:.1} ms)",
                                rep.elapsed_ms.unwrap_or(0.0)
                            );
                        } else if let Some(err) = rep.error {
                            warn!("Transformer 模型预热失败: {err}");
                        }
                    }
                }
            }
            WorkerJob::Rerank {
                req_id,
                syllables,
                candidates,
                left_context,
                timeout,
                reply,
            } => {
                let cfg = shared.lock().unwrap_or_else(|e| e.into_inner()).cfg.clone();
                if worker.is_none() {
                    match WorkerProcess::spawn(&cfg) {
                        Ok(w) => {
                            worker = Some(w);
                            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                            s.worker_alive = true;
                        }
                        Err(e) => {
                            let _ = reply.send(Err(format!("拉起 worker 失败: {e}")));
                            continue;
                        }
                    }
                }
                let Some(w) = worker.as_mut() else {
                    continue;
                };
                let payload = serde_json::json!({
                    "op": "rerank",
                    "req_id": req_id,
                    "pinyin_syllables": syllables,
                    "candidates": candidates,
                    "left_context": left_context,
                });
                if let Err(e) = w.send_json(&payload) {
                    worker = None;
                    let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                    s.worker_alive = false;
                    s.model_loaded = false;
                    let _ = reply.send(Err(format!("发送重排请求失败: {e}")));
                    continue;
                }

                // 排掉可能早先迟到的旧 req_id 回复
                let deadline = Instant::now() + timeout;
                loop {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        let _ = reply.send(Err("worker 响应超时".to_string()));
                        break;
                    }
                    match w.reply_rx.recv_timeout(rem) {
                        Ok(rep) => {
                            if rep.req_id != req_id {
                                continue;
                            }
                            if let Some(ready) = rep.ready {
                                w.model_loaded = ready;
                                let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
                                s.model_loaded = ready;
                            }
                            if rep.ok
                                && let Some(best_index) = rep.best_index
                                && best_index < candidates.len()
                            {
                                let decision = RerankDecision {
                                    best_index,
                                    raw_text: candidates[0].clone(),
                                    chosen_text: candidates[best_index].clone(),
                                    scores: rep.scores.unwrap_or_default(),
                                    elapsed_ms: rep.elapsed_ms.unwrap_or(0.0),
                                    changed: best_index != 0,
                                };
                                let _ = reply.send(Ok(decision));
                            } else {
                                let _ = reply.send(Err(rep
                                    .error
                                    .unwrap_or_else(|| "worker 返回无效重排结果".to_string())));
                            }
                            break;
                        }
                        Err(_) => {
                            let _ = reply.send(Err("worker 响应超时".to_string()));
                            break;
                        }
                    }
                }
            }
        }
    }
}

/// 预热判定：`warmup_syllables == 0` 或达到阈值但模型已加载时都不再触发。
fn should_warmup(
    enabled: bool,
    warmup_syllables: usize,
    syllable_count: usize,
    model_loaded: bool,
    assets_ready: bool,
) -> bool {
    enabled
        && warmup_syllables > 0
        && syllable_count >= warmup_syllables
        && !model_loaded
        && assets_ready
}

/// 低内存或电池供电且闲置时的提前卸载判据；返回原因用于日志。
fn early_unload_reason(
    on_battery: bool,
    memory_load_percent: u32,
    idle: Duration,
) -> Option<&'static str> {
    if memory_load_percent >= EARLY_UNLOAD_MEMORY_LOAD {
        Some("系统内存占用较高")
    } else if on_battery && idle >= Duration::from_secs(BATTERY_IDLE_UNLOAD_SECS) {
        Some("电池供电且 worker 已闲置")
    } else {
        None
    }
}

#[cfg(windows)]
fn is_on_battery() -> bool {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        reserved1: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    let mut status = SystemPowerStatus {
        ac_line_status: 255,
        battery_flag: 0,
        battery_life_percent: 255,
        reserved1: 0,
        battery_life_time: 0,
        battery_full_life_time: 0,
    };
    (unsafe { GetSystemPowerStatus(&mut status) }) != 0 && status.ac_line_status == 0
}

#[cfg(not(windows))]
fn is_on_battery() -> bool {
    false
}

#[cfg(windows)]
fn memory_load_percent() -> u32 {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe {
        if GlobalMemoryStatusEx(&mut status).is_ok() {
            status.dwMemoryLoad
        } else {
            0
        }
    }
}

#[cfg(not(windows))]
fn memory_load_percent() -> u32 {
    0
}

#[cfg(test)]
#[path = "rerank_tests.rs"]
mod tests;
