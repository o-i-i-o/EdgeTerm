//! Sender command helpers: line units, scope chain, tag colours and repeat
//! formatting, ported from the original `senderUnits.ts`, `senderScope.ts`,
//! `senderColors.ts` and `senderSchedule.ts`.

use std::collections::HashSet;

use edgeterm_core::model::{CommandScope, LineEnding, SessionGroup, SessionKind, SessionProfile};

pub const SENDER_COLORS: [(&str, &str); 8] = [
    ("red", "Red"),
    ("orange", "Orange"),
    ("yellow", "Yellow"),
    ("green", "Green"),
    ("teal", "Teal"),
    ("blue", "Blue"),
    ("purple", "Purple"),
    ("pink", "Pink"),
];

/// The lines of the command box, including empty ones. A final newline
/// terminates the last line rather than starting another one.
pub fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<&str> = text
        .split('\n')
        .map(|line| line.trim_end_matches('\r'))
        .collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    lines
}

pub fn first_line(text: &str) -> String {
    split_lines(text)
        .into_iter()
        .find(|line| !line.trim().is_empty())
        .unwrap_or(text)
        .to_string()
}

pub fn ending_text(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::None => "",
        LineEnding::Lf => "\n",
        LineEnding::Crlf => "\r\n",
    }
}

pub fn ending_label(ending: LineEnding) -> &'static str {
    match ending {
        LineEnding::None => "no line ending",
        LineEnding::Lf => "append \\n",
        LineEnding::Crlf => "append \\r\\n",
    }
}

pub fn build_units(text: &str, ending: LineEnding) -> Vec<String> {
    let suffix = ending_text(ending);
    split_lines(text)
        .into_iter()
        .map(|line| format!("{line}{suffix}"))
        .collect()
}

pub fn kind_label(kind: SessionKind) -> &'static str {
    match kind {
        SessionKind::Ssh => "SSH Sessions",
        SessionKind::Telnet => "Telnet Sessions",
        SessionKind::Sftp => "SFTP Sessions",
        SessionKind::Ftp => "FTP Sessions",
        SessionKind::Serial => "Serial Sessions",
        SessionKind::Local => "Shell Sessions",
    }
}

fn group_category(kind: SessionKind) -> SessionKind {
    match kind {
        SessionKind::Sftp => SessionKind::Ftp,
        SessionKind::Telnet => SessionKind::Ssh,
        other => other,
    }
}

fn effective_parent_id(groups: &[SessionGroup], group: &SessionGroup) -> Option<String> {
    let parent_id = group.parent_id.as_deref()?;
    if parent_id == group.id {
        return None;
    }
    groups
        .iter()
        .find(|candidate| {
            candidate.id == parent_id
                && group_category(candidate.kind) == group_category(group.kind)
        })
        .map(|candidate| candidate.id.clone())
}

pub fn group_path(groups: &[SessionGroup], id: Option<&str>) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = id.map(str::to_string);
    while let Some(current) = cursor {
        if !seen.insert(current.clone()) {
            break;
        }
        let Some(group) = groups.iter().find(|group| group.id == current) else {
            break;
        };
        names.insert(0, group.name.clone());
        cursor = effective_parent_id(groups, group);
    }
    names
}

/// The scopes whose commands a tab sees, broadest first.
pub fn scope_chain(
    kind: Option<SessionKind>,
    profile_id: Option<&str>,
    profiles: &[SessionProfile],
    groups: &[SessionGroup],
) -> Vec<CommandScope> {
    let Some(kind) = kind else {
        return vec![CommandScope::Global];
    };
    let mut chain = vec![CommandScope::Global, CommandScope::Kind { kind }];
    let Some(profile) = profile_id.and_then(|id| profiles.iter().find(|p| p.id == id)) else {
        return chain;
    };
    let mut lineage = Vec::new();
    let mut seen = HashSet::new();
    let mut group_id = profile.group_id.clone().filter(|group_id| {
        groups.iter().any(|group| {
            group.id == *group_id && group_category(group.kind) == group_category(profile.kind)
        })
    });
    while let Some(id) = group_id {
        if !seen.insert(id.clone()) {
            break;
        }
        lineage.insert(0, CommandScope::Group { id: id.clone() });
        group_id = groups
            .iter()
            .find(|group| group.id == id)
            .and_then(|group| effective_parent_id(groups, group));
    }
    chain.extend(lineage);
    chain.push(CommandScope::Profile {
        id: profile.id.clone(),
    });
    chain
}

pub fn scope_key(scope: &CommandScope) -> String {
    match scope {
        CommandScope::Global => "global".into(),
        CommandScope::Kind { kind } => format!("kind:{kind:?}"),
        CommandScope::Group { id } => format!("group:{id}"),
        CommandScope::Profile { id } => format!("profile:{id}"),
    }
}

pub fn same_scope(a: &CommandScope, b: &CommandScope) -> bool {
    scope_key(a) == scope_key(b)
}

pub fn scope_label(
    scope: &CommandScope,
    profiles: &[SessionProfile],
    groups: &[SessionGroup],
) -> String {
    match scope {
        CommandScope::Global => crate::i18n::tr("Everywhere"),
        CommandScope::Kind { kind } => crate::i18n::tr(kind_label(*kind)),
        CommandScope::Group { id } => {
            let path = group_path(groups, Some(id));
            if path.is_empty() {
                crate::i18n::tr("Group")
            } else {
                crate::i18n::tr_with("Group “{name}”", &[("name", path.join(" / "))])
            }
        }
        CommandScope::Profile { id } => profiles
            .iter()
            .find(|profile| profile.id == *id)
            .map(|profile| {
                crate::i18n::tr_with("Session “{name}”", &[("name", profile.name.clone())])
            })
            .unwrap_or_else(|| crate::i18n::tr("Session")),
    }
}

/// The chain entry for a remembered scope level (profile, group, kind,
/// global), falling back to the nearest broader one.
pub fn scope_for_level<'a>(chain: &'a [CommandScope], level: &str) -> &'a CommandScope {
    let levels = ["profile", "group", "kind", "global"];
    let start = levels.iter().position(|entry| *entry == level).unwrap_or(3);
    for candidate in &levels[start..] {
        let matches: Vec<_> = chain
            .iter()
            .filter(|scope| {
                matches!(
                    (scope, *candidate),
                    (CommandScope::Profile { .. }, "profile")
                        | (CommandScope::Group { .. }, "group")
                        | (CommandScope::Kind { .. }, "kind")
                        | (CommandScope::Global, "global")
                )
            })
            .collect();
        if let Some(scope) = matches.last() {
            return scope;
        }
    }
    &chain[0]
}

pub fn level_of(scope: &CommandScope) -> &'static str {
    match scope {
        CommandScope::Global => "global",
        CommandScope::Kind { .. } => "kind",
        CommandScope::Group { .. } => "group",
        CommandScope::Profile { .. } => "profile",
    }
}

pub fn describe_every(seconds: u32) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let rest = seconds % 60;
    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(format!("{hours} h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes} min"));
    }
    if rest > 0 || parts.is_empty() {
        parts.push(format!("{rest} s"));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_keep_blank_lines_and_ending_per_line() {
        assert_eq!(
            build_units("ls\n\npwd\n", LineEnding::Lf),
            vec!["ls\n", "\n", "pwd\n"]
        );
        assert_eq!(
            build_units("a\r\nb", LineEnding::Crlf),
            vec!["a\r\n", "b\r\n"]
        );
        assert_eq!(build_units("a\nb", LineEnding::None), vec!["a", "b"]);
        assert_eq!(first_line("\n\nwhoami\nls"), "whoami");
    }

    #[test]
    fn scope_chain_lists_groups_outermost_first() {
        let profile = SessionProfile {
            id: "p1".into(),
            name: "web".into(),
            kind: SessionKind::Ssh,
            group_id: Some("g2".into()),
            ..Default::default()
        };
        let groups = vec![
            SessionGroup {
                id: "g1".into(),
                name: "prod".into(),
                kind: SessionKind::Ssh,
                parent_id: None,
            },
            SessionGroup {
                id: "g2".into(),
                name: "eu".into(),
                kind: SessionKind::Ssh,
                parent_id: Some("g1".into()),
            },
        ];
        let chain = scope_chain(Some(SessionKind::Ssh), Some("p1"), &[profile], &groups);
        let keys: Vec<String> = chain.iter().map(scope_key).collect();
        assert_eq!(
            keys,
            vec!["global", "kind:Ssh", "group:g1", "group:g2", "profile:p1"]
        );
        assert_eq!(
            scope_label(&chain[3], &[], &groups),
            crate::i18n::tr_with("Group “{name}”", &[("name", "prod / eu".to_string())])
        );
        assert_eq!(describe_every(90), "1 min 30 s");
    }

    #[test]
    fn scope_for_level_falls_back_to_broader_scope() {
        let chain = vec![
            CommandScope::Global,
            CommandScope::Kind {
                kind: SessionKind::Ssh,
            },
        ];
        assert!(same_scope(scope_for_level(&chain, "group"), &chain[1]));
        assert!(same_scope(scope_for_level(&chain, "profile"), &chain[1]));
        assert!(same_scope(scope_for_level(&chain, "global"), &chain[0]));
    }
}
