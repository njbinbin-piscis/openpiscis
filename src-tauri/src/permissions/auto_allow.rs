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
    pub fn from_state(state: &AppState) -> Self {
        let app_dir = state
            .app_handle
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| PathBuf::from(".piscis"));
        Self {
            responses: state.confirmation_responses.clone(),
            settings: state.settings.clone(),
            app_dir,
        }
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
}
