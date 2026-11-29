//! Permission decision log (Step7/7b).
//!
//! The kernel's `audit_log` only records what happened *after* a tool ran;
//! it never records the user's approve/deny verdict. This host-side JSONL
//! log captures each explicit decision made through `respond_permission`
//! (timeouts are decided inside the kernel loop and are not visible here).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionLogEntry {
    /// ISO-8601 timestamp (UTC).
    pub timestamp: String,
    pub request_id: String,
    pub tool_name: String,
    pub description: String,
    pub approved: bool,
    /// Session the request originated from, when the frontend provides it.
    #[serde(default)]
    pub session_id: String,
}

/// Ring-cap: keep the most recent decisions so the file cannot grow unbounded.
const MAX_ENTRIES: usize = 500;

fn log_path(app_data: &Path) -> PathBuf {
    app_data.join("permission_log.jsonl")
}

pub fn append_entry(app_data: &Path, entry: &PermissionLogEntry) -> anyhow::Result<()> {
    std::fs::create_dir_all(app_data)?;
    let path = log_path(app_data);
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(file, "{}", serde_json::to_string(entry)?)?;
    drop(file);

    // Compact when the file exceeds the cap (rewrite last MAX_ENTRIES lines).
    let raw = std::fs::read_to_string(&path)?;
    let lines: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() > MAX_ENTRIES {
        let trimmed = &lines[lines.len() - MAX_ENTRIES..];
        let tmp = path.with_extension("jsonl.tmp");
        std::fs::write(&tmp, format!("{}\n", trimmed.join("\n")))?;
        std::fs::rename(&tmp, &path)?;
    }
    Ok(())
}

pub fn read_entries(app_data: &Path, limit: usize) -> Vec<PermissionLogEntry> {
    let Ok(raw) = std::fs::read_to_string(log_path(app_data)) else {
        return Vec::new();
    };
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<PermissionLogEntry>(l).ok())
        .rev()
        .take(limit.max(1))
        .collect()
}

pub fn clear(app_data: &Path) -> std::io::Result<()> {
    let path = log_path(app_data);
    if path.exists() {
        std::fs::remove_file(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, approved: bool) -> PermissionLogEntry {
        PermissionLogEntry {
            timestamp: "2026-11-29T00:00:00Z".into(),
            request_id: id.into(),
            tool_name: "shell".into(),
            description: "run cmd".into(),
            approved,
            session_id: "s1".into(),
        }
    }

    #[test]
    fn append_read_clear_roundtrip() {
        let dir = std::env::temp_dir().join(format!("perm-log-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        assert!(read_entries(&dir, 10).is_empty());
        append_entry(&dir, &entry("r1", true)).unwrap();
        append_entry(&dir, &entry("r2", false)).unwrap();

        let entries = read_entries(&dir, 10);
        assert_eq!(entries.len(), 2);
        // Newest first.
        assert_eq!(entries[0].request_id, "r2");
        assert!(!entries[0].approved);
        assert_eq!(entries[1].request_id, "r1");

        // limit works
        assert_eq!(read_entries(&dir, 1).len(), 1);

        clear(&dir).unwrap();
        assert!(read_entries(&dir, 10).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_lines_are_skipped() {
        let dir = std::env::temp_dir().join(format!("perm-log-bad-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = log_path(&dir);
        std::fs::write(&path, "{\"request_id\":\"ok\",\"timestamp\":\"t\",\"tool_name\":\"shell\",\"description\":\"d\",\"approved\":true,\"session_id\":\"\"}\nnot-json\n").unwrap();
        let entries = read_entries(&dir, 10);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].request_id, "ok");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
