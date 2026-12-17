//! UI language and translations.
//!
//! Translations live in `locales/<code>.json` files and are loaded through the
//! `rust-i18n` framework. Adding a language only requires dropping a new locale
//! file (with an `@meta.label` display name) into the `locales` directory.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

mod backend {
    #![allow(unused_imports, unused_macros, missing_docs)]
    rust_i18n::i18n!("locales", fallback = "en");
}

const LANGUAGE_LABEL_KEY: &str = "@meta.label";
const DEFAULT_LANGUAGE: &str = "en";

/// A UI language discovered from the locale configuration files.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UiLanguage {
    code: String,
}

struct LanguageInfo {
    code: String,
    label: String,
}

static LANGUAGES: LazyLock<Vec<LanguageInfo>> = LazyLock::new(|| {
    let mut codes: Vec<String> = backend::_rust_i18n_available_locales()
        .into_iter()
        .map(|code| code.into_owned())
        .collect();
    codes.sort();
    // Keep the default language first in menus.
    if let Some(index) = codes.iter().position(|code| code == DEFAULT_LANGUAGE) {
        let default = codes.remove(index);
        codes.insert(0, default);
    }
    codes
        .into_iter()
        .map(|code| {
            let label = backend::_rust_i18n_try_translate(&code, LANGUAGE_LABEL_KEY)
                .map(|label| label.into_owned())
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| code.clone());
            LanguageInfo { code, label }
        })
        .collect()
});

impl UiLanguage {
    /// All languages available from the locale configuration files.
    pub fn all() -> Vec<Self> {
        LANGUAGES
            .iter()
            .map(|info| Self {
                code: info.code.clone(),
            })
            .collect()
    }

    /// Parses a configured language code, falling back to nothing when unknown.
    pub fn parse(value: &str) -> Option<Self> {
        let code = value.trim();
        if code.is_empty() {
            return None;
        }
        LANGUAGES
            .iter()
            .find(|info| info.code.eq_ignore_ascii_case(code))
            .map(|info| Self {
                code: info.code.clone(),
            })
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    /// Autonomous display name shown in the language menu.
    pub fn label(&self) -> &str {
        LANGUAGES
            .iter()
            .find(|info| info.code == self.code)
            .map(|info| info.label.as_str())
            .unwrap_or(&self.code)
    }

    fn default_language() -> Self {
        Self::parse(DEFAULT_LANGUAGE)
            .or_else(|| {
                LANGUAGES.first().map(|info| Self {
                    code: info.code.clone(),
                })
            })
            .unwrap_or_else(|| Self {
                code: DEFAULT_LANGUAGE.to_owned(),
            })
    }

    /// Detects the system language from the usual POSIX locale variables.
    pub fn detect() -> Self {
        for variable in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            let Ok(value) = std::env::var(variable) else {
                continue;
            };
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            let normalized = value
                .split('.')
                .next()
                .unwrap_or(value)
                .split('@')
                .next()
                .unwrap_or(value)
                .replace('_', "-")
                .to_ascii_lowercase();
            if let Some(language) = Self::parse(&normalized) {
                return language;
            }
            let primary = normalized.split('-').next().unwrap_or_default();
            if let Some(info) = LANGUAGES.iter().find(|info| {
                let code = info.code.to_ascii_lowercase();
                code == primary || code.split('-').next().is_some_and(|tag| tag == primary)
            }) {
                return Self {
                    code: info.code.clone(),
                };
            }
            return Self::default_language();
        }
        Self::default_language()
    }
}

static CURRENT: AtomicUsize = AtomicUsize::new(usize::MAX);

pub fn set_language(language: UiLanguage) {
    let index = LANGUAGES
        .iter()
        .position(|info| info.code == language.code)
        .unwrap_or(0);
    CURRENT.store(index, Ordering::Relaxed);
}

pub fn language() -> UiLanguage {
    let index = CURRENT.load(Ordering::Relaxed);
    if index == usize::MAX {
        let detected = UiLanguage::detect();
        set_language(detected.clone());
        return detected;
    }
    LANGUAGES
        .get(index)
        .map(|info| UiLanguage {
            code: info.code.clone(),
        })
        .unwrap_or_else(UiLanguage::default_language)
}

/// Translates `key` under the current language without interpolation.
pub fn tr(key: &str) -> String {
    translate(language(), key, &[])
}

/// Translates `key` and replaces `{name}` placeholders from `params`.
#[allow(dead_code)]
pub fn tr_with(key: &str, params: &[(&str, String)]) -> String {
    translate(language(), key, params)
}

/// Translates `key`, keeping unknown `{name}` placeholders intact.
pub fn translate(language: UiLanguage, key: &str, params: &[(&str, String)]) -> String {
    let mut text = backend::_rust_i18n_try_translate(language.code(), key)
        .map(|text| text.into_owned())
        .unwrap_or_else(|| key.to_owned());
    if !params.is_empty() {
        let mut output = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                break;
            };
            let name = &after[..close];
            let replacement = if !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                params
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.as_str())
            } else {
                None
            };
            match replacement {
                Some(value) => {
                    output.push_str(&rest[..open]);
                    output.push_str(value);
                    rest = &after[close + 1..];
                }
                None => {
                    output.push_str(&rest[..=open]);
                    rest = after;
                }
            }
        }
        output.push_str(rest);
        text = output;
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_zh_and_interpolates() {
        let zh = UiLanguage::parse("zh-CN").expect("zh-CN locale");
        assert_eq!(translate(zh.clone(), "Cancel", &[]), "取消");
        let missing = translate(zh.clone(), "Not a real key", &[]);
        assert_eq!(missing, "Not a real key");
        let sentence = translate(zh, "{count} selected", &[("count", "3".to_string())]);
        assert_eq!(sentence, "已选 3 项");
    }

    #[test]
    fn english_passes_keys_through() {
        let en = UiLanguage::parse("en").expect("en locale");
        assert_eq!(translate(en, "Cancel", &[]), "Cancel");
    }

    #[test]
    fn parses_language_codes() {
        assert_eq!(
            UiLanguage::parse("en").map(|l| l.code().to_owned()),
            Some("en".to_owned())
        );
        assert_eq!(
            UiLanguage::parse("zh-CN").map(|l| l.code().to_owned()),
            Some("zh-CN".to_owned())
        );
        assert_eq!(UiLanguage::parse("fr"), None);
    }

    #[test]
    fn lists_languages_from_locale_config() {
        let languages = UiLanguage::all();
        assert!(languages.len() >= 2);
        assert!(
            languages
                .iter()
                .any(|language| language.code() == "en" && language.label() == "English")
        );
        assert!(
            languages
                .iter()
                .any(|language| language.code() == "zh-CN" && language.label() == "简体中文")
        );
    }
}
