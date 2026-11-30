//! Data-directory identity migration (0.9.1).
//!
//! OpenPiscis historically shipped the Tauri identifier `com.piscis.desktop`,
//! which the sibling forks (9X bot, DimWork) also embed — all three products
//! ended up sharing `%APPDATA%\com.piscis.desktop` (piscis.db, config.json,
//! skills, scheduled tasks) and stomping each other's session/pool state and
//! config.json (last-writer-wins). From 0.9.1 the identifier is
//! `com.dimnuo.openpiscis`; on first run the legacy directory is **copied**
//! (never moved — the forks still own it) when and only when the new
//! directory does not exist yet.

use std::path::{Path, PathBuf};

/// Current bundle identifier (mirrors `tauri.conf.json`).
pub const IDENTIFIER: &str = "com.dimnuo.openpiscis";
/// The identifier the forks still use — source of the first-run migration.
pub const LEGACY_IDENTIFIER: &str = "com.piscis.desktop";

/// Tauri `app_data_dir()` resolves to `<data_dir>/<identifier>` on every
/// platform (Windows `%APPDATA%`, macOS `~/Library/Application Support`,
/// Linux `$XDG_DATA_HOME`), so this mirrors the AppHandle-based path.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(IDENTIFIER)
}

pub fn legacy_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(LEGACY_IDENTIFIER)
}

/// Pre-AppHandle config path. Replaces the kernel's hardcoded
/// `Settings::default_config_path()` (which still points at the legacy
/// identifier) for host-side early reads such as the single-instance flag.
pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

/// Like [`config_path`], but falls back to the legacy location while the
/// migration has not run yet (dev tools such as the bench CLI).
pub fn config_path_or_legacy() -> PathBuf {
    let current = config_path();
    if current.exists() {
        return current;
    }
    legacy_data_dir().join("config.json")
}

/// Files without which the migrated copy would be useless — abort the whole
/// migration if one of these cannot be copied (retry on next launch).
const CRITICAL_FILES: &[&str] = &["piscis.db", "config.json"];

#[derive(Debug, PartialEq, Eq)]
pub enum MigrateOutcome {
    /// New directory already present — nothing to do (normal after first run).
    AlreadyPresent,
    /// Fresh install, no legacy data.
    NoLegacy,
    Migrated {
        files: usize,
        skipped: Vec<String>,
    },
}

/// First-run migration entry point (called from `run_impl` before any
/// config/DB access). Best effort: failures are logged and retried on the
/// next launch; the legacy directory is never modified or deleted.
pub fn migrate_legacy_data_dir() {
    let Some(base) = dirs::data_dir() else {
        return;
    };
    match migrate_dirs(&base) {
        Ok(MigrateOutcome::Migrated { files, skipped }) => {
            tracing::info!(
                files,
                skipped = skipped.len(),
                to = %data_dir().display(),
                "legacy data directory migrated (legacy copy left in place)"
            );
        }
        Ok(_) => {}
        Err(e) => {
            // Most likely cause: a sibling product (9X bot / DimWork /
            // old OpenPiscis) is running and holds a file open. Tell the
            // user exactly what to do — data stays safe in the legacy dir.
            tracing::warn!(
                error = %e,
                legacy = %legacy_data_dir().display(),
                "legacy data migration failed — close other Piscis-family apps \
                 and relaunch; the legacy directory was left untouched"
            );
        }
    }
}

/// Core migration against an explicit base directory (unit-testable).
///
/// All-or-nothing: copies `base/<LEGACY>` → `base/<IDENTIFIER>.migrating`
/// → atomic rename to `base/<IDENTIFIER>`. Any copy failure removes the
/// staging directory so the next run retries from scratch.
pub fn migrate_dirs(base: &Path) -> anyhow::Result<MigrateOutcome> {
    let new_dir = base.join(IDENTIFIER);
    let legacy_dir = base.join(LEGACY_IDENTIFIER);
    if new_dir.exists() {
        return Ok(MigrateOutcome::AlreadyPresent);
    }
    if !legacy_dir.exists() {
        return Ok(MigrateOutcome::NoLegacy);
    }

    let staging = base.join(format!("{IDENTIFIER}.migrating"));
    if staging.exists() {
        // Leftover from a crashed attempt.
        if staging.is_dir() {
            std::fs::remove_dir_all(&staging)?;
        } else {
            std::fs::remove_file(&staging)?;
        }
    }

    let result = copy_dir_best_effort(&legacy_dir, &staging);
    match result {
        Ok((files, skipped)) => {
            if let Err(e) = std::fs::rename(&staging, &new_dir) {
                let _ = std::fs::remove_dir_all(&staging);
                return Err(anyhow::anyhow!(
                    "finalize migration (rename staging dir): {e}"
                ));
            }
            let _ = write_migration_marker(&new_dir, &legacy_dir, files, &skipped);
            Ok(MigrateOutcome::Migrated { files, skipped })
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(e)
        }
    }
}

/// Recursive copy. Non-critical entries that fail (locked by a running
/// sibling, unsupported symlink) are skipped and reported; a failure on a
/// [`CRITICAL_FILES`] entry aborts so the migration retries next launch.
fn copy_dir_best_effort(src: &Path, dst: &Path) -> anyhow::Result<(usize, Vec<String>)> {
    std::fs::create_dir_all(dst)?;
    let mut files = 0usize;
    let mut skipped = Vec::new();
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy().to_string();
        let from = entry.path();
        let to = dst.join(&name);
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            // Never follow or recreate links — they can point outside the
            // directory or form loops (browser-profile style junctions).
            skipped.push(format!("{name_str} (symlink)"));
            continue;
        }
        if file_type.is_dir() {
            match copy_dir_best_effort(&from, &to) {
                Ok((n, mut s)) => {
                    files += n;
                    skipped.append(&mut s);
                }
                Err(e) if is_critical(&name_str) => {
                    return Err(e.context(format!("critical entry {name_str}")));
                }
                Err(e) => skipped.push(format!("{name_str}/ ({e})")),
            }
            continue;
        }
        match std::fs::copy(&from, &to) {
            Ok(_) => files += 1,
            Err(e) if is_critical(&name_str) => {
                return Err(anyhow::anyhow!("critical file {name_str}: {e}"));
            }
            Err(e) => skipped.push(format!("{name_str} ({e})")),
        }
    }
    Ok((files, skipped))
}

fn is_critical(name: &str) -> bool {
    CRITICAL_FILES.contains(&name)
}

fn write_migration_marker(
    new_dir: &Path,
    legacy_dir: &Path,
    files: usize,
    skipped: &[String],
) -> std::io::Result<()> {
    let mut line = format!(
        "{} migrated from {} ({files} files",
        chrono::Utc::now().to_rfc3339(),
        legacy_dir.display(),
    );
    if !skipped.is_empty() {
        line.push_str(&format!(", skipped: {}", skipped.join("; ")));
    }
    line.push_str(")\n");
    std::fs::write(new_dir.join("migration.log"), line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("migrate-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn fresh_install_is_noop() {
        let base = scratch();
        assert_eq!(migrate_dirs(&base).unwrap(), MigrateOutcome::NoLegacy);
        assert!(!base.join(IDENTIFIER).exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn existing_new_dir_skips_migration() {
        let base = scratch();
        std::fs::create_dir_all(base.join(IDENTIFIER)).unwrap();
        std::fs::create_dir_all(base.join(LEGACY_IDENTIFIER)).unwrap();
        std::fs::write(base.join(LEGACY_IDENTIFIER).join("config.json"), "{}").unwrap();
        assert_eq!(migrate_dirs(&base).unwrap(), MigrateOutcome::AlreadyPresent);
        // Legacy untouched; the new dir must not have absorbed the file.
        assert!(!base.join(IDENTIFIER).join("config.json").exists());
        assert!(base.join(LEGACY_IDENTIFIER).join("config.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn migration_copies_and_preserves_legacy() {
        let base = scratch();
        let legacy = base.join(LEGACY_IDENTIFIER);
        std::fs::create_dir_all(legacy.join("skills")).unwrap();
        std::fs::write(legacy.join("config.json"), r#"{"provider":"custom"}"#).unwrap();
        std::fs::write(legacy.join("piscis.db"), "db-bytes").unwrap();
        std::fs::write(legacy.join("skills").join("a.md"), "skill").unwrap();

        let outcome = migrate_dirs(&base).unwrap();
        let MigrateOutcome::Migrated { files, skipped } = outcome else {
            panic!("expected Migrated, got {outcome:?}");
        };
        assert_eq!(files, 3, "config + db + skill (skipped={skipped:?})");
        assert!(skipped.is_empty());

        let new_dir = base.join(IDENTIFIER);
        assert_eq!(
            std::fs::read_to_string(new_dir.join("config.json")).unwrap(),
            r#"{"provider":"custom"}"#
        );
        assert_eq!(
            std::fs::read_to_string(new_dir.join("piscis.db")).unwrap(),
            "db-bytes"
        );
        assert!(new_dir.join("skills").join("a.md").exists());
        assert!(new_dir.join("migration.log").exists());
        // Copy, not move: the legacy directory must remain intact for the
        // sibling forks.
        assert!(legacy.join("config.json").exists());
        assert!(legacy.join("piscis.db").exists());
        assert!(legacy.join("skills").join("a.md").exists());
        // Staging directory is gone.
        assert!(!base.join(format!("{IDENTIFIER}.migrating")).exists());

        // Second run: idempotent.
        assert_eq!(migrate_dirs(&base).unwrap(), MigrateOutcome::AlreadyPresent);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn stray_staging_artifact_is_cleaned_and_migration_succeeds() {
        let base = scratch();
        let legacy = base.join(LEGACY_IDENTIFIER);
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("config.json"), "{}").unwrap();
        // A stray FILE where the staging directory goes (e.g. leftover from
        // a crashed attempt) must be cleaned up, not abort the migration.
        std::fs::write(base.join(format!("{IDENTIFIER}.migrating")), "junk").unwrap();

        let outcome = migrate_dirs(&base).unwrap();
        assert!(matches!(outcome, MigrateOutcome::Migrated { .. }));
        assert!(base.join(IDENTIFIER).join("config.json").exists());
        assert!(
            !base.join(format!("{IDENTIFIER}.migrating")).exists(),
            "stray staging artifact must be gone"
        );
        assert!(legacy.join("config.json").exists(), "legacy intact");
        let _ = std::fs::remove_dir_all(&base);
    }
}
