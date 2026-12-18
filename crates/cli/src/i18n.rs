//! Lightweight localization for the `hive` CLI and TUI.
//!
//! English stays the default. The active language is resolved once per process with the
//! precedence documented on [`resolve_lang`] and stored in a global atomic so the many
//! rendering helpers can read it without threading a parameter through every call.
//!
//! Machine-readable output (JSON, CSV, protocol bindings) never goes through this module.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

impl Lang {
    /// Parse a language tag case-insensitively. Accepts `en`, `ru` and regional variants
    /// such as `en-US`, `ru_RU` or `RU`.
    pub fn parse(raw: &str) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        let base = lower
            .split(['-', '_'])
            .next()
            .unwrap_or(lower.as_str())
            .trim();
        match base {
            "en" | "eng" | "english" => Some(Lang::En),
            "ru" | "rus" | "russian" => Some(Lang::Ru),
            _ => None,
        }
    }
}

static LANG: AtomicU8 = AtomicU8::new(0); // 0 = English, 1 = Russian
static PINNED: AtomicBool = AtomicBool::new(false);

fn store(lang: Lang) {
    LANG.store(
        match lang {
            Lang::En => 0,
            Lang::Ru => 1,
        },
        Ordering::Relaxed,
    );
}

/// Resolve a language from the three sources, in order: CLI flag, environment, config.
/// Unknown or missing values fall through to the next source; the default is English.
pub fn resolve_lang(cli: Option<&str>, config: Option<&str>, env: Option<&str>) -> Lang {
    cli.and_then(Lang::parse)
        .or_else(|| env.and_then(Lang::parse))
        .or_else(|| config.and_then(Lang::parse))
        .unwrap_or(Lang::En)
}

/// Currently active language.
pub fn lang() -> Lang {
    if LANG.load(Ordering::Relaxed) == 1 {
        Lang::Ru
    } else {
        Lang::En
    }
}

/// True when Russian is active.
pub fn is_ru() -> bool {
    lang() == Lang::Ru
}

/// Initialize from the global `--lang` flag (and `HIVE_LANG`, which clap already folds into
/// the flag when present). An explicit choice pins the language above `[ui] language`.
pub fn set_cli_lang(cli: Option<&str>) {
    let env = std::env::var("HIVE_LANG").ok();
    let explicit =
        cli.and_then(Lang::parse).is_some() || env.as_deref().and_then(Lang::parse).is_some();
    if explicit {
        store(resolve_lang(cli, None, env.as_deref()));
        PINNED.store(true, Ordering::Relaxed);
    }
}

/// Apply `[ui] language` from hive.toml unless the CLI flag or `HIVE_LANG` already chose.
pub fn set_config_lang(value: &str) {
    if PINNED.load(Ordering::Relaxed) {
        return;
    }
    if let Some(lang) = Lang::parse(value) {
        store(lang);
    }
}

/// Pick the English or Russian literal for the active language.
pub fn t(en: &'static str, ru: &'static str) -> &'static str {
    if is_ru() {
        ru
    } else {
        en
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_language_tags_case_insensitively() {
        assert_eq!(Lang::parse("en"), Some(Lang::En));
        assert_eq!(Lang::parse("RU"), Some(Lang::Ru));
        assert_eq!(Lang::parse("ru-RU"), Some(Lang::Ru));
        assert_eq!(Lang::parse("en_US"), Some(Lang::En));
        assert_eq!(Lang::parse("de"), None);
        assert_eq!(Lang::parse(""), None);
    }

    #[test]
    fn cli_wins_over_env_and_config() {
        assert_eq!(resolve_lang(Some("ru"), Some("en"), Some("en")), Lang::Ru);
        assert_eq!(resolve_lang(Some("en"), Some("ru"), Some("ru")), Lang::En);
    }

    #[test]
    fn env_wins_over_config() {
        assert_eq!(resolve_lang(None, Some("en"), Some("ru")), Lang::Ru);
        assert_eq!(resolve_lang(None, Some("ru"), Some("en")), Lang::En);
    }

    #[test]
    fn config_used_when_no_cli_or_env() {
        assert_eq!(resolve_lang(None, Some("ru"), None), Lang::Ru);
    }

    #[test]
    fn defaults_to_english() {
        assert_eq!(resolve_lang(None, None, None), Lang::En);
        assert_eq!(resolve_lang(Some("de"), Some("xx"), Some("")), Lang::En);
    }
}
