//! Permanent per-tool permission allow-list (Settings →
//! `always_allow_tools`).
//!
//! The kernel's Settings have carried `always_allow_tools` since forever
//! ("Tool names permanently auto-approved by user, e.g. ["shell"] or
//! ["*"]") but nothing ever consumed it, so every non-strict
//! `PolicyDecision::Warn` tool (browser `eval_js`, screenshots, …) popped
//! a permission dialog on every single call. This module is the missing
//! consumer: the host inspects each outgoing `PermissionRequest` event
//! before forwarding it to the frontend and, when the tool is on the
//! allow-list, resolves it immediately with `approved = true` — recorded
//! in the permission log exactly like a manual click, so the decision
//! stays auditable.
//!
//! Deliberately host-side (no kernel change): the kernel's `Warn` gate and
//! its 60s confirmation window keep working unchanged; only the *routing*
//! of the question changes.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use piscis_kernel::agent::messages::AgentEvent;
use tauri::Manager;
use tokio::sync::{oneshot, Mutex};

use crate::store::{AppState, Settings};

/// `always_allow_tools` membership: exact tool name (case-insensitive) or
/// the `"*"` wildcard.
pub fn is_always_allowed(allow_list: &[String], tool_name: &str) -> bool {
    allow_list
        .iter()
        .any(|entry| entry == "*" || entry.eq_ignore_ascii_case(tool_name))
}

/// Shared handles needed to resolve a permission request without going
/// through the Tauri command layer. Cheap to clone per agent-run.
#[derive(Clone)]
pub struct AutoAllow {
    responses: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
    settings: Arc<Mutex<Settings>>,
    app_dir: PathBuf,
}

impl AutoAllow {
    /// Direct constructor for tests and non-AppState contexts.
    pub fn new(
        responses: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
        settings: Arc<Mutex<Settings>>,
        app_dir: PathBuf,
    ) -> Self {
        Self {
            responses,
            settings,
            app_dir,
        }
    }

    pub fn from_state(state: &AppState) -> Self {
        let app_dir = state
            .app_handle
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| PathBuf::from(".piscis"));
        Self::new(
            state.confirmation_responses.clone(),
            state.settings.clone(),
            app_dir,
        )
    }

    /// If `event` is a `PermissionRequest` for a tool on the permanent
    /// allow-list, approve it right here and return `true` — the caller
    /// must then skip forwarding the event (no dialog should flash).
    /// Returns `false` for every other event or a non-allow-listed tool,
    /// in which case the caller forwards normally.
    pub async fn try_auto_approve(&self, event: &AgentEvent, session_id: &str) -> bool {
        let AgentEvent::PermissionRequest {
            request_id,
            tool_name,
            description,
            ..
        } = event
        else {
            return false;
        };

        let allowed = {
            let settings = self.settings.lock().await;
            is_always_allowed(&settings.always_allow_tools, tool_name)
        };
        if !allowed {
            return false;
        }

        // Same resolution as the `respond_permission` command; the entry is
        // still logged so Settings → permission history shows what was
        // auto-approved.
        let tx = { self.responses.lock().await.remove(request_id) };
        let Some(tx) = tx else {
            // Already resolved (user clicked first, or the kernel timed
            // out) — forward is pointless but harmless; treat as not ours.
            return false;
        };
        let _ = tx.send(true);

        let entry = crate::permissions::log::PermissionLogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(),
            request_id: request_id.clone(),
            tool_name: tool_name.clone(),
            description: description.clone(),
            approved: true,
            session_id: session_id.to_string(),
        };
        if let Err(e) = crate::permissions::log::append_entry(&self.app_dir, &entry) {
            tracing::warn!("auto_allow: failed to append permission log entry: {e}");
        }
        tracing::info!(
            "auto-approved tool '{}' (always_allow_tools) for session {session_id}",
            tool_name
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn empty_list_approves_nothing() {
        assert!(!is_always_allowed(&[], "browser"));
    }

    #[test]
    fn exact_match_is_case_insensitive() {
        let allow = list(&["browser"]);
        assert!(is_always_allowed(&allow, "browser"));
        assert!(is_always_allowed(&allow, "Browser"));
        assert!(!is_always_allowed(&allow, "shell"));
    }

    #[test]
    fn wildcard_approves_everything() {
        let allow = list(&["*"]);
        assert!(is_always_allowed(&allow, "browser"));
        assert!(is_always_allowed(&allow, "shell"));
    }

    #[test]
    fn entries_are_not_prefix_matched() {
        let allow = list(&["brow"]);
        assert!(!is_always_allowed(&allow, "browser"));
    }

    fn request_event(tool: &str) -> AgentEvent {
        AgentEvent::PermissionRequest {
            request_id: "req-1".into(),
            tool_name: tool.into(),
            tool_input: serde_json::json!({}),
            description: "Evaluate JavaScript in the current page".into(),
        }
    }

    async fn harness(allow: &[&str]) -> (AutoAllow, oneshot::Receiver<bool>, PathBuf) {
        let responses = Arc::new(Mutex::new(HashMap::new()));
        let settings = Arc::new(Mutex::new(Settings {
            always_allow_tools: list(allow),
            ..Default::default()
        }));
        let dir = std::env::temp_dir().join(format!("auto-allow-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let auto = AutoAllow::new(responses.clone(), settings, dir.clone());
        let (tx, rx) = oneshot::channel();
        responses.lock().await.insert("req-1".into(), tx);
        (auto, rx, dir)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn allow_listed_tool_is_auto_approved_and_logged() {
        let (auto, rx, dir) = harness(&["browser"]).await;

        let handled = auto
            .try_auto_approve(&request_event("browser"), "sess-9")
            .await;
        assert!(handled, "allow-listed tool must be resolved by the host");
        assert!(rx.await.expect("response sent"), "approved");
        // The response must be consumed so a later manual click is moot.
        assert!(auto.responses.lock().await.is_empty());

        let log = std::fs::read_to_string(dir.join("permission_log.jsonl"))
            .expect("permission log written");
        assert!(log.contains("\"approved\":true"), "logged as approved");
        assert!(log.contains("\"tool_name\":\"browser\""));
        assert!(log.contains("sess-9"), "session recorded");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unlisted_tool_is_left_for_the_frontend_dialog() {
        let (auto, mut rx, dir) = harness(&["browser"]).await;

        let handled = auto
            .try_auto_approve(&request_event("shell"), "sess-9")
            .await;
        assert!(!handled, "non-listed tool must keep popping the dialog");
        // The pending response stays untouched for the UI to resolve.
        assert!(
            matches!(
                rx.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            ),
            "response still pending for the frontend"
        );
        assert!(
            auto.responses.lock().await.contains_key("req-1"),
            "response channel untouched"
        );
        assert!(
            !dir.join("permission_log.jsonl").exists(),
            "nothing logged for declined routing"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn non_permission_events_are_never_consumed() {
        let (auto, _rx, dir) = harness(&["*"]).await;
        let event = AgentEvent::ToolStart {
            id: "t1".into(),
            name: "browser".into(),
            input: serde_json::json!({}),
        };
        assert!(!auto.try_auto_approve(&event, "sess-9").await);
        assert_eq!(auto.responses.lock().await.len(), 1, "channel intact");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
