//! Network egress policy.
//!
//! Default is deny-all. An allowlist matches hosts case-insensitively, either
//! exactly (`example.com`) or as a subdomain wildcard (`*.example.com`, which
//! does not match the bare domain). Entries may pin a port (`example.com:443`);
//! without a port every port is allowed for that host.

use serde::{Deserialize, Serialize};

use crate::command_policy::PolicyAction;
use crate::paths::SecurityError;

/// How network access is decided.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkMode {
    /// No host may be reached.
    DenyAll,
    /// Only the listed hosts (optionally with ports) may be reached.
    Allowlist(Vec<String>),
}

/// A network egress policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkPolicy {
    pub mode: NetworkMode,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self::default_deny()
    }
}

impl NetworkPolicy {
    /// Deny every host.
    pub fn default_deny() -> Self {
        Self {
            mode: NetworkMode::DenyAll,
        }
    }

    /// Build a policy allowing exactly the given hosts.
    pub fn allowlist<I, S>(hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            mode: NetworkMode::Allowlist(hosts.into_iter().map(Into::into).collect()),
        }
    }

    /// Add hosts to the allowlist. A deny-all policy becomes an allowlist.
    pub fn allow_hosts<I, S>(&mut self, hosts: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let entries: Vec<String> = hosts.into_iter().map(Into::into).collect();
        let mode = std::mem::replace(&mut self.mode, NetworkMode::DenyAll);
        self.mode = match mode {
            NetworkMode::DenyAll => NetworkMode::Allowlist(entries),
            NetworkMode::Allowlist(mut list) => {
                list.extend(entries);
                NetworkMode::Allowlist(list)
            }
        };
    }

    /// Decide whether `host:port` may be reached.
    pub fn evaluate(&self, host: &str, port: u16) -> PolicyAction {
        let host = normalize_host(host);
        match &self.mode {
            NetworkMode::DenyAll => PolicyAction::Deny,
            NetworkMode::Allowlist(entries) => {
                if entries
                    .iter()
                    .any(|entry| entry_matches(entry, &host, port))
                {
                    PolicyAction::Allow
                } else {
                    PolicyAction::Deny
                }
            }
        }
    }
}

/// Extract `(host, port)` from an `http`/`https` URL.
///
/// `file:`, `ftp:`, relative references and malformed authorities are rejected.
pub fn host_from_url(url: &str) -> Result<(String, u16), SecurityError> {
    let invalid = || SecurityError::InvalidUrl {
        url: url.to_string(),
    };

    let trimmed = url.trim();
    let (scheme, rest) = trimmed.split_once("://").ok_or_else(invalid)?;
    let default_port = match scheme.to_lowercase().as_str() {
        "http" => 80u16,
        "https" => 443u16,
        _ => return Err(invalid()),
    };

    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .filter(|a| !a.is_empty())
        .ok_or_else(invalid)?;
    // Strip userinfo (`user:pass@host`).
    let authority = authority.rsplit('@').next().unwrap_or(authority);

    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        // IPv6 literal: [::1]:8080
        let (host, tail) = stripped.split_once(']').ok_or_else(invalid)?;
        let port = match tail.strip_prefix(':') {
            Some(p) if !p.is_empty() => p.parse::<u16>().map_err(|_| invalid())?,
            Some(_) => return Err(invalid()),
            None => default_port,
        };
        (host.to_string(), port)
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            (
                host.to_string(),
                port.parse::<u16>().map_err(|_| invalid())?,
            )
        } else {
            (authority.to_string(), default_port)
        }
    } else {
        (authority.to_string(), default_port)
    };

    if host.is_empty()
        || host
            .chars()
            .any(|c| c.is_whitespace() || c == '/' || c == '\\')
        || host.contains('@')
    {
        return Err(invalid());
    }

    Ok((host.to_lowercase(), port))
}

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_matches(['[', ']'])
        .trim_end_matches('.')
        .to_lowercase()
}

fn entry_matches(entry: &str, host: &str, port: u16) -> bool {
    let entry = entry.trim().to_lowercase();
    if entry.is_empty() {
        return false;
    }
    let (pattern, entry_port) = split_port(&entry);
    if let Some(p) = entry_port {
        if p != port {
            return false;
        }
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        let suffix = format!(".{suffix}");
        return host.len() > suffix.len() && host.ends_with(&suffix);
    }
    pattern == host
}

fn split_port(entry: &str) -> (&str, Option<u16>) {
    // IPv6 entries are written [::1]:8080.
    if entry.starts_with('[') {
        if let Some((host, tail)) = entry.split_once(']') {
            let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
            return (host.trim_start_matches('['), port);
        }
    }
    if let Some((host, port)) = entry.rsplit_once(':') {
        if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(port) = port.parse::<u16>() {
                return (host, Some(port));
            }
        }
    }
    (entry, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_deny_all() {
        let policy = NetworkPolicy::default_deny();
        assert_eq!(policy.evaluate("example.com", 443), PolicyAction::Deny);
        assert_eq!(policy.evaluate("localhost", 3000), PolicyAction::Deny);
        assert_eq!(policy.evaluate("127.0.0.1", 80), PolicyAction::Deny);
    }

    #[test]
    fn allowlist_matches_exact_host() {
        let policy = NetworkPolicy::allowlist(["example.com"]);
        assert_eq!(policy.evaluate("example.com", 443), PolicyAction::Allow);
        assert_eq!(policy.evaluate("other.com", 443), PolicyAction::Deny);
        // Bare domain is not covered by a wildcard entry.
        let wildcard = NetworkPolicy::allowlist(["*.example.com"]);
        assert_eq!(wildcard.evaluate("example.com", 443), PolicyAction::Deny);
    }

    #[test]
    fn wildcard_matches_subdomains_only() {
        let policy = NetworkPolicy::allowlist(["*.example.com"]);
        assert_eq!(policy.evaluate("api.example.com", 443), PolicyAction::Allow);
        assert_eq!(policy.evaluate("a.b.example.com", 443), PolicyAction::Allow);
        assert_eq!(policy.evaluate("notexample.com", 443), PolicyAction::Deny);
        assert_eq!(
            policy.evaluate("example.com.evil.com", 443),
            PolicyAction::Deny
        );
    }

    #[test]
    fn allowlist_respects_port_pinning() {
        let policy = NetworkPolicy::allowlist(["example.com:443"]);
        assert_eq!(policy.evaluate("example.com", 443), PolicyAction::Allow);
        assert_eq!(policy.evaluate("example.com", 80), PolicyAction::Deny);
    }

    #[test]
    fn host_matching_is_case_insensitive() {
        let policy = NetworkPolicy::allowlist(["API.Example.COM"]);
        assert_eq!(policy.evaluate("api.example.com", 443), PolicyAction::Allow);
        assert_eq!(
            policy.evaluate("Api.Example.Com.", 443),
            PolicyAction::Allow
        );
    }

    #[test]
    fn allow_hosts_extends_allowlist() {
        let mut policy = NetworkPolicy::default_deny();
        policy.allow_hosts(["localhost:3000"]);
        assert_eq!(policy.evaluate("localhost", 3000), PolicyAction::Allow);
        assert_eq!(policy.evaluate("localhost", 3001), PolicyAction::Deny);
        assert_eq!(policy.evaluate("127.0.0.1", 3000), PolicyAction::Deny);
    }

    #[test]
    fn parses_http_urls() {
        assert_eq!(
            host_from_url("https://example.com/path?q=1").unwrap(),
            ("example.com".to_string(), 443)
        );
        assert_eq!(
            host_from_url("http://example.com").unwrap(),
            ("example.com".to_string(), 80)
        );
        assert_eq!(
            host_from_url("https://user:pass@example.com:8443/x").unwrap(),
            ("example.com".to_string(), 8443)
        );
        assert_eq!(
            host_from_url("http://[::1]:8080/").unwrap(),
            ("::1".to_string(), 8080)
        );
    }

    #[test]
    fn rejects_malformed_and_non_http_urls() {
        for url in [
            "file:///etc/passwd",
            "ftp://example.com/x",
            "not a url",
            "https://",
            "http:///path",
            "https://exa mple.com",
        ] {
            assert!(host_from_url(url).is_err(), "expected error for {url:?}");
        }
    }
}
