#![allow(clippy::field_reassign_with_default)]
use hive_core::config::AppConfig;
use hive_core::run::AllowAllApprovals;
use hive_core::snapshot::*;
use hive_core::store::Store;
use hive_core::swarm::dag::*;
use hive_core::swarm::engine::*;
use hive_core::swarm::merge_queue::*;
use hive_core::swarm::scheduler::*;
use hive_core::swarm::workspace::*;
use hive_core::ProviderRegistry;
use hive_providers::{FakeBehavior, FakeProvider, FakeScript};
use proptest::prelude::*;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn read_norm(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

fn init_repo(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("base.txt"), "base\n").unwrap();
    init_git_repo(dir, true).unwrap();
    assert!(is_git_repo(dir));
}

fn commit_branch(root: &Path, branch: &str, file: &str, content: &str) {
    git(root, &["checkout", "-q", "-B", branch]);
    if let Some(parent) = root.join(file).parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(root.join(file), content).unwrap();
    git(root, &["add", "-A"]);
    git(
        root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            &format!("commit {branch}"),
        ],
    );
}

fn shared_handler() -> Arc<Mutex<Box<dyn hive_core::ApprovalHandler + Send>>> {
    Arc::new(Mutex::new(Box::new(AllowAllApprovals)))
}

// ---- DAG / recipes / estimates ----

#[test]
fn dag_validation_rejects_cycles_missing_deps_duplicates_and_empty() {
    assert!(Dag::new(vec![]).is_err());
    let a = DagTask::new("a", "A", Role::Coder, "x");
    assert!(Dag::new(vec![a.clone(), a.clone()]).is_err());
    let b = DagTask::new("b", "B", Role::Coder, "x").with_deps(&["missing"]);
    assert!(Dag::new(vec![b]).is_err());
    let self_dep = DagTask::new("a", "A", Role::Coder, "x").with_deps(&["a"]);
    assert!(Dag::new(vec![self_dep]).is_err());
    let a = DagTask::new("a", "A", Role::Coder, "x").with_deps(&["b"]);
    let b = DagTask::new("b", "B", Role::Coder, "x").with_deps(&["a"]);
    let err = validate_dag(&[a, b]).unwrap_err();
    assert!(err.to_string().contains("cycle"));
    let pinned_no_provider = {
        let mut t = DagTask::new("a", "A", Role::Coder, "x");
        t.pinned_model = Some("m".into());
        t
    };
    assert!(Dag::new(vec![pinned_no_provider]).is_err());
}

#[test]
fn dag_topological_order_and_critical_path_are_deterministic() {
    let tasks = vec![
        DagTask::new("explore", "Explore", Role::Explorer, "p").claiming(&[]),
        DagTask::new("core", "Core", Role::Coder, "p")
            .with_deps(&["explore"])
            .claiming(&["src"]),
        DagTask::new("tests", "Tests", Role::Tester, "p")
            .with_deps(&["explore"])
            .claiming(&["tests"]),
        DagTask::new("docs", "Docs", Role::DocWriter, "p")
            .with_deps(&["explore"])
            .claiming(&["docs"]),
        DagTask::new("review", "Review", Role::Reviewer, "p").with_deps(&["core", "tests", "docs"]),
    ];
    let dag = Dag::new(tasks).unwrap();
    assert_eq!(
        dag.topo_order(),
        &["explore", "core", "tests", "docs", "review"]
    );
    assert_eq!(dag.critical_path(), vec!["explore", "core", "review"]);
    let dag2 = Dag::new(dag.tasks().to_vec()).unwrap();
    assert_eq!(dag.critical_path(), dag2.critical_path());
    // No claim conflicts in the generic plan (src/tests/docs are disjoint).
    assert!(conflicting_tasks(dag.tasks()).is_empty());
    // Overlapping claims are detected using path prefixes.
    assert!(claims_overlap("src", "src/lib.rs"));
    assert!(claims_overlap("src\\lib.rs", "src/lib.rs"));
    assert!(!claims_overlap("src", "tests"));
}

#[test]
fn all_builtin_recipes_load_and_bind_the_goal() {
    let names = builtin_recipe_names();
    assert!(names.len() >= 6, "recipes: {names:?}");
    for name in names {
        let dag =
            load_recipe(name, "add CSV export").unwrap_or_else(|e| panic!("recipe {name}: {e}"));
        assert!(dag.tasks().len() >= 3, "recipe {name} too small");
        assert!(
            dag.tasks()
                .iter()
                .all(|t| !t.deps.is_empty() || t.deps.is_empty()),
            "sanity"
        );
        assert!(
            dag.tasks()
                .iter()
                .any(|t| t.prompt.contains("add CSV export")),
            "recipe {name} did not bind goal"
        );
        assert!(!dag.critical_path().is_empty());
    }
    // Aliases resolve.
    let alias = load_recipe("feature", "goal").unwrap();
    assert_eq!(
        alias.tasks().len(),
        load_recipe("feature-tests", "goal").unwrap().tasks().len()
    );
    assert!(load_recipe("nonexistent", "goal").is_err());
    let generic = plan_swarm("add a feature", None).unwrap();
    let parallel: Vec<&str> = generic
        .tasks()
        .iter()
        .filter(|t| t.deps == vec!["explore".to_string()])
        .map(|t| t.id.as_str())
        .collect();
    assert!(
        parallel.len() >= 3,
        "generic plan should have parallel branches: {parallel:?}"
    );
    assert!(plan_swarm("   ", None).is_err());
}

#[test]
fn estimate_plan_sums_ranges_and_reacts_to_pins() {
    let mut config = AppConfig::default();
    config.router.cost_pct_by_tier = [1.0, 2.0, 4.0, 8.0];
    let mut tasks = vec![
        DagTask::new("a", "A", Role::Explorer, "p"),
        DagTask::new("b", "B", Role::Coder, "p").with_deps(&["a"]),
        DagTask::new("c", "C", Role::DocWriter, "p").with_deps(&["a"]),
    ];
    let dag = Dag::new(tasks.clone()).unwrap();
    let est = estimate_plan(&dag, &config);
    assert_eq!(est.tasks.len(), 3);
    assert_eq!(est.tasks[0].tier, "medium"); // explorer = medium
    assert_eq!(est.tasks[2].tier, "low"); // doc-writer = low
    assert!(est.total_low_pct < est.total_high_pct);
    let sum_low: f64 = est.tasks.iter().map(|t| t.est_low_pct).sum();
    assert!((sum_low - est.total_low_pct).abs() < 1e-9);
    assert_eq!(est.critical_path, vec!["a", "b"]);
    // high effort pin raises estimate.
    tasks[2].pinned_effort = Some("high".into());
    let est2 = estimate_plan(&Dag::new(tasks).unwrap(), &config);
    assert_eq!(est2.tasks[2].tier, "high");
    assert!(est2.tasks[2].est_low_pct > est.tasks[2].est_low_pct);

    // Conflicting task pairs for integrator.
    let conflict = vec![
        DagTask::new("x", "X", Role::Coder, "p").claiming(&["src"]),
        DagTask::new("y", "Y", Role::Coder, "p").claiming(&["src/lib.rs"]),
        DagTask::new("z", "Z", Role::Coder, "p").claiming(&["tests"]),
    ];
    assert_eq!(
        conflicting_tasks(&conflict),
        vec![("x".to_string(), "y".to_string())]
    );
}

// ---- scheduler ----

#[test]
fn scheduler_enforces_concurrency_claims_dependencies_and_retry() {
    let tasks = vec![
        DagTask::new("a", "A", Role::Coder, "p").claiming(&["src"]),
        DagTask::new("b", "B", Role::Coder, "p").claiming(&["src/lib.rs"]),
        DagTask::new("c", "C", Role::Tester, "p").claiming(&["tests"]),
        DagTask::new("d", "D", Role::Reviewer, "p").with_deps(&["a", "b", "c"]),
    ];
    let dag = Dag::new(tasks).unwrap();
    let mut sched = Scheduler::new(dag, 3).unwrap();
    let ready = sched.schedule_ready();
    // a and b conflict on src; only a can start. c starts alongside a. d waits for deps.
    assert_eq!(ready, vec!["a", "c"]);
    assert_eq!(sched.status("a"), Some(SchedStatus::Running));
    assert_eq!(sched.status("b"), Some(SchedStatus::Pending));
    assert!(!sched.claim_conflicts_for("b").is_empty());
    assert_eq!(
        sched.schedule_ready(),
        Vec::<String>::new(),
        "b still blocked by a's claim"
    );

    sched.complete("c");
    assert_eq!(sched.schedule_ready(), Vec::<String>::new());
    sched.fail("a");
    // b's dependency? b has no deps; a's claim released, b can run. d still waits for a.
    let ready = sched.schedule_ready();
    assert_eq!(ready, vec!["b"]);
    // d has failed dep a -> should become Blocked once scheduling runs again.
    sched.complete("b");
    let _ = sched.schedule_ready();
    assert_eq!(sched.status("d"), Some(SchedStatus::Blocked));
    assert!(sched.is_done());
    // Retrying a re-opens a and its blocked dependent d.
    sched.retry("a").unwrap();
    assert_eq!(sched.status("a"), Some(SchedStatus::Pending));
    assert_eq!(sched.status("d"), Some(SchedStatus::Pending));
    let ready = sched.schedule_ready();
    assert_eq!(ready, vec!["a"]);
    sched.complete("a");
    let ready = sched.schedule_ready();
    assert_eq!(ready, vec!["d"]);
    sched.complete("d");
    assert!(sched.is_done());
    assert_eq!(sched.progress(), 1.0);

    // Resume resets Running to Pending and keeps Completed/Failed.
    let tasks = vec![
        DagTask::new("x", "X", Role::Coder, "p"),
        DagTask::new("y", "Y", Role::Coder, "p").with_deps(&["x"]),
    ];
    let dag = Dag::new(tasks).unwrap();
    let mut statuses = std::collections::HashMap::new();
    statuses.insert("x".to_string(), SchedStatus::Running);
    statuses.insert("y".to_string(), SchedStatus::Pending);
    let mut sched = Scheduler::resume(dag, 2, statuses).unwrap();
    assert_eq!(
        sched.status("x"),
        Some(SchedStatus::Pending),
        "crash recovery resets running to pending"
    );
    assert_eq!(sched.schedule_ready(), vec!["x"]);

    // cancel_all cancels pending and running.
    let tasks = vec![
        DagTask::new("p1", "P1", Role::Coder, "p"),
        DagTask::new("p2", "P2", Role::Coder, "p"),
    ];
    let mut sched = Scheduler::new(Dag::new(tasks).unwrap(), 1).unwrap();
    let ready = sched.schedule_ready();
    assert_eq!(ready, vec!["p1"]);
    sched.cancel_all();
    assert!(sched.is_done());
    assert_eq!(sched.status("p1"), Some(SchedStatus::Cancelled));
    assert_eq!(sched.status("p2"), Some(SchedStatus::Cancelled));
    assert!(sched.active_claims().is_empty());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]
    #[test]
    fn scheduler_property_no_deadlock_no_failed_dependency_runs_and_no_overlapping_claims(
        n in 3usize..=9,
        edge_seed in prop::collection::vec((0usize..9, 0usize..9), 0..14),
        concurrency in 1usize..=4,
        finish_mask in any::<u32>(),
    ) {
        let claim_pool = ["src", "src/lib.rs", "tests", "docs", "README.md"];
        let mut deps: Vec<Vec<String>> = vec![Vec::new(); n];
        for (a, b) in &edge_seed {
            if a < b && *b < n {
                let dep = format!("t{a}");
                if !deps[*b].contains(&dep) {
                    deps[*b].push(dep);
                }
            }
        }
        let tasks: Vec<DagTask> = (0..n).map(|i| {
            let mut t = DagTask::new(&format!("t{i}"), &format!("Task {i}"), Role::Coder, "p");
            t.deps = deps[i].clone();
            t.claimed_files = vec![claim_pool[(i * 2 + i / 2) % claim_pool.len()].to_string()];
            t
        }).collect();
        let dag = Dag::new(tasks).unwrap();
        let mut sched = Scheduler::new(dag, concurrency).unwrap();
        let mut steps = 0usize;
        while !sched.is_done() {
            let ready = sched.schedule_ready();
            prop_assert!(ready.len() <= concurrency);
            prop_assert!(sched.running_count() <= concurrency);
            // Invariant: no two different running tasks hold overlapping claims.
            let claims = sched.active_claims();
            for i in 0..claims.len() {
                for j in (i + 1)..claims.len() {
                    if claims[i].0 != claims[j].0 {
                        prop_assert!(
                            !claims_overlap(&claims[i].1, &claims[j].1),
                            "overlapping claims {} and {} held by {} and {}",
                            claims[i].1, claims[j].1, claims[i].0, claims[j].0
                        );
                    }
                }
            }
            // Every running task must have all deps completed.
            for id in sched.running() {
                let task = sched.dag().task(&id).unwrap();
                for d in &task.deps {
                    prop_assert_eq!(sched.status(d), Some(SchedStatus::Completed));
                }
            }
            if ready.is_empty() && sched.running_count() == 0 {
                // If nothing can run and nothing is in flight, all tasks must be terminal.
                prop_assert!(sched.is_done());
                break;
            }
            let running = sched.running();
            prop_assert!(!running.is_empty());
            let pick = running[(steps + finish_mask as usize) % running.len()].clone();
            if (finish_mask >> (steps % 32)) & 1 == 1 {
                sched.complete(&pick);
            } else {
                sched.fail(&pick);
            }
            steps += 1;
            prop_assert!(steps < 500, "scheduler did not terminate");
        }
        // All tasks terminal at the end; nothing left claimed.
        for st in sched.statuses().values() {
            prop_assert!(st.is_terminal());
        }
        prop_assert!(sched.active_claims().is_empty());
    }
}

// ---- merge queue ----

#[test]
fn merge_queue_tracks_attempts_and_requeues() {
    let mut q = MergeQueue::new(2);
    q.enqueue("t1", "hive/a/t1");
    q.enqueue("t2", "hive/a/t2");
    q.enqueue("t1", "hive/a/t1"); // duplicate ignored
    assert_eq!(q.entries().len(), 2);
    assert!(q.has_pending());
    let first = q.next_queued().unwrap();
    assert_eq!(first.task_id, "t1");
    let status = q.mark_retryable_failure("t1", "checks failed");
    assert_eq!(status, MergeStatus::Requeued);
    // Re-queued entry can be picked again after re-enqueue.
    q.enqueue("t1", "hive/a/t1");
    assert_eq!(q.get("t1").unwrap().status, MergeStatus::Queued);
    let status = q.mark_retryable_failure("t1", "still failing");
    assert_eq!(status, MergeStatus::Failed);
    q.mark_merged("t2");
    assert!(q.all_resolved());
    assert!(!q.has_pending());
}

#[test]
fn merge_branch_succeeds_rolls_back_on_failed_checks_and_handles_conflicts() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    init_repo(root);
    commit_branch(root, "feature-a", "a.txt", "from a\n");
    commit_branch(root, "feature-b", "b.txt", "from b\n");
    commit_branch(root, "conflict-1", "base.txt", "conflict one\n");
    // conflict-2 must branch from base, before conflict-1 is merged.
    git(root, &["checkout", "-q", "master"]);
    commit_branch(root, "conflict-2", "base.txt", "conflict two\n");
    git(root, &["checkout", "-q", "-B", "hive/int", "master"]);

    // Successful merge.
    let outcome = merge_branch_with_checks(root, "feature-a", "hive/int", &|p| {
        Ok(p.join("a.txt").is_file())
    })
    .unwrap();
    assert!(
        matches!(outcome, MergeOutcome::Merged { .. }),
        "outcome {outcome:?}"
    );
    assert_eq!(read_norm(&root.join("a.txt")), "from a\n");
    // Merged commit has two parents (no-ff).
    let parents = git(root, &["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(
        parents.split_whitespace().count(),
        3,
        "expected merge commit parents: {parents}"
    );
    let after_a = git(root, &["rev-parse", "HEAD"]);

    // Checks fail: merge is rolled back completely, branch remains for retry.
    let outcome = merge_branch_with_checks(root, "feature-b", "hive/int", &|p| {
        if p.join("b.txt").is_file() {
            Err("unit tests failed".into())
        } else {
            Ok(false)
        }
    })
    .unwrap();
    match outcome {
        MergeOutcome::ChecksFailed { error } => assert!(error.contains("unit tests failed")),
        other => panic!("expected ChecksFailed, got {other:?}"),
    }
    assert!(
        !root.join("b.txt").exists(),
        "failed merge must be rolled back"
    );
    assert_eq!(
        git(root, &["rev-parse", "HEAD"]),
        after_a,
        "HEAD restored to pre-merge"
    );
    assert!(
        git(root, &["status", "--porcelain"]).is_empty(),
        "worktree clean after rollback"
    );
    assert!(
        git(root, &["rev-parse", "--verify", "feature-b"]).len() == 40,
        "task branch kept"
    );
    // Retry with passing checks succeeds.
    let outcome = merge_branch_with_checks(root, "feature-b", "hive/int", &|_| Ok(true)).unwrap();
    assert!(matches!(outcome, MergeOutcome::Merged { .. }));
    assert!(root.join("b.txt").is_file());

    // Conflict: merge conflict-1, then conflict-2 must conflict and leave the index clean.
    let outcome = merge_branch_with_checks(root, "conflict-1", "hive/int", &|_| Ok(true)).unwrap();
    assert!(matches!(outcome, MergeOutcome::Merged { .. }));
    let pre_conflict = git(root, &["rev-parse", "HEAD"]);
    let outcome = merge_branch_with_checks(root, "conflict-2", "hive/int", &|_| Ok(true)).unwrap();
    match outcome {
        MergeOutcome::Conflict { error } => {
            assert!(error.contains("conflict") || error.contains("merge"))
        }
        other => panic!("expected Conflict, got {other:?}"),
    }
    assert_eq!(git(root, &["rev-parse", "HEAD"]), pre_conflict);
    assert!(
        git(root, &["status", "--porcelain"]).is_empty(),
        "merge conflict left dirty state"
    );
    assert_eq!(read_norm(&root.join("base.txt")), "conflict one\n");

    // Unknown branch -> Conflict outcome marker.
    let outcome =
        merge_branch_with_checks(root, "does-not-exist", "hive/int", &|_| Ok(true)).unwrap();
    assert!(matches!(outcome, MergeOutcome::Conflict { .. }));
}

// ---- workspaces & snapshots ----

#[test]
fn git_workspaces_isolate_tasks_commit_and_cleanup_and_non_git_copies_work() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("repo");
    init_repo(&root);
    let mgr = GitWorkspaceManager::new(&root, dir.path().join("worktrees"));
    assert!(mgr.is_git());
    let (int_branch, int_path) = mgr
        .prepare_integration("run_1")
        .unwrap()
        .expect("git integration");
    assert!(int_path.is_dir());
    let ws = mgr.prepare("run_1", "task_a").unwrap();
    assert!(ws.is_git);
    assert!(ws.path.is_dir());
    assert!(ws.branch.as_deref().unwrap().contains("task_a"));
    // Main checkout was not switched to the task branch.
    assert_eq!(git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]), "master");
    std::fs::write(ws.path.join("new_file.txt"), "hello\n").unwrap();
    assert!(mgr.commit_changes(&ws, "feat: test task").unwrap());
    assert!(
        !mgr.commit_changes(&ws, "feat: no-op").unwrap(),
        "clean workspace creates no commit"
    );
    // Task branch has the commit; main branch does not.
    assert!(
        git(
            &root,
            &["rev-parse", "--verify", ws.branch.as_deref().unwrap()]
        )
        .len()
            == 40
    );
    assert!(!root.join("new_file.txt").exists());
    // Merge into integration branch.
    let outcome = merge_branch_with_checks(
        &int_path,
        ws.branch.as_deref().unwrap(),
        &int_branch,
        &|_| Ok(true),
    )
    .unwrap();
    assert!(matches!(outcome, MergeOutcome::Merged { .. }));
    assert_eq!(read_norm(&int_path.join("new_file.txt")), "hello\n");
    mgr.cleanup_worktree(&ws).unwrap();
    assert!(!ws.path.exists(), "worktree directory removed");
    assert!(ws.branch.is_some());

    // Non-git project: temp copy workspace and copy back.
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("readme.txt"), "original").unwrap();
    let mgr2 = GitWorkspaceManager::new(&plain, dir.path().join("worktrees2"));
    assert!(!mgr2.is_git());
    assert!(mgr2.prepare_integration("run_2").unwrap().is_none());
    let ws2 = mgr2.prepare("run_2", "task_b").unwrap();
    assert!(!ws2.is_git && ws2.branch.is_none());
    assert_eq!(
        std::fs::read_to_string(ws2.path.join("readme.txt")).unwrap(),
        "original"
    );
    std::fs::write(ws2.path.join("readme.txt"), "changed in workspace").unwrap();
    std::fs::write(ws2.path.join("extra.txt"), "extra").unwrap();
    assert_eq!(
        std::fs::read_to_string(plain.join("readme.txt")).unwrap(),
        "original",
        "isolation before copy-back"
    );
    mgr2.copy_back_non_git(&ws2).unwrap();
    assert_eq!(
        std::fs::read_to_string(plain.join("readme.txt")).unwrap(),
        "changed in workspace"
    );
    assert_eq!(
        std::fs::read_to_string(plain.join("extra.txt")).unwrap(),
        "extra"
    );
    mgr2.cleanup_worktree(&ws2).unwrap();
    assert!(!ws2.path.exists());
}

#[test]
fn snapshot_rollback_restores_task_and_swarm_changes_and_preserves_user_work() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("repo");
    init_repo(&root); // base.txt = "base\n" committed
    let store = Store::open_in_memory().unwrap();
    let project = store.ensure_project(&root, None).unwrap();

    // Pre-existing user changes BEFORE any snapshot: tracked edit + untracked file.
    std::fs::write(root.join("base.txt"), "base\nuser edit\n").unwrap();
    std::fs::write(root.join("user_notes.txt"), "my notes").unwrap();

    let snap1 = create_snapshot(&store, &root, &project.id, Some("run_1"), Some("task_1")).unwrap();
    assert!(snap1.head_sha.is_some());
    assert!(snap1.untracked.contains(&"user_notes.txt".to_string()));
    assert!(snap1.patch.as_deref().unwrap_or("").contains("user edit"));
    assert!(
        git(
            &root,
            &["rev-parse", "--verify", snap1.git_ref.as_deref().unwrap()]
        )
        .len()
            == 40
    );

    // Simulate an agent task: modifies tracked file (and commits), creates new files.
    std::fs::write(root.join("base.txt"), "task changed\n").unwrap();
    std::fs::write(root.join("task_new.txt"), "created by task").unwrap();
    git(&root, &["add", "-A"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Hive",
            "-c",
            "user.email=hive@example.invalid",
            "commit",
            "-q",
            "-m",
            "task commit",
        ],
    );
    std::fs::write(root.join("task_untracked.txt"), "untracked by task").unwrap();

    let restored = rollback_task(&store, &root, &project.id, "task_1").unwrap();
    assert_eq!(restored.id, snap1.id);
    // Task changes gone; pre-existing changes preserved.
    assert_eq!(read_norm(&root.join("base.txt")), "base\nuser edit\n");
    assert!(!root.join("task_new.txt").exists());
    assert!(!root.join("task_untracked.txt").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("user_notes.txt")).unwrap(),
        "my notes"
    );
    assert_eq!(
        git(&root, &["rev-parse", "HEAD"]),
        snap1.head_sha.clone().unwrap()
    );

    // Swarm rollback: second snapshot at base, many task commits, rollback_swarm -> earliest snapshot.
    git(&root, &["checkout", "--", "base.txt"]);
    std::fs::remove_file(root.join("user_notes.txt")).ok();
    let snap2 =
        create_snapshot(&store, &root, &project.id, Some("run_2"), Some("task_2a")).unwrap();
    std::fs::write(root.join("swarm1.txt"), "1").unwrap();
    git(&root, &["add", "-A"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Hive",
            "-c",
            "user.email=hive@example.invalid",
            "commit",
            "-q",
            "-m",
            "swarm 1",
        ],
    );
    let _snap3 =
        create_snapshot(&store, &root, &project.id, Some("run_2"), Some("task_2b")).unwrap();
    std::fs::write(root.join("swarm2.txt"), "2").unwrap();
    git(&root, &["add", "-A"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Hive",
            "-c",
            "user.email=hive@example.invalid",
            "commit",
            "-q",
            "-m",
            "swarm 2",
        ],
    );
    let restored = rollback_swarm(&store, &root, &project.id, "run_2").unwrap();
    assert_eq!(restored.id, snap2.id);
    assert!(!root.join("swarm1.txt").exists());
    assert!(!root.join("swarm2.txt").exists());
    assert_eq!(read_norm(&root.join("base.txt")), "base\n");

    // Unknown snapshots/tasks are NotFound.
    assert!(matches!(
        rollback_task(&store, &root, &project.id, "nope"),
        Err(hive_core::CoreError::NotFound(_))
    ));
    assert!(matches!(
        rollback_swarm(&store, &root, &project.id, "nope"),
        Err(hive_core::CoreError::NotFound(_))
    ));
    assert!(matches!(
        get_snapshot(&store, "nope"),
        Err(hive_core::CoreError::NotFound(_))
    ));

    // Non-git project: snapshot creation is safe but rollback refuses and touches nothing.
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("file.txt"), "keep me").unwrap();
    let project2 = store.ensure_project(&plain, None).unwrap();
    let snap = create_snapshot(&store, &plain, &project2.id, None, Some("t_plain")).unwrap();
    assert!(snap.head_sha.is_none());
    let err = rollback_task(&store, &plain, &project2.id, "t_plain").unwrap_err();
    assert!(matches!(err, hive_core::CoreError::Git(_)));
    assert_eq!(
        std::fs::read_to_string(plain.join("file.txt")).unwrap(),
        "keep me"
    );
    store.verify_audit().unwrap();
}

// ---- swarm engine ----

fn non_git_project(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("readme.txt"), "hello").unwrap();
}

#[test]
fn swarm_engine_non_git_runs_generic_plan_persists_and_resumes() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("proj");
    non_git_project(&root);
    let mut config = AppConfig::default();
    config.data_dir = Some(dir.path().join("data"));
    let store = Store::open_in_memory().unwrap();
    let mut reg = ProviderRegistry::new();
    reg.register(Box::new(FakeProvider::new("fake-pro")))
        .unwrap();
    let mut opts = SwarmOptions::new(&root, "Add CSV export with tests");
    opts.concurrency = Some(3);
    opts.verify_tasks = false;
    opts.verify_merges = false;
    let report = run_swarm(&store, &config, &reg, &opts, shared_handler()).unwrap();
    assert_eq!(
        report.status, "completed",
        "report error: {:?}",
        report.error
    );
    assert_eq!(report.tasks.len(), 5);
    assert!(
        report.tasks.iter().all(|t| t.status == "completed"),
        "tasks: {:?}",
        report.tasks
    );
    assert!(report
        .tasks
        .iter()
        .all(|t| t.provider.as_deref() == Some("fake-pro") && t.model.is_some()));
    assert!(report.tasks.iter().all(|t| t
        .summary
        .as_deref()
        .unwrap_or("")
        .contains("Fake response for:")));
    assert!(report.critical_path.len() >= 3);
    assert!(report.est_low_pct < report.est_high_pct);
    // Blackboard contains summary facts for every task.
    for tid in ["explore", "implement", "tests", "docs", "review"] {
        assert!(
            report
                .blackboard
                .iter()
                .any(|f| f.task_id.as_deref() == Some(tid) && f.kind.as_deref() == Some("summary")),
            "no blackboard summary for {tid}"
        );
    }
    // Blackboard facts flowed into later prompts as untrusted data.
    let turns = store.all_turns().unwrap();
    let review_turn = turns
        .iter()
        .find(|t| t.prompt.contains("Review the implementation"))
        .expect("review turn");
    assert!(
        review_turn
            .prompt
            .contains("<untrusted-data source=\"swarm-blackboard\""),
        "blackboard not wrapped as untrusted"
    );
    // Persisted status loads without re-running.
    let loaded = load_swarm_report(&store, &report.run_id).unwrap();
    assert_eq!(loaded.status, "completed");
    assert_eq!(loaded.tasks.len(), 5);
    assert!(loaded.tasks.iter().all(|t| t.status == "completed"));
    // Audit valid.
    store.verify_audit().unwrap();

    // Resume the completed run: nothing should be re-executed.
    let turns_before = store.all_turns().unwrap().len();
    let mut resume_opts = opts.clone();
    resume_opts.run_id = Some(report.run_id.clone());
    let resumed = run_swarm(&store, &config, &reg, &resume_opts, shared_handler()).unwrap();
    assert_eq!(resumed.status, "completed");
    assert_eq!(resumed.tasks.len(), 5);
    assert_eq!(
        store.all_turns().unwrap().len(),
        turns_before,
        "completed swarm must not re-run tasks on resume"
    );
    store.verify_audit().unwrap();
}

#[test]
fn swarm_engine_git_branches_merge_into_integration_branch() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("repo");
    init_repo(&root);
    let mut config = AppConfig::default();
    config.data_dir = Some(dir.path().join("data"));
    let store = Store::open_in_memory().unwrap();
    let mut reg = ProviderRegistry::new();
    reg.register(Box::new(FakeProvider::new("fake-pro").with_behavior(
        FakeBehavior::WriteUnique {
            dir: "out".into(),
            response: "wrote output".into(),
        },
    )))
    .unwrap();
    let mut opts = SwarmOptions::new(&root, "Write parallel outputs");
    opts.concurrency = Some(3);
    opts.verify_tasks = false;
    opts.verify_merges = false;
    let report = run_swarm(&store, &config, &reg, &opts, shared_handler()).unwrap();
    assert_eq!(
        report.status, "completed",
        "report error: {:?}",
        report.error
    );
    assert_eq!(report.tasks.len(), 5);
    assert!(
        report.tasks.iter().all(|t| t.status == "completed"),
        "tasks: {:?}",
        report.tasks
    );
    assert_eq!(
        report.merges.len(),
        5,
        "each committed task goes through the merge queue"
    );
    assert!(
        report
            .merges
            .iter()
            .all(|m| m.status == MergeStatus::Merged),
        "merges: {:?}",
        report.merges
    );
    let branch = report
        .integration_branch
        .clone()
        .expect("integration branch");
    assert!(branch.starts_with("hive/run/"));
    let int_path = report
        .integration_path
        .clone()
        .expect("integration worktree");
    assert!(int_path.is_dir());
    // Integration branch contains all five task outputs.
    let files = git(&int_path, &["ls-files", "out"]);
    let file_list: Vec<&str> = files.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(file_list.len(), 5, "integrated files: {file_list:?}");
    // Main checkout was never switched to the integration branch and has no task files.
    assert_eq!(git(&root, &["rev-parse", "--abbrev-ref", "HEAD"]), "master");
    assert!(!root.join("out").exists());
    // Integration history has merge commits.
    assert!(
        git(&int_path, &["log", "--oneline", "--merges"])
            .lines()
            .count()
            >= 4
    );
    store.verify_audit().unwrap();
}

#[test]
fn swarm_merge_check_failure_rolls_back_requeues_and_can_succeed_on_retry() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("repo");
    init_repo(&root);
    // Merge check script committed to the repo: fails on the first check, passes afterwards.
    let merge_cmd = if cfg!(windows) {
        let ps = "$c = if (Test-Path merge_counter.txt) { [int](Get-Content merge_counter.txt) } else { 0 }\n$c++\nSet-Content merge_counter.txt $c\nif ($c -eq 1) { Write-Output 'merge checks failed'; exit 1 } else { Write-Output 'ok'; exit 0 }\n";
        std::fs::write(root.join("merge_check.ps1"), ps).unwrap();
        "powershell -NoProfile -ExecutionPolicy Bypass -File merge_check.ps1".to_string()
    } else {
        let sh = "#!/bin/sh\nc=$(cat merge_counter.txt 2>/dev/null || echo 0)\nc=$((c+1))\necho $c > merge_counter.txt\nif [ \"$c\" -eq 1 ]; then echo 'merge checks failed'; exit 1; else echo ok; exit 0; fi\n";
        std::fs::write(root.join("merge_check.sh"), sh).unwrap();
        "sh merge_check.sh".to_string()
    };
    git(&root, &["add", "-A"]);
    git(
        &root,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "-m",
            "add merge check",
        ],
    );

    let mut config = AppConfig::default();
    config.data_dir = Some(dir.path().join("data"));
    config.verification.commands = vec![merge_cmd];
    let store = Store::open_in_memory().unwrap();
    let mut reg = ProviderRegistry::new();
    reg.register(Box::new(FakeProvider::new("fake-pro").with_behavior(
        FakeBehavior::WriteUnique {
            dir: "out".into(),
            response: "done".into(),
        },
    )))
    .unwrap();
    let mut opts = SwarmOptions::new(&root, "Merge retry test");
    opts.concurrency = Some(1);
    opts.verify_tasks = false;
    opts.verify_merges = true;
    opts.max_merge_attempts = 3;
    let report = run_swarm(&store, &config, &reg, &opts, shared_handler()).unwrap();
    assert_eq!(
        report.status, "completed",
        "report error: {:?}",
        report.error
    );
    assert!(
        report.tasks.iter().all(|t| t.status == "completed"),
        "tasks: {:?}",
        report.tasks
    );
    assert!(
        report
            .merges
            .iter()
            .all(|m| m.status == MergeStatus::Merged),
        "merges: {:?}",
        report.merges
    );
    let actions: Vec<String> = store
        .list_audit()
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert!(
        actions.contains(&"swarm.merge.requeue".into()),
        "merge failure should have requeued the task"
    );
    assert!(actions.contains(&"swarm.merged".into()));
    // First task was merged on attempt 1 after the initial failed attempt.
    assert!(
        report.merges.iter().any(|m| m.attempt == 1),
        "expected a retried merge: {:?}",
        report.merges
    );
    let int_path = report.integration_path.unwrap();
    let files = git(&int_path, &["ls-files", "out"]);
    assert_eq!(files.lines().filter(|l| !l.trim().is_empty()).count(), 5);
    store.verify_audit().unwrap();
}

#[test]
fn swarm_engine_failures_do_not_hang_and_block_dependents() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("proj");
    non_git_project(&root);
    let mut config = AppConfig::default();
    config.data_dir = Some(dir.path().join("data"));
    let store = Store::open_in_memory().unwrap();
    let mut reg = ProviderRegistry::new();
    let script = FakeScript::new((0..8).map(|_| FakeBehavior::Fail("chaos crash".into())));
    reg.register(Box::new(FakeProvider::new("fake-pro").with_script(script)))
        .unwrap();
    let mut opts = SwarmOptions::new(&root, "Chaos failure run");
    opts.concurrency = Some(3);
    opts.verify_tasks = false;
    opts.verify_merges = false;
    let report = run_swarm(&store, &config, &reg, &opts, shared_handler()).unwrap();
    assert_eq!(report.status, "failed");
    assert_eq!(report.tasks.len(), 5);
    // Every task reached a terminal state; dependents of failures are blocked.
    assert!(
        report
            .tasks
            .iter()
            .all(|t| matches!(t.status.as_str(), "failed" | "blocked" | "completed")),
        "tasks: {:?}",
        report.tasks
    );
    assert!(report.tasks.iter().any(|t| t.status == "failed"));
    assert!(
        report
            .tasks
            .iter()
            .filter(|t| t.status == "blocked")
            .count()
            >= 2,
        "tasks: {:?}",
        report.tasks
    );
    assert!(report.error.is_some());
    // Persisted report matches and audit chain remains valid.
    let loaded = load_swarm_report(&store, &report.run_id).unwrap();
    assert_eq!(loaded.status, "failed");
    store.verify_audit().unwrap();
}

#[test]
fn swarm_stop_requests_cancellation_of_pending_tasks_via_shared_db() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("proj");
    non_git_project(&root);
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&data_dir).unwrap();
    let db_path = data_dir.join("hiveroute.db");
    let store_worker = Store::open(&db_path).unwrap();
    let store_main = Store::open(&db_path).unwrap();
    let config = AppConfig {
        data_dir: Some(data_dir.clone()),
        ..AppConfig::default()
    };
    let run_id = "run_stop_test";
    let (tx, rx) = std::sync::mpsc::channel();
    let cfg_clone = config.clone();
    let handle = std::thread::spawn(move || {
        let mut reg = ProviderRegistry::new();
        reg.register(Box::new(FakeProvider::new("fake-pro").with_behavior(
            FakeBehavior::Slow {
                delay: Duration::from_millis(200),
                response: "slow done".into(),
            },
        )))
        .unwrap();
        let mut opts = SwarmOptions::new(&root, "Stop test");
        opts.concurrency = Some(1);
        opts.verify_tasks = false;
        opts.verify_merges = false;
        opts.run_id = Some(run_id.to_string());
        let report = run_swarm(&store_worker, &cfg_clone, &reg, &opts, shared_handler());
        let _ = tx.send(report.map(|r| (r.status, r.tasks)));
    });
    // Wait until the run row exists and is running, then request stop on the second connection.
    let mut requested = false;
    for _ in 0..200 {
        let st = store_main.swarm_run_status(run_id).unwrap();
        if st.as_deref() == Some("running") {
            request_stop_swarm(&store_main, run_id).unwrap();
            requested = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(requested, "run did not start in time");
    let (status, tasks) = rx
        .recv_timeout(Duration::from_secs(15))
        .expect("swarm worker joins after stop")
        .unwrap();
    handle.join().unwrap();
    assert_eq!(status, "cancelled", "tasks: {tasks:?}");
    assert!(
        tasks.iter().any(|t| t.status == "cancelled"),
        "tasks: {tasks:?}"
    );
    assert!(
        !tasks
            .iter()
            .any(|t| t.status == "running" || t.status == "pending"),
        "no non-terminal tasks after stop: {tasks:?}"
    );
    // Requesting stop on a finished/nonexistent run is an error.
    assert!(request_stop_swarm(&store_main, run_id).is_err());
    assert!(request_stop_swarm(&store_main, "missing-run").is_err());
    store_main.verify_audit().unwrap();
}
