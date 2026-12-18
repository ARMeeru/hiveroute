//! Security primitives for HiveRoute.
//!
//! * [`command_policy`] - deny / ask / allow decisions with compound-command,
//!   subshell, obfuscation and base64 analysis.
//! * [`paths`] - path containment that survives `..`, symlinks and Windows
//!   junctions.
//! * [`secrets`] - secret scanning, entropy checks and redaction.
//! * [`untrusted`] - delimited untrusted-content blocks for prompt-injection
//!   defence.
//! * [`network_policy`] - default-deny egress with host allowlists.
//! * [`audit`] - hash-chained, tamper-evident audit log.
//! * [`approval`] - session-scoped, risk- and time-limited approvals.

pub mod approval;
pub mod audit;
pub mod command_policy;
pub mod network_policy;
pub mod paths;
pub mod secrets;
pub mod untrusted;

pub use approval::{ApprovalSession, SessionGrant};
pub use audit::{verify_chain, AuditChain, AuditEntry, AuditError};
pub use command_policy::{CommandContext, CommandDecision, CommandPolicy, PolicyAction, RiskLevel};
pub use network_policy::{host_from_url, NetworkMode, NetworkPolicy};
pub use paths::{is_within, resolve_within, SecurityError};
pub use secrets::{
    contains_secret, mask_text, scan_text, shannon_entropy, SecretFinding, SecretKind,
};
pub use untrusted::{wrap_untrusted, UNTRUSTED_RULES};
