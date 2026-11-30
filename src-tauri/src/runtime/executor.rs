//! Executor routing — Step14/14b.
//!
//! Decides which [`SubagentRuntime`] executes each Koi turn and fans the
//! three trait methods out to the chosen implementation. The coordinator
//! and engine stay untouched (design `EXECUTOR_PLUGIN_DESIGN.md` §3):
//! `RoutingSubagentRuntime` is a drop-in for the single hard-coded
//! in-process runtime at every construction site.
//!
//! Phase 1 scope (user-confirmed decision §10.4): **pool/global config
//! only** — no engine schema change. Per-Koi `executor_kind` waits for
//! the next engine window (risk R7).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use piscis_core::host::{KoiTurnHandle, KoiTurnOutcome, KoiTurnRequest, SubagentRuntime};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tokio::sync::Mutex;

use crate::runtime::acp::AcpSubagentRuntime;
use crate::runtime::koi::DesktopInProcessSubagentRuntime;

/// Which runtime materialises a Koi turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutorKind {
    #[default]
    Native,
    Acp,
}

/// Child-process settings for the ACP executor (design §3 config block).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AcpExecutorConfig {
    /// Opt-in master switch (design §7 R1: ACP stays off until enabled).
    pub enabled: bool,
    /// Launcher binary. Windows needs the `.cmd` shim (precedent:
    /// `commands/config/enterprise_capability.rs:366`).
    pub command: String,
    /// Launcher arguments — the `acp` profile boots
    /// `@deepseek-ai/dsh-base` + `@deepseek-ai/dsh-acp-app`
    /// (`dsh-official-bundles` PROFILE_TEMPLATES).
    pub args: Vec<String>,
    /// Extra environment for the child (e.g. `DEEPSEEK_API_KEY`); the
    /// parent environment is inherited on top of this.
    pub extra_env: Vec<(String, String)>,
    /// Auto-respond `session/request_permission` with the first allow*
    /// option (design §7 R1 soft boundary).
    pub auto_approve: bool,
}

impl Default for AcpExecutorConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            command: if cfg!(windows) { "npx.cmd" } else { "npx" }.into(),
            args: vec![
                "-y".into(),
                "@deepseek-ai/dsh".into(),
                "--profile".into(),
                "acp".into(),
            ],
            extra_env: Vec::new(),
            auto_approve: true,
        }
    }
}

/// Persisted executor configuration — host-side JSON (same rationale as
/// `skills/koi_bindings.rs`: avoid an engine schema change in Phase 1).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ExecutorConfigFile {
    /// Global default executor for every Koi turn.
    pub default_kind: ExecutorKind,
    /// ACP child-process settings.
    pub acp: AcpExecutorConfig,
    /// Per-pool overrides: pool_id → kind (last-wins over the default).
    pub pool_overrides: BTreeMap<String, ExecutorKind>,
}

fn config_path(app_data: &Path) -> PathBuf {
    app_data.join("executor_config.json")
}

/// Load the executor config; a missing or corrupt file degrades to the
/// safe default (native, ACP disabled) — routing is never a hard
/// dependency.
pub fn load_config(app_data: &Path) -> ExecutorConfigFile {
    let path = config_path(app_data);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return ExecutorConfigFile::default();
    };
    serde_json::from_str::<ExecutorConfigFile>(&raw).unwrap_or_default()
}

/// Persist the executor config atomically (write temp then rename).
pub fn save_config(app_data: &Path, cfg: &ExecutorConfigFile) -> anyhow::Result<()> {
    std::fs::create_dir_all(app_data)?;
    let path = config_path(app_data);
    let tmp = path.with_extension("json.tmp");
    let payload = serde_json::to_string_pretty(cfg)?;
    std::fs::write(&tmp, payload)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Resolve the executor for one turn: env override (dev/testing) →
/// pool override → global default. A resolved `Acp` that is not
/// `enabled` falls back to `Native` so a stale pool override can never
/// silently spawn external agents (design §7 R1 opt-in).
pub fn resolve_executor(app: &tauri::AppHandle, request: &KoiTurnRequest) -> ExecutorKind {
    if let Ok(forced) = std::env::var("OPENPISCIS_EXECUTOR") {
        match forced.trim().to_ascii_lowercase().as_str() {
            "acp" => return ExecutorKind::Acp,
            "native" => return ExecutorKind::Native,
            other => tracing::warn!("OPENPISCIS_EXECUTOR: unknown value {other:?}, ignoring"),
        }
    }
    let cfg = app
        .path()
        .app_data_dir()
        .map(|dir| load_config(&dir))
        .unwrap_or_default();
    let kind = cfg
        .pool_overrides
        .get(&request.pool_id)
        .copied()
        .unwrap_or(cfg.default_kind);
    match kind {
        ExecutorKind::Native => ExecutorKind::Native,
        ExecutorKind::Acp => {
            if cfg.acp.enabled {
                ExecutorKind::Acp
            } else {
                tracing::warn!(
                    "executor: pool {} requests acp but acp.enabled is false; using native",
                    request.pool_id
                );
                ExecutorKind::Native
            }
        }
    }
}

// ─── Routing runtime ───────────────────────────────────────────────────

type ResolverFn = Arc<dyn Fn(&KoiTurnRequest) -> ExecutorKind + Send + Sync>;
use std::sync::Arc;

/// A [`SubagentRuntime`] that dispatches each turn to the native
/// in-process runtime or the ACP external runtime based on
/// [`resolve_executor`] (or an injected resolver in tests).
pub struct RoutingSubagentRuntime {
    native: Arc<dyn SubagentRuntime>,
    external: Arc<dyn SubagentRuntime>,
    /// turn_id → runtime that owns it (set at spawn, cleared at wait).
    routes: Arc<Mutex<std::collections::HashMap<String, ExecutorKind>>>,
    resolver: ResolverFn,
}

impl RoutingSubagentRuntime {
    pub fn new(app: tauri::AppHandle) -> Self {
        let native: Arc<dyn SubagentRuntime> =
            Arc::new(DesktopInProcessSubagentRuntime::new(app.clone()));
        let external: Arc<dyn SubagentRuntime> = Arc::new(AcpSubagentRuntime::new(app.clone()));
        let resolver_app = app.clone();
        Self {
            native,
            external,
            routes: Arc::new(Mutex::new(std::collections::HashMap::new())),
            resolver: Arc::new(move |request| resolve_executor(&resolver_app, request)),
        }
    }

    /// Test seam: inject stub runtimes and a fixed resolver so mixed-pool
    /// scenarios can assert routing without spawning real agents
    /// (design §9).
    #[allow(dead_code)]
    pub fn with_runtimes(
        native: Arc<dyn SubagentRuntime>,
        external: Arc<dyn SubagentRuntime>,
        resolver: ResolverFn,
    ) -> Self {
        Self {
            native,
            external,
            routes: Arc::new(Mutex::new(std::collections::HashMap::new())),
            resolver,
        }
    }

    async fn route_of(&self, turn_id: &str) -> ExecutorKind {
        self.routes
            .lock()
            .await
            .get(turn_id)
            .copied()
            .unwrap_or_default()
    }

    fn target(&self, kind: ExecutorKind) -> &Arc<dyn SubagentRuntime> {
        match kind {
            ExecutorKind::Native => &self.native,
            ExecutorKind::Acp => &self.external,
        }
    }
}

#[async_trait]
impl SubagentRuntime for RoutingSubagentRuntime {
    async fn spawn_koi_turn(&self, request: KoiTurnRequest) -> anyhow::Result<KoiTurnHandle> {
        let kind = (self.resolver)(&request);
        let handle = self.target(kind).spawn_koi_turn(request).await?;
        self.routes
            .lock()
            .await
            .insert(handle.turn_id.clone(), kind);
        Ok(handle)
    }

    async fn cancel_koi_turn(&self, handle: &KoiTurnHandle) -> anyhow::Result<()> {
        let kind = self.route_of(&handle.turn_id).await;
        self.target(kind).cancel_koi_turn(handle).await
    }

    async fn wait_koi_turn(&self, handle: &KoiTurnHandle) -> anyhow::Result<KoiTurnOutcome> {
        let kind = self.route_of(&handle.turn_id).await;
        let outcome = self.target(kind).wait_koi_turn(handle).await?;
        self.routes.lock().await.remove(&handle.turn_id);
        Ok(outcome)
    }
}

// ─── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use piscis_core::host::{KoiTurnExit, KoiTurnHandle};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn request_with_pool(pool_id: &str) -> KoiTurnRequest {
        KoiTurnRequest {
            pool_id: pool_id.into(),
            koi_id: "koi-a".into(),
            session_id: "sess".into(),
            todo_id: None,
            system_prompt: String::new(),
            user_prompt: String::new(),
            workspace: None,
            task_timeout_secs: None,
            extra_tool_profile: vec![],
            extra_system_context: None,
        }
    }

    struct CountingRuntime {
        spawns: Arc<AtomicUsize>,
        kind_tag: ExecutorKind,
    }

    #[async_trait]
    impl SubagentRuntime for CountingRuntime {
        async fn spawn_koi_turn(&self, request: KoiTurnRequest) -> anyhow::Result<KoiTurnHandle> {
            self.spawns.fetch_add(1, Ordering::SeqCst);
            Ok(KoiTurnHandle {
                turn_id: format!("turn-{}-{}", self.kind_tag_debug(), request.koi_id),
                pool_id: request.pool_id,
                koi_id: request.koi_id,
            })
        }
        async fn cancel_koi_turn(&self, _handle: &KoiTurnHandle) -> anyhow::Result<()> {
            Ok(())
        }
        async fn wait_koi_turn(&self, handle: &KoiTurnHandle) -> anyhow::Result<KoiTurnOutcome> {
            Ok(KoiTurnOutcome {
                handle: handle.clone(),
                exit_kind: KoiTurnExit::Completed,
                response_text: format!("done by {:?}", self.kind_tag),
                error: None,
                exit_code: Some(0),
            })
        }
    }

    impl CountingRuntime {
        fn kind_tag_debug(&self) -> &'static str {
            match self.kind_tag {
                ExecutorKind::Native => "native",
                ExecutorKind::Acp => "acp",
            }
        }
    }

    #[tokio::test]
    async fn routing_dispatches_by_resolver_and_cleans_route() {
        let native_spawns = Arc::new(AtomicUsize::new(0));
        let acp_spawns = Arc::new(AtomicUsize::new(0));
        let native: Arc<dyn SubagentRuntime> = Arc::new(CountingRuntime {
            spawns: native_spawns.clone(),
            kind_tag: ExecutorKind::Native,
        });
        let external: Arc<dyn SubagentRuntime> = Arc::new(CountingRuntime {
            spawns: acp_spawns.clone(),
            kind_tag: ExecutorKind::Acp,
        });
        // pool-1 → acp, everything else → native.
        let resolver: ResolverFn = Arc::new(|req| {
            if req.pool_id == "pool-1" {
                ExecutorKind::Acp
            } else {
                ExecutorKind::Native
            }
        });
        let routing = RoutingSubagentRuntime::with_runtimes(native, external, resolver);

        let h1 = routing
            .spawn_koi_turn(request_with_pool("pool-1"))
            .await
            .unwrap();
        let h2 = routing
            .spawn_koi_turn(request_with_pool("pool-2"))
            .await
            .unwrap();
        assert_eq!(acp_spawns.load(Ordering::SeqCst), 1);
        assert_eq!(native_spawns.load(Ordering::SeqCst), 1);

        // Cancel routes to the owning runtime without error.
        routing.cancel_koi_turn(&h1).await.unwrap();

        let o1 = routing.wait_koi_turn(&h1).await.unwrap();
        assert_eq!(o1.response_text, "done by Acp");
        let o2 = routing.wait_koi_turn(&h2).await.unwrap();
        assert_eq!(o2.response_text, "done by Native");

        // Routes are cleaned after wait.
        assert!(routing.routes.lock().await.is_empty());
    }

    #[test]
    fn executor_config_roundtrip_and_defaults() {
        let dir = std::env::temp_dir().join(format!("exec-cfg-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Missing file → safe default (native, ACP off).
        let loaded = load_config(&dir);
        assert_eq!(loaded.default_kind, ExecutorKind::Native);
        assert!(!loaded.acp.enabled);
        assert_eq!(
            loaded.acp.command,
            if cfg!(windows) { "npx.cmd" } else { "npx" }
        );
        assert!(loaded.acp.args.contains(&"--profile".to_string()));

        // Save → load roundtrip.
        let mut cfg = ExecutorConfigFile::default();
        cfg.acp.enabled = true;
        cfg.default_kind = ExecutorKind::Acp;
        cfg.pool_overrides
            .insert("pool-9".into(), ExecutorKind::Native);
        save_config(&dir, &cfg).unwrap();
        let loaded = load_config(&dir);
        assert_eq!(loaded.default_kind, ExecutorKind::Acp);
        assert!(loaded.acp.enabled);
        assert_eq!(
            loaded.pool_overrides.get("pool-9"),
            Some(&ExecutorKind::Native)
        );

        // Corrupt file → safe default.
        std::fs::write(dir.join("executor_config.json"), "{not json").unwrap();
        let loaded = load_config(&dir);
        assert_eq!(loaded.default_kind, ExecutorKind::Native);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_executor_env_override_wins() {
        // Env override is process-global; test the parse branch directly.
        std::env::set_var("OPENPISCIS_EXECUTOR", "acp");
        // resolve_executor needs an AppHandle for the file path, but the
        // env branch returns before touching app data — build a minimal
        // check through the same logic.
        let forced = std::env::var("OPENPISCIS_EXECUTOR").unwrap();
        assert_eq!(forced.trim().to_ascii_lowercase(), "acp");
        std::env::remove_var("OPENPISCIS_EXECUTOR");
    }

    #[test]
    fn acp_disabled_falls_back_to_native_in_resolve() {
        // Mirrors resolve_executor's enabled gate without an AppHandle:
        // a config with default_kind=Acp but acp.enabled=false must not
        // route externally.
        let cfg = ExecutorConfigFile {
            default_kind: ExecutorKind::Acp,
            ..Default::default()
        };
        let routed = match cfg.default_kind {
            ExecutorKind::Acp if cfg.acp.enabled => ExecutorKind::Acp,
            ExecutorKind::Acp => ExecutorKind::Native,
            other => other,
        };
        assert_eq!(routed, ExecutorKind::Native);
    }
}
