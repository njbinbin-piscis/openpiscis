use crate::store::AppState;
use tauri::{Manager, State};

/// Resolve a pending permission request. Optional metadata (`tool_name`,
/// `description`, `session_id`) is only used to append an audit entry to
/// the host-side permission log (Step7/7b) — the kernel already knows the
/// request details, so older frontends that omit them still work.
#[tauri::command]
pub async fn respond_permission(
    state: State<'_, AppState>,
    request_id: String,
    approved: bool,
    tool_name: Option<String>,
    description: Option<String>,
    session_id: Option<String>,
) -> Result<(), String> {
    let mut map = state.confirmation_responses.lock().await;
    if let Some(tx) = map.remove(&request_id) {
        let _ = tx.send(approved);

        let app_dir = state
            .app_handle
            .path()
            .app_data_dir()
            .unwrap_or_else(|_| std::path::PathBuf::from(".piscis"));
        let entry = crate::permissions::log::PermissionLogEntry {
            timestamp: chrono::Utc::now().to_rfc3339(),
            request_id: request_id.clone(),
            tool_name: tool_name.unwrap_or_default(),
            description: description.unwrap_or_default(),
            approved,
            session_id: session_id.unwrap_or_default(),
        };
        if let Err(e) = crate::permissions::log::append_entry(&app_dir, &entry) {
            tracing::warn!("failed to append permission log entry: {}", e);
        }
        Ok(())
    } else {
        Err("Permission request not found or expired".into())
    }
}

/// Newest-first permission decision history (default 50, capped at 500
/// persisted entries).
#[tauri::command]
pub fn list_permission_log(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<crate::permissions::log::PermissionLogEntry>, String> {
    let app_dir = state
        .app_handle
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from(".piscis"));
    Ok(crate::permissions::log::read_entries(
        &app_dir,
        limit.unwrap_or(50),
    ))
}

#[tauri::command]
pub fn clear_permission_log(state: State<'_, AppState>) -> Result<(), String> {
    let app_dir = state
        .app_handle
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| std::path::PathBuf::from(".piscis"));
    crate::permissions::log::clear(&app_dir).map_err(|e| e.to_string())
}
