//! Per-Koi skill allowlist (Step6/6c).
//!
//! Koi definitions live in the engine's `koi_definitions` table and their
//! schema is versioned with piscis-engine, so the binding is persisted on
//! the host side in `app_data/koi_skill_bindings.json` instead of adding a
//! column that would require an engine release.
//!
//! Semantics: a Koi with **no entry** behaves exactly as before (runtime
//! discovery via `skill_list`). A Koi with an entry gets an explicit
//! "Your Assigned Skills" section injected into its task system prompt
//! (`runtime/koi_prompt.rs`), narrowing what it is expected to use.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub type KoiSkillBindings = BTreeMap<String, Vec<String>>;

#[derive(Serialize, Deserialize, Default)]
struct BindingsFile {
    #[serde(flatten)]
    bindings: KoiSkillBindings,
}

fn bindings_path(app_data: &Path) -> PathBuf {
    app_data.join("koi_skill_bindings.json")
}

/// Load bindings; a missing or corrupt file degrades to empty (bindings
/// are an optimization, never a hard dependency).
pub fn load_bindings(app_data: &Path) -> KoiSkillBindings {
    let path = bindings_path(app_data);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return KoiSkillBindings::new();
    };
    serde_json::from_str::<BindingsFile>(&raw)
        .map(|f| f.bindings)
        .unwrap_or_default()
}

/// Persist bindings atomically (write temp then rename) so a crash cannot
/// truncate the file.
pub fn save_bindings(app_data: &Path, bindings: &KoiSkillBindings) -> anyhow::Result<()> {
    std::fs::create_dir_all(app_data)?;
    let path = bindings_path(app_data);
    let tmp = path.with_extension("json.tmp");
    let payload = serde_json::to_string_pretty(&BindingsFile {
        bindings: bindings.clone(),
    })?;
    std::fs::write(&tmp, payload)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Normalize + dedupe a user-supplied skill list (trim, drop empties,
/// case-insensitive dedupe keeping first-seen casing).
pub fn normalize_skills(skills: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for s in skills {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = trimmed.to_lowercase();
        if seen.insert(key) {
            out.push(trimmed.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_dedupes_and_trims() {
        let input = vec![
            "  alpha ".to_string(),
            "Alpha".to_string(),
            "".to_string(),
            "beta".to_string(),
        ];
        assert_eq!(normalize_skills(&input), vec!["alpha", "beta"]);
    }

    #[test]
    fn bindings_roundtrip() {
        let dir = std::env::temp_dir().join(format!("koi-bind-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut map = KoiSkillBindings::new();
        map.insert("koi-a".into(), vec!["alpha".into(), "beta".into()]);
        save_bindings(&dir, &map).unwrap();
        let loaded = load_bindings(&dir);
        assert_eq!(loaded.get("koi-a").unwrap(), &vec!["alpha", "beta"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_empty() {
        let dir = std::env::temp_dir().join(format!("koi-bind-miss-{}", uuid::Uuid::new_v4()));
        assert!(load_bindings(&dir).is_empty());
    }
}
