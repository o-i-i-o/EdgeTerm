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
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    use super::*;

    /// Keys passed indirectly through label helpers rather than string literals.
    const DYNAMIC_KEYS: &[&str] = &[
        // Settings enums rendered through `tr(value.label())`.
        "Left",
        "Right",
        "Bottom",
        "Session",
        "Filer",
        "Sender",
        "Dark",
        "Light",
        "Dark (serialX)",
        "Light (serialX)",
        "Timestamp + Line Number",
        "Line Number Only",
        "Timestamp Only",
        "No Gutter",
        "Block",
        "Underline",
        "Bar",
        "Fill",
        "Fit",
        "Tile",
        "Ask",
        "Allow",
        "Deny",
        // Sender formatting helpers.
        "Red",
        "Orange",
        "Yellow",
        "Green",
        "Teal",
        "Blue",
        "Purple",
        "Pink",
        "no line ending",
        "append \\n",
        "append \\r\\n",
        "SSH Sessions",
        "Telnet Sessions",
        "SFTP Sessions",
        "FTP Sessions",
        "Serial Sessions",
        "Shell Sessions",
        // File table sorting and summaries.
        "Name",
        "Size",
        "Modified",
        "folder",
        "file",
        "link",
        "folders",
        "files",
        "links",
        // Session panel sections.
        "SSH / Telnet Sessions",
        "(S)FTP Sessions",
        // File-session batch prompts.
        "A local folder named “{name}” already exists.",
        "A local file named “{name}” already exists.",
        "A remote folder named “{name}” already exists.",
        "A remote file named “{name}” already exists.",
        "Merge into local folder “{name}”? Existing files with the same names will be replaced.",
        "Merge into remote folder “{name}”? Existing files with the same names will be replaced.",
        "Replace local file “{name}”?",
        "Replace remote file “{name}”?",
        "{count} items already exist in the local folder: {names}.",
        "{count} items already exist in the remote folder: {names}.",
        "Files with the same names will be replaced and folders merged.",
        // Shortcut labels, hints and reserved-system-shortcut owners.
        "New Session",
        "Close Session",
        "Previous Session",
        "Next Session",
        "Split Right",
        "Split Down",
        "Previous Pane",
        "Next Pane",
        "Copy",
        "Paste",
        "Select All",
        "Find",
        "Find Next",
        "Clear Buffer",
        "Reveal Working Directory",
        "Toggle Session Panel",
        "Toggle Filer Panel",
        "Toggle Sender Panel",
        "Open the new-session dialog",
        "Close the current tab",
        "Select the tab on the left",
        "Select the tab on the right",
        "Open the current session's profile again in a pane to the right",
        "Open the current session's profile again in a pane below",
        "Focus the pane before this one",
        "Focus the pane after this one",
        "Copy the terminal selection",
        "Paste the clipboard into the terminal",
        "Select the whole terminal buffer",
        "Search the terminal buffer",
        "Jump to the next match",
        "Clear the screen and scrollback",
        "Point the Filer at the shell's directory",
        "Show or hide the left panel",
        "Show or hide the right panel",
        "Show or hide the bottom panel",
        "Cut",
        "Quit EdgeTerm",
        "Hide EdgeTerm",
        "Minimize",
    ];

    fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }

    fn parse_string_literal(src: &str, start: usize) -> Option<(String, usize)> {
        let bytes = src.as_bytes();
        if bytes.get(start) != Some(&b'"') {
            return None;
        }
        let mut index = start + 1;
        let mut output = String::new();
        while index < bytes.len() {
            let ch = src[index..].chars().next()?;
            index += ch.len_utf8();
            match ch {
                '"' => return Some((output, index)),
                '\\' => {
                    let escaped = src[index..].chars().next()?;
                    index += escaped.len_utf8();
                    match escaped {
                        'n' => output.push('\n'),
                        'r' => output.push('\r'),
                        't' => output.push('\t'),
                        '0' => output.push('\0'),
                        '\\' => output.push('\\'),
                        '"' => output.push('"'),
                        '\'' => output.push('\''),
                        'x' => {
                            let hex = src.get(index..index + 2)?;
                            output.push(char::from_u32(u32::from_str_radix(hex, 16).ok()?)?);
                            index += 2;
                        }
                        'u' => {
                            let rest = src.get(index..)?;
                            let rest = rest.strip_prefix('{')?;
                            let end = rest.find('}')?;
                            let code = u32::from_str_radix(&rest[..end], 16).ok()?;
                            output.push(char::from_u32(code)?);
                            index += end + 2;
                        }
                        '\n' => {
                            while src[index..].starts_with([' ', '\t', '\n', '\r']) {
                                index += src[index..].chars().next()?.len_utf8();
                            }
                        }
                        other => output.push(other),
                    }
                }
                other => output.push(other),
            }
        }
        None
    }

    fn skip_ws_and_comments(src: &str, mut index: usize) -> usize {
        let bytes = src.as_bytes();
        loop {
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if src[index..].starts_with("//") {
                index = src[index..]
                    .find('\n')
                    .map(|offset| index + offset + 1)
                    .unwrap_or(bytes.len());
            } else if src[index..].starts_with("/*") {
                let mut depth = 1usize;
                index += 2;
                while index < bytes.len() && depth > 0 {
                    if src[index..].starts_with("/*") {
                        depth += 1;
                        index += 2;
                    } else if src[index..].starts_with("*/") {
                        depth -= 1;
                        index += 2;
                    } else {
                        index += 1;
                    }
                }
            } else {
                break;
            }
        }
        index
    }

    /// Every literal first argument passed to `tr(...)` / `tr_with(...)`.
    fn scan_literal_keys(src: &str) -> Vec<String> {
        let bytes = src.as_bytes();
        let mut keys = Vec::new();
        let mut index = 0usize;
        while index < bytes.len() {
            if src[index..].starts_with("//") {
                index = skip_ws_and_comments(src, index);
                continue;
            }
            if src[index..].starts_with("/*") {
                index = skip_ws_and_comments(src, index);
                continue;
            }
            let ch = match src[index..].chars().next() {
                Some(ch) => ch,
                None => break,
            };
            if ch == '"' {
                if let Some((_, next)) = parse_string_literal(src, index) {
                    index = next;
                    continue;
                }
                index += 1;
                continue;
            }
            if (ch == 'r' || ch == 'b' || ch == 'c')
                && (src[index + ch.len_utf8()..].starts_with('"')
                    || src[index + ch.len_utf8()..].starts_with('#'))
            {
                let rest = &src[index + ch.len_utf8()..];
                let hashes = rest.chars().take_while(|c| *c == '#').count();
                let after_hashes = &rest[hashes..];
                if after_hashes.starts_with('"') {
                    let terminator = format!("\"{}", "#".repeat(hashes));
                    if let Some(end) = after_hashes[1..].find(&terminator) {
                        index += ch.len_utf8() + hashes + 1 + end + terminator.len();
                        continue;
                    }
                }
            }
            if ch == '\'' {
                // Skip character literals, including escaped quotes such as '\''.
                index += ch.len_utf8();
                if src[index..].starts_with('\\') {
                    index += 1;
                }
                if index < bytes.len() {
                    if let Some(c) = src[index..].chars().next() {
                        index += c.len_utf8();
                    }
                }
                if src[index..].starts_with('\'') {
                    index += 1;
                }
                continue;
            }
            if ch.is_ascii_alphabetic() || ch == '_' {
                let start = index;
                while index < bytes.len()
                    && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
                {
                    index += 1;
                }
                let ident = &src[start..index];
                if ident == "tr" || ident == "tr_with" {
                    let mut cursor = skip_ws_and_comments(src, index);
                    if src[cursor..].starts_with('(') {
                        cursor = skip_ws_and_comments(src, cursor + 1);
                        if src[cursor..].starts_with('"') {
                            if let Some((key, next)) = parse_string_literal(src, cursor) {
                                keys.push(key);
                                index = next;
                                continue;
                            }
                        }
                    }
                }
                continue;
            }
            index += ch.len_utf8();
        }
        keys
    }

    fn placeholders(text: &str) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let Some(close) = after.find('}') else {
                break;
            };
            let name = &after[..close];
            if !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                found.insert(name.to_string());
            }
            rest = &after[close + 1..];
        }
        found
    }

    fn load_locale_catalogs() -> BTreeMap<String, BTreeMap<String, String>> {
        let locales_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("locales");
        let mut catalogs = BTreeMap::new();
        let entries = std::fs::read_dir(&locales_dir).expect("locales directory");
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let code = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("locale file stem")
                .to_string();
            let raw = std::fs::read_to_string(&path).expect("read locale file");
            let value: serde_json::Value =
                serde_json::from_str(&raw).expect("locale file is valid JSON");
            let object = value.as_object().expect("locale root is an object");
            let label = object
                .get("@meta")
                .and_then(|meta| meta.get("label"))
                .and_then(|label| label.as_str())
                .unwrap_or_default()
                .trim()
                .to_string();
            assert!(
                !label.is_empty(),
                "locale {code} must define a non-empty @meta.label"
            );
            let mut catalog = BTreeMap::new();
            for (key, value) in object {
                if key == "@meta" {
                    continue;
                }
                let translation = value.as_str().unwrap_or_else(|| {
                    panic!("locale {code}: translation for {key:?} must be a string")
                });
                catalog.insert(key.clone(), translation.to_string());
            }
            assert!(!catalog.is_empty(), "locale {code} has no translations");
            catalogs.insert(code, catalog);
        }
        catalogs
    }

    #[test]
    fn translation_catalogs_cover_and_match_every_used_key() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);

        let mut used = BTreeSet::new();
        for path in &files {
            if path.file_name().and_then(|name| name.to_str()) == Some("i18n.rs") {
                continue;
            }
            let src = std::fs::read_to_string(path).expect("read source file");
            for key in scan_literal_keys(&src) {
                used.insert(key);
            }
        }
        for key in DYNAMIC_KEYS {
            used.insert((*key).to_string());
        }
        assert!(
            used.contains("Quit EdgeTerm?") && used.contains("Delete session?"),
            "i18n key scanner found too few keys; its Rust parsing is broken"
        );

        let catalogs = load_locale_catalogs();
        assert!(
            catalogs.contains_key("en"),
            "default locale en.json must exist"
        );

        for (code, catalog) in &catalogs {
            let missing: Vec<&str> = used
                .iter()
                .filter(|key| !catalog.contains_key(*key))
                .map(String::as_str)
                .collect();
            assert!(
                missing.is_empty(),
                "locale {code} is missing {} translation key(s): {missing:?}",
                missing.len()
            );

            let mismatched: Vec<&str> = catalog
                .iter()
                .filter(|(key, value)| placeholders(key) != placeholders(value))
                .map(|(key, _)| key.as_str())
                .collect();
            assert!(
                mismatched.is_empty(),
                "locale {code} has translation(s) whose placeholders differ from the key: {mismatched:?}"
            );
        }

        let master = &catalogs["en"];
        for (code, catalog) in &catalogs {
            if code == "en" {
                continue;
            }
            let only_in_en: Vec<&str> = master
                .keys()
                .filter(|key| !catalog.contains_key(*key))
                .map(String::as_str)
                .collect();
            let only_in_locale: Vec<&str> = catalog
                .keys()
                .filter(|key| !master.contains_key(*key))
                .map(String::as_str)
                .collect();
            assert!(
                only_in_en.is_empty() && only_in_locale.is_empty(),
                "locale {code} and en.json disagree: missing from {code} {only_in_en:?}, only in {code} {only_in_locale:?}"
            );
        }
    }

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
