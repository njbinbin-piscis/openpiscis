//! Deterministic memory tier distillation (Step9/P2).
//!
//! The LLM-driven consolidation in [`super::scheduler`] adds *new* high-value
//! memories; this module performs the complementary, fully deterministic half
//! of the context→daily→core ladder: it promotes existing rows that have
//! proven durable over time. Rules (evaluated oldest-reobservation first):
//!
//! - `context → daily`: last re-observed ≥ 7 days ago AND confidence ≥ 0.80
//! - `daily → core`:    last re-observed ≥ 30 days ago AND confidence ≥ 0.90
//!
//! Promotions are idempotent (`set_memory_tier` no-ops when unchanged) and
//! never demote — re-observations through the dedup path keep the higher tier.

use crate::store::AppState;
use serde::Serialize;
use tauri::State;

const CONTEXT_PROMOTE_DAYS: i64 = 7;
const CONTEXT_PROMOTE_CONFIDENCE: f64 = 0.80;
const CORE_PROMOTE_DAYS: i64 = 30;
const CORE_PROMOTE_CONFIDENCE: f64 = 0.90;

#[derive(Debug, Clone, Default, Serialize)]
pub struct DistillReport {
    pub scanned_context: usize,
    pub context_to_daily: usize,
    pub scanned_daily: usize,
    pub daily_to_core: usize,
}

fn age_days(last_seen: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Utc>) -> i64 {
    now.signed_duration_since(last_seen).num_days()
}

/// Run one distillation pass over the memory store.
pub fn run_distill_pass(db: &piscis_kernel::store::Database) -> anyhow::Result<DistillReport> {
    let now = chrono::Utc::now();
    let mut report = DistillReport::default();

    for m in db.list_memories_by_tier("context")? {
        report.scanned_context += 1;
        let last = m.last_seen_at.unwrap_or(m.updated_at);
        if age_days(last, now) >= CONTEXT_PROMOTE_DAYS
            && m.confidence >= CONTEXT_PROMOTE_CONFIDENCE
            && db.set_memory_tier(&m.id, "daily")?
        {
            report.context_to_daily += 1;
        }
    }

    for m in db.list_memories_by_tier("daily")? {
        report.scanned_daily += 1;
        let last = m.last_seen_at.unwrap_or(m.updated_at);
        if age_days(last, now) >= CORE_PROMOTE_DAYS
            && m.confidence >= CORE_PROMOTE_CONFIDENCE
            && db.set_memory_tier(&m.id, "core")?
        {
            report.daily_to_core += 1;
        }
    }

    Ok(report)
}

#[tauri::command]
pub async fn run_memory_distill_now(state: State<'_, AppState>) -> Result<DistillReport, String> {
    let db = state.db.lock().await;
    run_distill_pass(&db).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use piscis_kernel::store::db::MemorySaveExtras;

    fn open_temp_db() -> (std::path::PathBuf, piscis_kernel::store::Database) {
        let dir = std::env::temp_dir().join(format!("piscis-distill-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = piscis_kernel::store::Database::open(&dir.join("piscis.db")).unwrap();
        (dir, db)
    }

    /// Insert a memory whose `last_seen_at` is shifted back in time.
    fn save_aged(
        db: &piscis_kernel::store::Database,
        content: &str,
        confidence: f64,
        tier: &str,
        days_ago: i64,
    ) -> String {
        let m = db
            .save_memory_structured(
                content,
                "fact",
                confidence,
                None,
                "piscis",
                "private",
                "piscis",
                None,
                MemorySaveExtras {
                    tier: Some(tier.to_string()),
                    ..Default::default()
                },
            )
            .unwrap();
        // `Database.conn` is deliberately public for host-side ad-hoc
        // queries; tests use it to age rows without waiting a week.
        let shifted = (chrono::Utc::now() - chrono::Duration::days(days_ago)).to_rfc3339();
        db.conn
            .execute(
                "UPDATE memories SET last_seen_at = ?1 WHERE id = ?2",
                rusqlite::params![shifted, m.id],
            )
            .unwrap();
        m.id
    }

    #[test]
    fn distill_promotes_ripe_rows_only() {
        let (dir, db) = open_temp_db();

        // Ripe for promotion.
        let ripe_ctx = save_aged(&db, "ripe context memory", 0.9, "context", 10);
        let ripe_daily = save_aged(&db, "ripe daily memory", 0.95, "daily", 40);
        // Not ripe: too fresh / too uncertain / already at core.
        let fresh = save_aged(&db, "fresh memory", 0.9, "context", 1);
        let shaky = save_aged(&db, "uncertain old memory", 0.5, "context", 60);
        let core = save_aged(&db, "already core", 1.0, "core", 400);

        let report = run_distill_pass(&db).unwrap();
        assert_eq!(
            report.context_to_daily, 1,
            "only the ripe context row promotes"
        );
        assert_eq!(report.daily_to_core, 1, "only the ripe daily row promotes");

        let tier_of = |id: &str| -> String {
            for tier in ["context", "daily", "core"] {
                if db
                    .list_memories_by_tier(tier)
                    .unwrap()
                    .iter()
                    .any(|m| m.id == id)
                {
                    return tier.to_string();
                }
            }
            "missing".to_string()
        };
        assert_eq!(
            tier_of(&ripe_ctx),
            "daily",
            "ripe context row should promote"
        );
        assert_eq!(
            tier_of(&ripe_daily),
            "core",
            "ripe daily row should promote"
        );
        assert_eq!(tier_of(&fresh), "context", "fresh row must stay");
        assert_eq!(tier_of(&shaky), "context", "low-confidence row must stay");
        assert_eq!(tier_of(&core), "core");

        // Idempotent: a second pass promotes nothing.
        let again = run_distill_pass(&db).unwrap();
        assert_eq!(again.context_to_daily, 0);
        assert_eq!(again.daily_to_core, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Step9 acceptance: project-scope memories are shared across Kois
    /// (koi-b recalls koi-a's project knowledge) while private ones are not.
    #[test]
    fn project_scope_is_shared_across_kois() {
        let dir = std::env::temp_dir().join(format!("piscis-shared-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = piscis_kernel::store::Database::open(&dir.join("piscis.db")).unwrap();

        db.save_memory_structured(
            "release requires a green CI run before tagging",
            "project",
            0.95,
            None,
            "koi-a",
            "project",
            "pool-1",
            None,
            MemorySaveExtras {
                tier: Some("daily".into()),
                ..Default::default()
            },
        )
        .unwrap();
        db.save_memory_structured(
            "koi-a private note about its favourite shell flags",
            "preference",
            0.9,
            None,
            "koi-a",
            "private",
            "koi-a",
            None,
            MemorySaveExtras::default(),
        )
        .unwrap();

        // koi-b searches with its own owner id in the same project pool.
        let hits = db
            .search_memories_scoped("green CI run before tagging", "koi-b", Some("pool-1"), 10)
            .unwrap();
        assert_eq!(hits.len(), 1, "project knowledge must be shared");
        assert_eq!(hits[0].owner_id, "koi-a");
        assert_eq!(hits[0].scope_type, "project");

        let priv_hits = db
            .search_memories_scoped("favourite shell flags", "koi-b", Some("pool-1"), 10)
            .unwrap();
        assert!(
            priv_hits.is_empty(),
            "koi-a's private memory must stay private"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
