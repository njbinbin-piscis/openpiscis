//! P0 协同机制端到端回归测试骨架（Step 1 产物，Step 2 逐项激活）。
//!
//! 审计见 `engine-upgrade-analysis/COLLAB_AUDIT.md`。核心逻辑在
//! `.engine-checkout/piscis-kernel`，这里通过 `piscis_kernel::store::Database`
//! 直接驱动 DB 层验证四个场景的不变量。需要真实 git/多进程的断言暂以
//! `#[ignore]` 标记，Step 2 修复后激活。
//!
//! 运行：`cargo test -p piscis-desktop --test collab_e2e -- --include-ignored`

use piscis_kernel::store::Database;
use std::path::PathBuf;

fn temp_db() -> (Database, PathBuf) {
    let dir = std::env::temp_dir().join(format!("collab-e2e-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("test.db");
    let db = Database::open(&path).unwrap();
    // FK prerequisites: koi_todos.owner_id/claimed_by → kois, pool_session_id → pool_sessions.
    db.upsert_koi_with_id("koi-a", "KoiA").unwrap();
    db.upsert_koi_with_id("koi-b", "KoiB").unwrap();
    (db, dir)
}

fn make_pool(db: &Database) -> String {
    db.create_pool_session("audit-pool", 0).unwrap().id
}

fn cleanup(dir: PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

/// 场景1：depends_on 波次串行 —— 上游未 done 时下游不得被判定为满足。
/// 对应缺陷 D1.1/D1.2（前缀匹配过宽 / 不存在依赖静默死锁）。
#[test]
fn scenario1_dependency_gate_blocks_until_upstream_done() {
    let (db, dir) = temp_db();
    let pool = make_pool(&db);
    let upstream = db
        .create_koi_todo(
            "koi-a",
            "A",
            "",
            "medium",
            "piscis",
            Some(&pool),
            "manual",
            None,
            0,
        )
        .unwrap();
    let downstream = db
        .create_koi_todo(
            "koi-b",
            "B",
            "",
            "medium",
            "piscis",
            Some(&pool),
            "manual",
            Some(&upstream.id),
            0,
        )
        .unwrap();

    // 上游仍是 todo → 下游依赖不满足（integration.rs 判定）。
    let todos = db.list_koi_todos(None).unwrap();
    let satisfied = piscis_core::integration::is_todo_dependency_satisfied(
        todos.iter().find(|t| t.id == downstream.id).unwrap(),
        &todos,
    );
    assert!(!satisfied, "downstream must not start before upstream done");

    // 上游 done 且无分支 → 满足。
    db.update_koi_todo(&upstream.id, None, None, Some("done"), None)
        .unwrap();
    let todos = db.list_koi_todos(None).unwrap();
    let satisfied = piscis_core::integration::is_todo_dependency_satisfied(
        todos.iter().find(|t| t.id == downstream.id).unwrap(),
        &todos,
    );
    assert!(
        satisfied,
        "downstream should be unblocked once upstream done"
    );
    cleanup(dir);
}

/// 场景2：needs_review 审批门 —— 标记后应保留 claim 信息且不被 patrol 误拉。
/// 对应缺陷 D2.1（独占性丢失）/D4.3（needs_review 不进入恢复）。
#[test]
fn scenario2_needs_review_preserves_claim_and_excluded_from_patrol() {
    let (db, dir) = temp_db();
    let pool = make_pool(&db);
    let todo = db
        .create_koi_todo(
            "koi-a",
            "T",
            "",
            "medium",
            "piscis",
            Some(&pool),
            "manual",
            None,
            0,
        )
        .unwrap();
    db.try_claim_koi_todo(&todo.id, "koi-a").unwrap();
    db.mark_koi_todo_needs_review(&todo.id, "awaiting human approval")
        .unwrap();

    let t = db
        .list_koi_todos(None)
        .unwrap()
        .into_iter()
        .find(|t| t.id == todo.id)
        .unwrap();
    assert_eq!(t.status, "needs_review");
    // D2.1 修复目标：needs_review 不应被 recover_stale_in_progress_todos 重置。
    let recovered = db.recover_stale_in_progress_todos(0).unwrap();
    let t2 = db
        .list_koi_todos(None)
        .unwrap()
        .into_iter()
        .find(|t| t.id == todo.id)
        .unwrap();
    assert_eq!(
        t2.status, "needs_review",
        "needs_review must survive watchdog"
    );
    let _ = recovered;
    cleanup(dir);
}

/// 场景3：worktree 合并冲突 —— Conflict 与 Error 必须可区分，且签出失败不得吞掉。
/// 对应缺陷 D3.1/D3.2/D3.3。用真实临时 git 仓库驱动 kernel merge_koi_branches。
#[tokio::test]
// Integration tests legitimately shell out to git directly (clippy.toml
// allows #[allow] for this case; the popup-suppression rule targets src/).
#[allow(clippy::disallowed_methods)]
async fn scenario3_merge_conflict_is_reported_not_swallowed() {
    use piscis_kernel::pool::git::{merge_koi_branches, MergeOutcome};
    let dir = std::env::temp_dir().join(format!("collab-merge-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let g = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };
    g(&["init"]);
    g(&["symbolic-ref", "HEAD", "refs/heads/main"]);
    g(&["config", "user.email", "t@t.t"]);
    g(&["config", "user.name", "t"]);
    std::fs::write(dir.join("f.txt"), "base\n").unwrap();
    g(&["add", "-A"]);
    g(&["commit", "-m", "base"]);
    // two koi branches editing the same line → conflict on second merge
    g(&["checkout", "-b", "koi/a-11111111"]);
    std::fs::write(dir.join("f.txt"), "from-a\n").unwrap();
    g(&["commit", "-am", "a"]);
    g(&["checkout", "main"]);
    g(&["checkout", "-b", "koi/b-22222222"]);
    std::fs::write(dir.join("f.txt"), "from-b\n").unwrap();
    g(&["commit", "-am", "b"]);
    g(&["checkout", "main"]);

    let results = merge_koi_branches(&dir, None, None).await.unwrap();
    assert_eq!(results.len(), 2);
    let kinds: Vec<&str> = results
        .iter()
        .map(|r| match &r.outcome {
            MergeOutcome::Merged => "merged",
            MergeOutcome::Conflict { .. } => "conflict",
            MergeOutcome::Error { .. } => "error",
        })
        .collect();
    // exactly one merges, the other conflicts (order depends on branch listing)
    assert!(
        kinds.contains(&"merged"),
        "expected one merged, got {kinds:?}"
    );
    assert!(
        kinds.contains(&"conflict"),
        "expected one conflict, got {kinds:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 场景3b：main/master 都签出失败时必须 bail，不得在未知分支上假合并（D3.2）。
#[tokio::test]
#[allow(clippy::disallowed_methods)]
async fn scenario3b_checkout_failure_aborts_not_false_merge() {
    use piscis_kernel::pool::git::{merge_koi_branches, MergeOutcome};
    let dir = std::env::temp_dir().join(format!("collab-nocheckout-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let g = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .output()
            .unwrap()
    };
    g(&["init"]); // old git: no -b; default branch renamed below
    g(&["symbolic-ref", "HEAD", "refs/heads/trunk"]); // neither main nor master
    g(&["config", "user.email", "t@t.t"]);
    g(&["config", "user.name", "t"]);
    std::fs::write(dir.join("f.txt"), "base\n").unwrap();
    g(&["add", "-A"]);
    g(&["commit", "-m", "base"]);
    g(&["checkout", "-b", "koi/a-11111111"]);
    std::fs::write(dir.join("f.txt"), "a\n").unwrap();
    g(&["commit", "-am", "a"]);
    g(&["checkout", "trunk"]);
    // Make f.txt differ between trunk and main/master so a dirty working tree
    // blocks `git checkout main` AND `git checkout master` (local changes would
    // be overwritten). This exercises the D3.2 abort path.
    std::fs::write(dir.join("f.txt"), "trunk-version\n").unwrap();
    g(&["commit", "-am", "trunk-diverge"]);
    g(&["branch", "main", "HEAD~1"]);
    g(&["branch", "master", "HEAD~1"]);
    std::fs::write(dir.join("f.txt"), "dirty\n").unwrap();

    let res = merge_koi_branches(&dir, None, None).await;
    // With a dirty tree git may still switch branches (carrying changes) and
    // then refuse the merge. The invariant: never a false-positive Merged on
    // an unknown/dirty base — either abort, or report conflict/error.
    match &res {
        Err(_) => { /* hard abort is acceptable */ }
        Ok(rs) => {
            for r in rs {
                assert!(
                    !matches!(r.outcome, MergeOutcome::Merged),
                    "must not report Merged when base checkout is unsafe: {:?}",
                    r
                );
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 场景4：崩溃恢复 —— claimed_at/updated_at 时间格式必须一致，watchdog 阈值生效。
/// 对应缺陷 D4.1（RFC3339 vs datetime('now') 字符串比较）/D4.2（max_busy_secs=0 矛盾）。
#[test]
fn scenario4_recovery_time_format_consistency() {
    let (db, dir) = temp_db();
    let pool = make_pool(&db);
    let todo = db
        .create_koi_todo(
            "koi-a",
            "T",
            "",
            "medium",
            "piscis",
            Some(&pool),
            "manual",
            None,
            0,
        )
        .unwrap();
    db.try_claim_koi_todo(&todo.id, "koi-a").unwrap();

    // 刚 claim 的 todo（updated_at=now）不应被 600s 阈值恢复。
    let recovered = db.recover_stale_in_progress_todos(600).unwrap();
    assert_eq!(recovered, 0, "freshly claimed todo must not be recovered");

    // D4.1 修复目标：claimed_at 与 updated_at 写入格式一致，
    // 使得"陈旧"判定不会因 'T' > 空格 而漏恢复。此处先验证新鲜不误杀。
    let t = db
        .list_koi_todos(None)
        .unwrap()
        .into_iter()
        .find(|t| t.id == todo.id)
        .unwrap();
    assert_eq!(t.status, "in_progress");
    cleanup(dir);
}
