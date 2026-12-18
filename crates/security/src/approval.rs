//! Session-scoped approvals.
//!
//! When a human approves an `ask` decision they can grant it for the rest of
//! the session. A grant is scoped by:
//!
//! * a command pattern: an exact command, a prefix (matched at a word
//!   boundary, so `git push` covers `git push origin main` but not
//!   `git pushx`), or a trailing `*` wildcard (`npm *`),
//! * the maximum risk level it may cover,
//! * an expiry time.
//!
//! Expired grants are pruned whenever [`ApprovalSession::allows`] is called.
//! Matching is case-sensitive.

use crate::command_policy::{CommandContext, CommandPolicy, RiskLevel};

/// One approval granted for the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionGrant {
    pub pattern: String,
    pub risk: RiskLevel,
    pub granted_at_unix: u64,
    pub expires_at_unix: u64,
}

impl SessionGrant {
    fn matches(&self, command: &str) -> bool {
        if let Some(prefix) = self.pattern.strip_suffix('*') {
            return command.starts_with(prefix);
        }
        command == self.pattern
            || (command.starts_with(&self.pattern)
                && command
                    .as_bytes()
                    .get(self.pattern.len())
                    .is_some_and(|b| *b == b' '))
    }
}

/// All grants for one session.
#[derive(Debug, Clone, Default)]
pub struct ApprovalSession {
    grants: Vec<SessionGrant>,
}

impl ApprovalSession {
    pub fn new() -> Self {
        Self { grants: Vec::new() }
    }

    /// Grant approval for `pattern` up to `risk` for `duration_secs`.
    pub fn grant(
        &mut self,
        pattern: impl Into<String>,
        risk: RiskLevel,
        now_unix: u64,
        duration_secs: u64,
    ) -> SessionGrant {
        let grant = SessionGrant {
            pattern: pattern.into(),
            risk,
            granted_at_unix: now_unix,
            expires_at_unix: now_unix.saturating_add(duration_secs),
        };
        self.grants.push(grant.clone());
        grant
    }

    /// Return a matching, unexpired grant for `command_or_pattern`.
    ///
    /// The command's own risk is estimated with the default command policy; a
    /// grant never covers a command riskier than its `risk` field. Expired
    /// grants are removed first.
    pub fn allows(&mut self, command_or_pattern: &str, now_unix: u64) -> Option<&SessionGrant> {
        self.grants.retain(|grant| grant.expires_at_unix > now_unix);
        let risk = CommandPolicy::default_policy()
            .evaluate(command_or_pattern, &CommandContext::default())
            .risk;
        self.grants
            .iter()
            .find(|grant| grant.matches(command_or_pattern) && risk <= grant.risk)
    }

    /// Drop every grant (for example on context change or logout).
    pub fn revoke_all(&mut self) {
        self.grants.clear();
    }

    /// Current grants, including any that have expired but not yet been pruned.
    pub fn grants(&self) -> &[SessionGrant] {
        &self.grants
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_and_prefix_scope() {
        let mut session = ApprovalSession::new();
        session.grant("git push", RiskLevel::Network, 100, 3600);
        assert!(session.allows("git push", 101).is_some());
        assert!(session.allows("git push origin main", 101).is_some());
        // Prefix must end at a word boundary.
        assert!(session.allows("git pushx", 101).is_none());
        // Unrelated command.
        assert!(session.allows("git status", 101).is_none());
    }

    #[test]
    fn wildcard_scope() {
        let mut session = ApprovalSession::new();
        session.grant("npm *", RiskLevel::Network, 100, 3600);
        assert!(session.allows("npm install", 101).is_some());
        assert!(session.allows("npm publish", 101).is_some());
        assert!(session.allows("pnpm install", 101).is_none());
    }

    #[test]
    fn expiry_is_exclusive_and_prunes() {
        let mut session = ApprovalSession::new();
        session.grant("git push", RiskLevel::Network, 100, 10);
        assert!(session.allows("git push", 109).is_some());
        assert!(session.allows("git push", 110).is_none());
        assert!(
            session.grants().is_empty(),
            "expired grant should be pruned"
        );
    }

    #[test]
    fn risk_mismatch_is_rejected() {
        let mut session = ApprovalSession::new();
        session.grant("rm -rf build", RiskLevel::Read, 100, 3600);
        // rm is a write command, riskier than the grant.
        assert!(session.allows("rm -rf build", 101).is_none());
    }

    #[test]
    fn matching_grant_after_non_matching() {
        let mut session = ApprovalSession::new();
        session.grant("cargo test", RiskLevel::Read, 100, 3600);
        session.grant("git push", RiskLevel::Network, 100, 3600);
        assert!(session.allows("git push origin main", 101).is_some());
    }

    #[test]
    fn revoke_all_clears_grants() {
        let mut session = ApprovalSession::new();
        session.grant("git push", RiskLevel::Network, 100, 3600);
        session.revoke_all();
        assert!(session.allows("git push", 101).is_none());
    }

    #[test]
    fn grant_records_metadata() {
        let mut session = ApprovalSession::new();
        let grant = session.grant("cargo test", RiskLevel::Read, 500, 60);
        assert_eq!(grant.granted_at_unix, 500);
        assert_eq!(grant.expires_at_unix, 560);
        assert_eq!(grant.pattern, "cargo test");
    }
}
