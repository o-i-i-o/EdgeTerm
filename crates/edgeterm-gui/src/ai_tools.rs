//! Recognises agentic CLIs that hold the terminal for a whole session, ported
//! from `src/aiTools.ts`. Their command only returns when the user quits, so
//! tracking it like an ordinary command would keep the tab "running" forever.
//! A recognised session switches terminal activity to the assistant's turns.

const AI_CLIS: &[&str] = &[
    "claude",
    "codex",
    "gemini",
    "aider",
    "cursor-agent",
    "copilot",
    "amp",
    "opencode",
    "crush",
    "goose",
    "qwen",
    "droid",
    "openhands",
    "grok",
    "claude-code",
    "gemini-cli",
];

const PREFIXES: &[&str] = &[
    "sudo", "doas", "env", "command", "exec", "time", "nohup", "npx", "pnpx", "bunx", "uvx",
];

const ONE_SHOT_FLAGS: &[&str] = &[
    "-p",
    "--print",
    "--prompt",
    "-m",
    "--message",
    "-h",
    "--help",
    "-v",
    "-V",
    "--version",
];

const ONE_SHOT_SUBCOMMANDS: &[&str] = &[
    "exec",
    "run",
    "mcp",
    "update",
    "upgrade",
    "install",
    "uninstall",
    "doctor",
    "config",
    "login",
    "logout",
    "auth",
    "help",
    "version",
    "completion",
    "setup-token",
    "migrate-installer",
];

fn runner_second_word(name: &str) -> Option<&'static [&'static str]> {
    match name {
        "npm" => Some(&["exec"]),
        "pnpm" => Some(&["dlx", "exec"]),
        "yarn" => Some(&["dlx"]),
        "bun" => Some(&["x"]),
        "uv" => Some(&["run"]),
        "deno" => Some(&["run"]),
        _ => None,
    }
}

fn binary_name(token: &str) -> String {
    let base = token.rsplit(['/', '\\']).next().unwrap_or("");
    let lower = base.to_lowercase();
    for suffix in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stripped) = lower.strip_suffix(suffix) {
            return stripped.to_string();
        }
    }
    lower
}

fn is_assignment(token: &str) -> bool {
    let Some((name, _)) = token.split_once('=') else {
        return false;
    };
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

/// True when the command line starts an interactive session with one of the
/// agentic CLIs. `cd repo && claude` counts; a pipeline does not.
pub fn is_ai_session_command(command: &str) -> bool {
    let mut segment = String::new();
    let mut segments = Vec::new();
    let mut chars = command.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == ';' {
            segments.push(std::mem::take(&mut segment));
        } else if ch == '&' && chars.peek() == Some(&'&') {
            chars.next();
            segments.push(std::mem::take(&mut segment));
        } else if ch == '|' && chars.peek() == Some(&'|') {
            chars.next();
            segments.push(std::mem::take(&mut segment));
        } else {
            segment.push(ch);
        }
    }
    segments.push(segment);
    segments
        .iter()
        .filter(|segment| !segment.contains('|'))
        .any(|segment| starts_ai_session(segment))
}

fn starts_ai_session(segment: &str) -> bool {
    let tokens: Vec<&str> = segment.split_whitespace().collect();
    let mut index = 0usize;
    let mut prefixed = false;
    while index < tokens.len() {
        let token = tokens[index];
        if is_assignment(token) || (prefixed && token.starts_with('-')) {
            index += 1;
            continue;
        }
        let name = binary_name(token);
        if PREFIXES.contains(&name.as_str()) {
            index += 1;
            prefixed = true;
            continue;
        }
        if let Some(words) = runner_second_word(&name)
            && let Some(next) = tokens.get(index + 1)
            && words.contains(next)
        {
            index += 2;
            prefixed = true;
            continue;
        }
        break;
    }
    let Some(command_name) = tokens.get(index) else {
        return false;
    };
    let name = binary_name(command_name);
    if !AI_CLIS.contains(&name.as_str()) {
        return false;
    }
    let args = &tokens[index + 1..];
    if args.iter().any(|arg| ONE_SHOT_FLAGS.contains(arg)) {
        return false;
    }
    let first = args.iter().find(|arg| !arg.starts_with('-'));
    match first {
        None => true,
        Some(first) => !ONE_SHOT_SUBCOMMANDS.contains(first),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_interactive_ai_sessions() {
        for command in [
            "claude",
            "codex",
            "codex --model gpt-5",
            "claude --resume",
            "claude \"fix the failing test\"",
            "gemini",
            "aider",
            "cursor-agent",
            "/usr/local/bin/claude",
            "~/.claude/local/claude",
            "./codex",
            "claude.cmd",
            "ANTHROPIC_API_KEY=x claude",
            "sudo -E claude",
            "npx @anthropic-ai/claude-code",
            "pnpm dlx opencode",
            "cd ~/work/repo && claude",
        ] {
            assert!(is_ai_session_command(command), "should accept: {command}");
        }
    }

    #[test]
    fn rejects_one_shot_and_unrelated_commands() {
        for command in [
            "",
            "ls -la",
            "top",
            "git commit -m claude",
            "vim claude.ts",
            "claude -p 'summarise this'",
            "claude --print hello",
            "codex exec 'run the tests'",
            "claude mcp list",
            "claude --version",
            "cat notes.md | claude",
            "npx create-react-app claude",
        ] {
            assert!(!is_ai_session_command(command), "should reject: {command}");
        }
    }
}
