//! Swarm orchestration: DAG, scheduler, workspaces, merge queue and engine.

pub mod dag;
pub mod engine;
pub mod merge_queue;
pub mod scheduler;
pub mod workspace;

pub use dag::{
    builtin_recipe_names, claims_overlap, conflicting_tasks, estimate_plan, generic_plan,
    load_recipe, plan_swarm, validate_dag, ClaimBook, Dag, DagTask, PlanTaskEstimate, Role,
    SwarmEstimate,
};
pub use engine::{
    load_swarm_report, request_stop_swarm, run_swarm, BlackboardFact, SwarmMergeResult,
    SwarmOptions, SwarmReport, SwarmTaskResult,
};
pub use merge_queue::{
    merge_branch_with_checks, MergeEntry, MergeOutcome, MergeQueue, MergeStatus,
};
pub use scheduler::{SchedStatus, Scheduler};
pub use workspace::{GitWorkspaceManager, TaskWorkspace};
