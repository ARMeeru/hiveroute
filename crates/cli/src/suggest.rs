//! "Suggest a feature" helper: opens the HiveRoute GitHub issue form in a browser.

use std::process::{Command, Stdio};

/// GitHub issue form for feature requests.
pub const FEATURE_REQUEST_URL: &str =
    "https://github.com/endeprys/hiveroute/issues/new?template=feature_request.yml";

const REPO_HOST_PATH: &str = "github.com/endeprys/hiveroute";

/// URL the `suggest` command should open.
pub fn suggestion_url() -> String {
    FEATURE_REQUEST_URL.to_string()
}

/// True when `url` is an https link to the HiveRoute repository (or below it).
///
/// Only a narrow, shell-safe character set is accepted so the URL can be handed to the
/// platform opener without quoting tricks.
pub fn is_allowed_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let allowed_prefix = rest == REPO_HOST_PATH
        || rest
            .strip_prefix(REPO_HOST_PATH)
            .map(|tail| tail.starts_with(['/', '?', '#']))
            .unwrap_or(false);
    allowed_prefix && has_safe_chars(url)
}

fn has_safe_chars(url: &str) -> bool {
    !url.is_empty()
        && url
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&()*+,;=".contains(c))
}

/// Open `url` in the default browser without waiting for it.
///
/// Rejects anything that is not an https HiveRoute link.
pub fn open_url(url: &str) -> Result<(), String> {
    if !is_allowed_url(url) {
        return Err(format!(
            "refusing to open URL {url}: only https links to \
             https://github.com/endeprys/hiveroute are allowed"
        ));
    }

    let mut command;
    #[cfg(windows)]
    {
        // `start` is a cmd builtin; the URL is quoted so `&` and friends stay literal.
        let quoted = format!("\"{url}\"");
        command = Command::new("cmd");
        command.args(["/C", "start", "", "/B", quoted.as_str()]);
    }
    #[cfg(target_os = "macos")]
    {
        command = Command::new("open");
        command.arg(url);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        command = Command::new("xdg-open");
        command.arg(url);
    }

    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("failed to open browser for {url}: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestion_url_points_at_the_issue_form() {
        let url = suggestion_url();
        assert_eq!(url, FEATURE_REQUEST_URL);
        assert!(url.starts_with("https://github.com/endeprys/hiveroute/"));
    }

    #[test]
    fn allows_hiveroute_https_urls() {
        assert!(is_allowed_url(FEATURE_REQUEST_URL));
        assert!(is_allowed_url("https://github.com/endeprys/hiveroute"));
        assert!(is_allowed_url(
            "https://github.com/endeprys/hiveroute/issues"
        ));
    }

    #[test]
    fn rejects_other_schemes_and_hosts() {
        assert!(!is_allowed_url(
            "http://github.com/endeprys/hiveroute/issues"
        ));
        assert!(!is_allowed_url(
            "javascript:alert(1)//https://github.com/endeprys/hiveroute"
        ));
        assert!(!is_allowed_url("https://evil.example/hiveroute"));
        assert!(!is_allowed_url(
            "https://github.com/endeprys/hiveroute-evil"
        ));
        assert!(!is_allowed_url("https://github.com/other/hiveroute/issues"));
        assert!(!is_allowed_url(""));
    }

    #[test]
    fn rejects_shell_metacharacters_outside_the_allowed_set() {
        assert!(!is_allowed_url(
            "https://github.com/endeprys/hiveroute/\"&calc&\""
        ));
        assert!(!is_allowed_url(
            "https://github.com/endeprys/hiveroute/%PATH%"
        ));
    }

    #[test]
    fn open_url_rejects_invalid_urls_without_spawning() {
        assert!(open_url("http://example.com").is_err());
        assert!(open_url("javascript:alert(1)").is_err());
        assert!(open_url("https://github.com/other/repo").is_err());
    }
}
