//! ACP (Agent Client Protocol) external executor — Step14/14b.
//!
//! Drives an external coding agent as a child process speaking
//! newline-delimited JSON-RPC over stdio — the transport used by
//! `dsh --profile acp`, Claude Code's ACP adapter, and every other
//! ACP-conformant agent. Verified protocol facts live in
//! `engine-upgrade-analysis/DSH_CLI_NOTES.md` §7; architecture and
//! semantics in `EXECUTOR_PLUGIN_DESIGN.md` §3/§5.
//!
//! Contract notes:
//!   * ACP has no system-role message, so the assembled Koi system prompt
//!     is folded into the first user text block (prompt 同源, design §4).
//!   * `session/request_permission` is answered automatically per
//!     `auto_approve` (design §7 R1 soft boundary): allow-once when the
//!     host drives the turn, reject-once otherwise.
//!   * Cancellation = graceful `session/cancel`, then a process-tree kill
//!     escalation after a grace period (design R5).
//!   * Every turn failure is reported as a well-formed `KoiTurnOutcome`
//!     (`Crashed` with the error text) so the coordinator's claim/timeout/
//!     retry/needs_review machinery behaves exactly as with native turns.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use std::time::Duration;

use async_trait::async_trait;
use piscis_core::host::{
    KoiTurnExit, KoiTurnHandle, KoiTurnOutcome, KoiTurnRequest, SubagentRuntime,
};
use serde_json::{json, Value};
use std::process::Stdio;
use tauri::Manager;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, Mutex};
use tracing::warn;
use uuid::Uuid;

use crate::runtime::executor::{load_config, AcpExecutorConfig};
use crate::runtime::koi::assemble_turn_prompt;
use crate::store::AppState;

/// ACP protocol version we speak (SDK `PROTOCOL_VERSION = 1`).
const ACP_PROTOCOL_VERSION: u64 = 1;
/// Grace period between a graceful `session/cancel` and the tree kill.
const KILL_GRACE_SECS: u64 = 10;
/// Stderr lines retained for error reporting.
const STDERR_TAIL_LINES: usize = 40;
/// How long an unclaimed outcome stays in the inflight map (mirrors the
/// in-process runtime's cleanup window).
const UNCLAIMED_TTL_SECS: u64 = 60;

/// Writable end of the ACP channel, shared between the turn driver and
/// `cancel_koi_turn` so cancellation can write `session/cancel` while the
/// driver is blocked reading.
pub type AcpWriter = Arc<Mutex<Box<dyn AsyncWrite + Send + Unpin>>>;
type AcpReader = BufReader<Box<dyn AsyncRead + Send + Unpin>>;

// ─── Inflight bookkeeping ──────────────────────────────────────────────

struct InflightTurn {
    cancel: Arc<AtomicBool>,
    /// Set once the child is spawned and the driver owns the channel.
    writer: Arc<Mutex<Option<AcpWriter>>>,
    /// Shared JSON-RPC id allocator (driver + cancel writer).
    next_id: Arc<AtomicU64>,
    /// Session id from `session/new`, needed by `session/cancel`.
    session_id: Arc<Mutex<Option<String>>>,
    pid: Arc<Mutex<Option<u32>>>,
    outcome_rx: Mutex<Option<oneshot::Receiver<anyhow::Result<KoiTurnOutcome>>>>,
}

// ─── Runtime ───────────────────────────────────────────────────────────

pub struct AcpSubagentRuntime {
    app: tauri::AppHandle,
    inflight: Arc<Mutex<HashMap<String, Arc<InflightTurn>>>>,
    /// Config override for tests; `None` reads `executor_config.json`.
    config_override: Option<AcpExecutorConfig>,
}

impl AcpSubagentRuntime {
    pub fn new(app: tauri::AppHandle) -> Self {
        Self {
            app,
            inflight: Arc::new(Mutex::new(HashMap::new())),
            config_override: None,
        }
    }

    fn resolve_config(&self) -> AcpExecutorConfig {
        if let Some(cfg) = &self.config_override {
            return cfg.clone();
        }
        self.app
            .path()
            .app_data_dir()
            .map(|dir| load_config(&dir).acp)
            .unwrap_or_default()
    }
}

#[async_trait]
impl SubagentRuntime for AcpSubagentRuntime {
    async fn spawn_koi_turn(&self, request: KoiTurnRequest) -> anyhow::Result<KoiTurnHandle> {
        let cfg = self.resolve_config();
        let turn_id = Uuid::new_v4().to_string();
        let handle = KoiTurnHandle {
            turn_id: turn_id.clone(),
            pool_id: request.pool_id.clone(),
            koi_id: request.koi_id.clone(),
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let next_id = Arc::new(AtomicU64::new(1));
        let (outcome_tx, outcome_rx) = oneshot::channel();
        let turn = Arc::new(InflightTurn {
            cancel: cancel.clone(),
            writer: Arc::new(Mutex::new(None)),
            next_id: next_id.clone(),
            session_id: Arc::new(Mutex::new(None)),
            pid: Arc::new(Mutex::new(None)),
            outcome_rx: Mutex::new(Some(outcome_rx)),
        });
        self.inflight
            .lock()
            .await
            .insert(turn_id.clone(), turn.clone());

        let app = self.app.clone();
        let inflight = self.inflight.clone();
        let cleanup_turn_id = handle.turn_id.clone();
        let handle_for_task = handle.clone();
        tokio::spawn(async move {
            let outcome =
                drive_turn(app, handle_for_task, request, cfg, cancel, next_id, turn).await;
            let _ = outcome_tx.send(Ok(outcome));
            cleanup_unclaimed_outcome(inflight, cleanup_turn_id).await;
        });

        Ok(handle)
    }

    async fn cancel_koi_turn(&self, handle: &KoiTurnHandle) -> anyhow::Result<()> {
        let turn = {
            let inflight = self.inflight.lock().await;
            inflight.get(&handle.turn_id).cloned()
        };
        let Some(turn) = turn else {
            return Ok(());
        };
        turn.cancel.store(true, Ordering::SeqCst);

        // Graceful ACP cancel if the channel is already up.
        let session_id = turn.session_id.lock().await.clone();
        if let Some(session_id) = session_id {
            if let Some(writer) = turn.writer.lock().await.as_ref() {
                let id = turn.next_id.fetch_add(1, Ordering::SeqCst);
                let msg = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "method": "session/cancel",
                    "params": { "sessionId": session_id },
                });
                let mut guard = writer.lock().await;
                let _ = write_line(&mut **guard, &msg).await;
            }
        }

        // Escalation: if the turn is still alive after the grace period,
        // kill the process tree (design R5).
        if let Some(pid) = *turn.pid.lock().await {
            let inflight = self.inflight.clone();
            let turn_id = handle.turn_id.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(KILL_GRACE_SECS)).await;
                let still_running = inflight.lock().await.contains_key(&turn_id);
                if still_running {
                    warn!("acp turn {turn_id}: graceful cancel timed out, killing pid {pid}");
                    kill_tree(pid).await;
                }
            });
        }
        Ok(())
    }

    async fn wait_koi_turn(&self, handle: &KoiTurnHandle) -> anyhow::Result<KoiTurnOutcome> {
        let turn = {
            let inflight = self.inflight.lock().await;
            inflight
                .get(&handle.turn_id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("unknown Koi turn: {}", handle.turn_id))?
        };
        let rx =
            turn.outcome_rx.lock().await.take().ok_or_else(|| {
                anyhow::anyhow!("wait_koi_turn called twice for {}", handle.turn_id)
            })?;
        let outcome = rx.await.unwrap_or_else(|_| {
            Ok(KoiTurnOutcome {
                handle: handle.clone(),
                exit_kind: KoiTurnExit::Crashed,
                response_text: String::new(),
                error: Some("ACP Koi task dropped before completion".into()),
                exit_code: Some(1),
            })
        })?;
        self.inflight.lock().await.remove(&handle.turn_id);
        Ok(outcome)
    }
}

async fn cleanup_unclaimed_outcome(
    inflight: Arc<Mutex<HashMap<String, Arc<InflightTurn>>>>,
    turn_id: String,
) {
    tokio::time::sleep(Duration::from_secs(UNCLAIMED_TTL_SECS)).await;
    let turn = {
        let inflight = inflight.lock().await;
        inflight.get(&turn_id).cloned()
    };
    let Some(turn) = turn else {
        return;
    };
    if turn.outcome_rx.lock().await.is_some() {
        inflight.lock().await.remove(&turn_id);
    }
}

// ─── Prompt folding ────────────────────────────────────────────────────

/// Folds the system prompt into the user text — ACP has no system role
/// (dsh-acp concatenates prompt blocks verbatim into one user message).
fn fold_prompt(system_prompt: &str, user_prompt: &str) -> String {
    if system_prompt.trim().is_empty() {
        user_prompt.to_string()
    } else {
        format!("{system_prompt}\n\n{user_prompt}")
    }
}

// ─── JSON-RPC framing ──────────────────────────────────────────────────

async fn write_line(
    writer: &mut (dyn AsyncWrite + Send + Unpin),
    msg: &Value,
) -> anyhow::Result<()> {
    let mut buf = serde_json::to_string(msg)?;
    buf.push('\n');
    writer.write_all(buf.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

struct TurnDriver {
    writer: AcpWriter,
    reader: Lines<AcpReader>,
    next_id: Arc<AtomicU64>,
    auto_approve: bool,
    agent_text: String,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

impl TurnDriver {
    /// Send a request and wait for its response, servicing interleaved
    /// server requests (`session/request_permission`) and notifications
    /// (`session/update`) along the way.
    async fn rpc(&mut self, method: &str, params: Value) -> anyhow::Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        {
            let mut guard = self.writer.lock().await;
            if let Err(e) = write_line(&mut **guard, &msg).await {
                // A failed write on the child's stdin pipe means the agent
                // is gone — report it as a closed connection, not a local
                // IO error (test: driver_surfaces_eof_as_error).
                return Err(anyhow::anyhow!(
                    "ACP connection closed while sending `{method}`: {e}{}",
                    stderr_tail_text(&self.stderr_tail).await
                ));
            }
        }
        loop {
            let line = match self.reader.next_line().await {
                Ok(Some(line)) => line,
                Ok(None) => {
                    return Err(anyhow::anyhow!(
                        "ACP connection closed before `{method}` completed{}",
                        stderr_tail_text(&self.stderr_tail).await
                    ));
                }
                Err(e) => return Err(anyhow::anyhow!("ACP read error during `{method}`: {e}")),
            };
            if line.trim().is_empty() {
                continue;
            }
            let parsed: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(e) => {
                    warn!(
                        "acp: unparseable message dropped ({e}): {}",
                        truncate(&line, 300)
                    );
                    continue;
                }
            };

            let has_id = parsed.get("id").is_some_and(|v| !v.is_null());
            let has_method = parsed.get("method").is_some_and(|v| !v.is_null());
            if has_id && has_method {
                // Server-initiated request (permission ask, …).
                self.handle_server_request(&parsed).await?;
                continue;
            }
            if has_id {
                // Response. Foreign ids (e.g. the cancel ack) are ignored.
                let matches = parsed.get("id").and_then(|v| v.as_u64()) == Some(id);
                if !matches {
                    continue;
                }
                if let Some(err) = parsed.get("error") {
                    if !err.is_null() {
                        return Err(anyhow::anyhow!("ACP `{method}` error: {err}"));
                    }
                }
                return Ok(parsed.get("result").cloned().unwrap_or(Value::Null));
            }
            // Notification (no id).
            self.handle_notification(&parsed);
        }
    }

    async fn handle_server_request(&mut self, msg: &Value) -> anyhow::Result<()> {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let method = msg
            .get("method")
            .and_then(|m| m.as_str())
            .unwrap_or_default()
            .to_string();
        let reply = match method.as_str() {
            "session/request_permission" => {
                let params = msg.get("params").cloned().unwrap_or(Value::Null);
                permission_outcome(&params, self.auto_approve)
            }
            other => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": { "code": -32601, "message": format!("method not supported: {other}") },
                });
                let mut guard = self.writer.lock().await;
                return write_line(&mut **guard, &err).await;
            }
        };
        let reply = json!({ "jsonrpc": "2.0", "id": id, "result": reply });
        let mut guard = self.writer.lock().await;
        write_line(&mut **guard, &reply).await
    }

    fn handle_notification(&mut self, msg: &Value) {
        if msg.get("method").and_then(|m| m.as_str()) != Some("session/update") {
            return;
        }
        let update = msg
            .pointer("/params/update")
            .cloned()
            .unwrap_or(Value::Null);
        if update.get("sessionUpdate").and_then(|v| v.as_str()) != Some("agent_message_chunk") {
            return;
        }
        // ContentChunk = { content: { type: "text", text }, messageId? }.
        let text = update
            .pointer("/content/text")
            .or_else(|| update.get("text"))
            .and_then(|v| v.as_str());
        if let Some(text) = text {
            self.agent_text.push_str(text);
        }
    }

    /// Drive one full ACP conversation: initialize → session/new →
    /// session/prompt. Publishes the session id into `session_slot` right
    /// after `session/new` so cancellation can target it. Returns the
    /// prompt `stopReason`.
    async fn drive(
        &mut self,
        cwd: &str,
        prompt_text: &str,
        session_slot: &Arc<Mutex<Option<String>>>,
    ) -> anyhow::Result<String> {
        let init = self
            .rpc(
                "initialize",
                json!({
                    "protocolVersion": ACP_PROTOCOL_VERSION,
                    "clientCapabilities": {},
                    "clientInfo": {
                        "name": "openpiscis",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                }),
            )
            .await?;
        if !init.get("protocolVersion").is_some_and(|v| v.is_u64()) {
            return Err(anyhow::anyhow!(
                "ACP initialize: missing protocolVersion in response"
            ));
        }

        let session = self
            .rpc("session/new", json!({ "cwd": cwd, "mcpServers": [] }))
            .await?;
        let session_id = session
            .get("sessionId")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("ACP session/new: missing sessionId"))?
            .to_string();
        *session_slot.lock().await = Some(session_id.clone());

        let stop = self
            .rpc(
                "session/prompt",
                json!({
                    "sessionId": session_id,
                    "prompt": [{ "type": "text", "text": prompt_text }],
                }),
            )
            .await?;
        let reason = stop
            .get("stopReason")
            .and_then(|v| v.as_str())
            .unwrap_or("end_turn")
            .to_string();
        Ok(reason)
    }
}

/// Format the retained stderr tail for error messages. A free function
/// (not `&self`) so the spawned turn future stays `Send` — `TurnDriver`
/// holds a non-`Sync` trait object reader.
async fn stderr_tail_text(tail: &Arc<Mutex<VecDeque<String>>>) -> String {
    let guard = tail.lock().await;
    if guard.is_empty() {
        String::new()
    } else {
        format!(
            "; stderr: {}",
            guard.iter().cloned().collect::<Vec<_>>().join(" | ")
        )
    }
}

/// Pick the permission response: auto-approve selects the first allow*
/// option, otherwise the first reject* option; no matching option
/// answers `cancelled`.
fn permission_outcome(params: &Value, auto_approve: bool) -> Value {
    let wanted = if auto_approve { "allow" } else { "reject" };
    let options = params
        .get("options")
        .and_then(|o| o.as_array())
        .cloned()
        .unwrap_or_default();
    let picked = options.iter().find(|opt| {
        opt.get("kind")
            .and_then(|k| k.as_str())
            .is_some_and(|k| k.starts_with(wanted))
    });
    match picked {
        Some(opt) => json!({
            "outcome": {
                "outcome": "selected",
                "optionId": opt.get("optionId").cloned().unwrap_or(Value::Null),
            }
        }),
        None => json!({ "outcome": { "outcome": "cancelled" } }),
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>())
    }
}

// ─── Turn lifecycle ────────────────────────────────────────────────────

fn cancelled_outcome(handle: KoiTurnHandle, reason: &str) -> KoiTurnOutcome {
    KoiTurnOutcome {
        handle,
        exit_kind: KoiTurnExit::Cancelled,
        response_text: String::new(),
        error: Some(reason.to_string()),
        exit_code: Some(0),
    }
}

fn crashed_outcome(handle: KoiTurnHandle, error: String, partial_text: String) -> KoiTurnOutcome {
    KoiTurnOutcome {
        handle,
        exit_kind: KoiTurnExit::Crashed,
        response_text: partial_text,
        error: Some(error),
        exit_code: Some(1),
    }
}

/// Resolve the child working directory: the coordinator's worktree when
/// present (design §4 workspace row), otherwise the process cwd. ACP
/// requires an absolute path (`session/new` rejects anything else).
fn resolve_cwd(request: &KoiTurnRequest) -> String {
    let path = match request
        .workspace
        .as_ref()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
    {
        Some(w) => PathBuf::from(w),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    let abs = if path.is_absolute() {
        path
    } else {
        std::fs::canonicalize(&path).unwrap_or(path)
    };
    abs.to_string_lossy().to_string()
}

/// Best-effort managed-profile env for one turn: sync
/// `<app_data>/dsh-home/profiles/acp` from the current settings and
/// return `DSH_HOME` + gateway key. Any failure logs a warning and
/// yields an empty vec (spawn then behaves exactly as before h3-host).
async fn build_profile_env(app: &tauri::AppHandle) -> Vec<(String, String)> {
    let Ok(app_data) = app.path().app_data_dir() else {
        return Vec::new();
    };
    let route = {
        let state = app.state::<AppState>();
        let settings = state.settings.lock().await;
        crate::runtime::dsh_profile::GatewayRoute::from_settings(&settings)
    };
    let Some(route) = route else {
        // No custom gateway configured (e.g. first-run onboarding): leave
        // the child env untouched.
        return Vec::new();
    };
    match crate::runtime::dsh_profile::sync_profile(&app_data, &route) {
        Ok(dsh_home) => crate::runtime::dsh_profile::child_env(&dsh_home, &route),
        Err(e) => {
            warn!("acp: failed to sync managed dsh profile: {e}");
            Vec::new()
        }
    }
}

async fn spawn_agent(
    cfg: &AcpExecutorConfig,
    cwd: &str,
    profile_env: &[(String, String)],
) -> anyhow::Result<Child> {
    let mut cmd: Command = piscis_kernel::proc::tokio_command(&cfg.command);
    cmd.args(&cfg.args)
        .current_dir(cwd)
        // Profile env first so an explicit user override in
        // executor_config.json (extra_env) still wins.
        .envs(profile_env.iter().cloned())
        .envs(cfg.extra_env.iter().cloned())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    cmd.spawn().map_err(|e| {
        anyhow::anyhow!(
            "failed to spawn ACP agent `{} {:?}`: {e}",
            cfg.command,
            cfg.args
        )
    })
}

/// Kill the child and (best effort) its descendants. Windows uses
/// `taskkill /T` for a real tree kill; Unix signals the direct child and
/// relies on stdin EOF to cascade (design R5 — hardened in Phase 2).
async fn kill_tree(pid: u32) {
    #[cfg(windows)]
    {
        let _ = piscis_kernel::proc::tokio_command("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .output()
            .await;
    }
    #[cfg(not(windows))]
    {
        let _ = piscis_kernel::proc::tokio_command("kill")
            .args(["-TERM", &pid.to_string()])
            .output()
            .await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive_turn(
    app: tauri::AppHandle,
    handle: KoiTurnHandle,
    request: KoiTurnRequest,
    cfg: AcpExecutorConfig,
    cancel: Arc<AtomicBool>,
    next_id: Arc<AtomicU64>,
    turn: Arc<InflightTurn>,
) -> KoiTurnOutcome {
    if cancel.load(Ordering::SeqCst) {
        return cancelled_outcome(handle, "cancelled before dispatch");
    }

    // Prompt 同源: identical assembly to the in-process runtime (design §4).
    let (system_prompt, _session_title) = {
        let state = app.state::<AppState>();
        let pool_session_id = if request.pool_id.trim().is_empty() {
            None
        } else {
            Some(request.pool_id.as_str())
        };
        assemble_turn_prompt(&state, &request, pool_session_id).await
    };
    let prompt_text = fold_prompt(&system_prompt, &request.user_prompt);

    let cwd = resolve_cwd(&request);
    // h3-host: materialise the managed dsh profile from the live settings
    // (plaintext in-memory keys) so the child reuses the app's gateway —
    // best-effort: a sync failure only means the child falls back to the
    // executor config / user ~/.dsh, never fails the turn by itself.
    let profile_env = build_profile_env(&app).await;
    let mut child = match spawn_agent(&cfg, &cwd, &profile_env).await {
        Ok(child) => child,
        Err(e) => return crashed_outcome(handle, e.to_string(), String::new()),
    };
    let pid = child.id();
    *turn.pid.lock().await = pid;

    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return crashed_outcome(
            handle,
            "ACP child is missing stdio pipes".into(),
            String::new(),
        );
    };
    let stderr = child.stderr.take();

    let writer: AcpWriter = Arc::new(Mutex::new(Box::new(stdin)));
    *turn.writer.lock().await = Some(writer.clone());

    let stderr_tail = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_TAIL_LINES)));
    if let Some(stderr) = stderr {
        let tail = stderr_tail.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut guard = tail.lock().await;
                if guard.len() >= STDERR_TAIL_LINES {
                    guard.pop_front();
                }
                guard.push_back(line);
            }
        });
    }

    let mut driver = TurnDriver {
        writer,
        reader: BufReader::new(Box::new(stdout) as Box<dyn AsyncRead + Send + Unpin>).lines(),
        next_id,
        auto_approve: cfg.auto_approve,
        agent_text: String::new(),
        stderr_tail: stderr_tail.clone(),
    };

    let drive_result = driver.drive(&cwd, &prompt_text, &turn.session_id).await;
    let agent_text = std::mem::take(&mut driver.agent_text);
    let stderr_hint = stderr_tail_text(&stderr_tail).await;

    // Tear down: drop the driver (closes our writer clone), then release
    // the shared slot so stdin hits EOF — dsh exits on stdin EOF.
    drop(driver);
    *turn.writer.lock().await = None;

    let exited = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
    match exited {
        Ok(Ok(_)) => {}
        Ok(Err(_)) => {}
        Err(_) => {
            if let Some(pid) = pid {
                kill_tree(pid).await;
            }
            let _ = child.wait().await;
        }
    }

    let was_cancelled = cancel.load(Ordering::SeqCst);
    match drive_result {
        Ok(reason) => {
            if was_cancelled || reason == "cancelled" {
                return cancelled_outcome(handle, "cancelled");
            }
            // `end_turn` / `max_tokens` / `max_turn_requests` / `refusal`
            // all mean the agent finished its turn (dsh-acp maps token
            // limits to `end_turn` itself — DSH_CLI_NOTES §7).
            let response_text = if agent_text.trim().is_empty() {
                "(ACP agent completed without text output)".to_string()
            } else {
                agent_text
            };
            KoiTurnOutcome {
                handle,
                exit_kind: KoiTurnExit::Completed,
                response_text,
                error: None,
                exit_code: Some(0),
            }
        }
        Err(error) => {
            if was_cancelled {
                cancelled_outcome(handle, "cancelled")
            } else {
                // Design R4: keep any partial agent text for observability.
                crashed_outcome(handle, format!("{error}{stderr_hint}"), agent_text)
            }
        }
    }
}

// ─── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncReadExt, AsyncWriteExt};

    fn test_driver(client: tokio::io::DuplexStream) -> (TurnDriver, Arc<Mutex<Option<String>>>) {
        let (read_half, write_half) = tokio::io::split(client);
        let writer: AcpWriter = Arc::new(Mutex::new(Box::new(write_half)));
        let driver = TurnDriver {
            writer,
            reader: BufReader::new(Box::new(read_half) as Box<dyn AsyncRead + Send + Unpin>)
                .lines(),
            next_id: Arc::new(AtomicU64::new(1)),
            auto_approve: true,
            agent_text: String::new(),
            stderr_tail: Arc::new(Mutex::new(VecDeque::new())),
        };
        (driver, Arc::new(Mutex::new(None)))
    }

    async fn read_json(server: &mut tokio::io::ReadHalf<tokio::io::DuplexStream>) -> Value {
        let mut line = String::new();
        loop {
            let mut buf = [0u8; 1];
            let n = server.read(&mut buf).await.unwrap();
            assert_eq!(n, 1, "server: unexpected EOF while reading a line");
            if buf[0] == b'\n' {
                break;
            }
            line.push(buf[0] as char);
        }
        serde_json::from_str(&line).expect("server: client sent invalid JSON")
    }

    async fn write_json(server: &mut tokio::io::WriteHalf<tokio::io::DuplexStream>, msg: &Value) {
        let mut buf = serde_json::to_string(msg).unwrap();
        buf.push('\n');
        server.write_all(buf.as_bytes()).await.unwrap();
        server.flush().await.unwrap();
    }

    #[test]
    fn fold_prompt_prepends_system_block() {
        assert_eq!(fold_prompt("SYS", "do it"), "SYS\n\ndo it");
        assert_eq!(fold_prompt("", "do it"), "do it");
        assert_eq!(fold_prompt("  ", "do it"), "do it");
    }

    #[test]
    fn permission_outcome_picks_allow_when_auto_approving() {
        let params = json!({
            "sessionId": "s1",
            "toolCall": { "toolCallId": "t1" },
            "options": [
                { "optionId": "reject", "name": "Reject", "kind": "reject_once" },
                { "optionId": "allow", "name": "Allow", "kind": "allow_once" },
            ],
        });
        let outcome = permission_outcome(&params, true);
        assert_eq!(outcome["outcome"]["outcome"], "selected");
        assert_eq!(outcome["outcome"]["optionId"], "allow");

        let rejected = permission_outcome(&params, false);
        assert_eq!(rejected["outcome"]["optionId"], "reject");
    }

    #[test]
    fn permission_outcome_cancelled_without_matching_option() {
        let params = json!({ "options": [] });
        assert_eq!(
            permission_outcome(&params, true),
            json!({ "outcome": { "outcome": "cancelled" } })
        );
    }

    #[tokio::test]
    async fn driver_full_turn_with_permission_ask_and_chunks() {
        let (client, server) = duplex(64 * 1024);
        let (mut server_read, mut server_write) = tokio::io::split(server);

        let server_task = tokio::spawn(async move {
            // 1. initialize
            let init = read_json(&mut server_read).await;
            assert_eq!(init["method"], "initialize");
            write_json(
                &mut server_write,
                &json!({ "jsonrpc": "2.0", "id": init["id"], "result": { "protocolVersion": 1 } }),
            )
            .await;
            // 2. session/new
            let new = read_json(&mut server_read).await;
            assert_eq!(new["method"], "session/new");
            assert_eq!(new["params"]["cwd"], "/tmp/ws");
            assert_eq!(new["params"]["mcpServers"], json!([]));
            write_json(
                &mut server_write,
                &json!({ "jsonrpc": "2.0", "id": new["id"], "result": { "sessionId": "sess-1" } }),
            )
            .await;
            // 3. session/prompt → ask permission first
            let prompt = read_json(&mut server_read).await;
            assert_eq!(prompt["method"], "session/prompt");
            assert_eq!(prompt["params"]["sessionId"], "sess-1");
            assert_eq!(prompt["params"]["prompt"][0]["text"], "SYS\n\ntask body");
            write_json(
                &mut server_write,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 99,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "sess-1",
                        "toolCall": { "toolCallId": "t1" },
                        "options": [
                            { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                            { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" },
                        ],
                    }
                }),
            )
            .await;
            let perm = read_json(&mut server_read).await;
            assert_eq!(perm["id"], 99);
            assert_eq!(perm["result"]["outcome"]["outcome"], "selected");
            assert_eq!(perm["result"]["outcome"]["optionId"], "allow-once");
            // 4. stream two committed chunks + a foreign-id noise response
            write_json(
                &mut server_write,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess-1",
                        "update": { "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "Hello " } }
                    }
                }),
            )
            .await;
            write_json(
                &mut server_write,
                &json!({
                    "jsonrpc": "2.0",
                    "id": 7777,
                    "result": { "stopReason": "end_turn" }
                }),
            )
            .await;
            write_json(
                &mut server_write,
                &json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "sess-1",
                        "update": { "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": "world" } }
                    }
                }),
            )
            .await;
            // 5. final prompt response
            write_json(
                &mut server_write,
                &json!({
                    "jsonrpc": "2.0",
                    "id": prompt["id"],
                    "result": { "stopReason": "end_turn" }
                }),
            )
            .await;
        });

        let (mut driver, session_slot) = test_driver(client);
        let reason = driver
            .drive("/tmp/ws", "SYS\n\ntask body", &session_slot)
            .await
            .expect("drive should succeed");
        assert_eq!(reason, "end_turn");
        assert_eq!(driver.agent_text, "Hello world");
        assert_eq!(
            session_slot.lock().await.as_deref(),
            Some("sess-1"),
            "session id must be published for cancellation"
        );
        server_task.await.expect("mock server panicked");
    }

    #[tokio::test]
    async fn driver_reports_rpc_errors() {
        let (client, server) = duplex(4096);
        let (mut server_read, mut server_write) = tokio::io::split(server);
        let server_task = tokio::spawn(async move {
            let init = read_json(&mut server_read).await;
            write_json(
                &mut server_write,
                &json!({
                    "jsonrpc": "2.0",
                    "id": init["id"],
                    "error": { "code": -32603, "message": "boom" }
                }),
            )
            .await;
        });
        let (mut driver, session_slot) = test_driver(client);
        let err = driver
            .drive("/tmp/ws", "task", &session_slot)
            .await
            .expect_err("rpc error must surface");
        assert!(err.to_string().contains("boom"), "got: {err}");
        server_task.await.unwrap();
    }

    #[tokio::test]
    async fn driver_surfaces_eof_as_error() {
        let (client, _server) = duplex(4096);
        drop(_server);
        let (mut driver, session_slot) = test_driver(client);
        let err = driver
            .drive("/tmp/ws", "task", &session_slot)
            .await
            .expect_err("EOF must surface");
        assert!(err.to_string().contains("connection closed"), "got: {err}");
    }

    #[test]
    fn resolve_cwd_prefers_workspace_and_stays_absolute() {
        let request = KoiTurnRequest {
            pool_id: "p".into(),
            koi_id: "k".into(),
            session_id: "s".into(),
            todo_id: None,
            system_prompt: String::new(),
            user_prompt: String::new(),
            workspace: Some("D:/projects/test1".into()),
            task_timeout_secs: None,
            extra_tool_profile: vec![],
            extra_system_context: None,
        };
        let cwd = resolve_cwd(&request);
        assert!(
            PathBuf::from(&cwd).is_absolute(),
            "cwd must be absolute: {cwd}"
        );

        let mut no_ws = request.clone();
        no_ws.workspace = None;
        let fallback = resolve_cwd(&no_ws);
        assert!(PathBuf::from(&fallback).is_absolute());
    }
}
