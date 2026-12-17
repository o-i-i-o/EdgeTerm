//! Command history suggestions ranked like the original IDE-style popup.

use std::collections::BTreeMap;

use edgeterm_core::model::CommandHistoryEntry;

pub const MAX_SUGGESTIONS: usize = 8;
const MIN_GAIN: usize = 3;
const MIN_INPUT: usize = 2;
const PREFIX_BONUS: i64 = 4_000_000_000_000_000;
const HOST_BONUS: i64 = 2_000_000_000_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSuggestion {
    pub command: String,
    pub match_start: usize,
}

pub fn suggest(entries: &[CommandHistoryEntry], input: &str, host: &str) -> Vec<CommandSuggestion> {
    if input.trim().chars().count() < MIN_INPUT {
        return Vec::new();
    }
    let mut by_command: BTreeMap<String, (i64, usize)> = BTreeMap::new();
    for entry in entries {
        if entry.command.len() < input.len() + MIN_GAIN {
            continue;
        }
        let Some(match_start) = entry.command.find(input) else {
            continue;
        };
        let score = (if match_start == 0 { PREFIX_BONUS } else { 0 })
            + (if entry.host == host { HOST_BONUS } else { 0 })
            + entry.last_used;
        let replace = match by_command.get(&entry.command) {
            Some((seen_score, _)) => score > *seen_score,
            None => true,
        };
        if replace {
            by_command.insert(entry.command.clone(), (score, match_start));
        }
    }
    let mut ranked: Vec<(String, i64, usize)> = by_command
        .into_iter()
        .map(|(command, (score, match_start))| (command, score, match_start))
        .collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    ranked.truncate(MAX_SUGGESTIONS);
    ranked
        .into_iter()
        .map(|(command, _, match_start)| CommandSuggestion {
            command,
            match_start,
        })
        .collect()
}

/// Cleans text read from the prompt before storing it in command history.
pub fn clean_command(input: &str) -> Option<String> {
    let mut cut = input.len();
    if let Some(start) = input.find("   ") {
        let rest = &input[start..];
        if rest.chars().any(|ch| !ch.is_whitespace()) {
            cut = start;
        }
    }
    let command = input[..cut].trim_end();
    if command.is_empty() || command.starts_with(' ') || command.chars().count() > 500 {
        return None;
    }
    let commands = command
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .count();
    if commands > 1 {
        return None;
    }
    Some(command.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(command: &str, host: &str, last_used: i64) -> CommandHistoryEntry {
        CommandHistoryEntry {
            command: command.into(),
            host: host.into(),
            count: 1,
            last_used,
        }
    }

    #[test]
    fn suggestions_require_min_input_and_gain() {
        let entries = vec![entry("git status", "ssh:box", 10)];
        assert!(suggest(&entries, "g", "ssh:box").is_empty());
        assert!(suggest(&entries, "git stat", "ssh:box").is_empty());
        let results = suggest(&entries, "git", "ssh:box");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].command, "git status");
        assert_eq!(results[0].match_start, 0);
    }

    #[test]
    fn prefix_and_same_host_rank_higher_and_duplicates_dedupe() {
        let entries = vec![
            entry("echo hello", "ssh:a", 999),
            entry("docker ps", "ssh:b", 500),
            entry("docker ps", "ssh:other", 1),
            entry("git push origin", "ssh:b", 100),
        ];
        let results = suggest(&entries, "do", "ssh:b");
        assert_eq!(results[0].command, "docker ps");
        assert_eq!(results[0].match_start, 0);
        assert_eq!(results.len(), 1);
    }

    #[test]
    fn clean_command_strips_right_prompt_and_skips_leading_space_or_multiline() {
        assert_eq!(
            clean_command("cargo test   zsh-right-prompt"),
            Some("cargo test".into())
        );
        assert_eq!(clean_command(" ls"), None);
        assert_eq!(clean_command("echo one\necho two"), None);
        assert_eq!(clean_command("   "), None);
    }
}
