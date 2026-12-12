//! Apply user-facing direct command rules before the host shell is launched.
//! Rules match the submitted text. They are not a sandbox for programs the user runs.
use regex::RegexBuilder;
use serde_json::Value;

#[derive(Debug, PartialEq)]
pub(super) enum Decision {
    Blocked,
    Confirm,
    Run,
}

fn glob(pattern: &str, candidate: &str) -> bool {
    let pattern = pattern.trim().replace(":*", " *");
    let (optional_dir, pat) = pattern
        .strip_prefix("**/")
        .map_or(("", pattern.as_str()), |pat| ("(?:.*/)?", pat));
    let body = regex::escape(pat).replace(r"\*", ".*").replace(r"\?", ".");
    let expr = format!("^{optional_dir}{body}$");
    let Ok(regex) = RegexBuilder::new(&expr).case_insensitive(true).build() else {
        return false;
    };
    regex.is_match(candidate)
        || pattern
            .strip_suffix(" *")
            .is_some_and(|prefix| candidate.eq_ignore_ascii_case(prefix))
}

fn matches_rule(rule: &str, parts: &[String]) -> bool {
    let rule = rule.trim();
    let (tool, pattern) = rule
        .split_once('(')
        .and_then(|(tool, rest)| rest.strip_suffix(')').map(|arg| (tool, arg)))
        .unwrap_or((rule, "*"));
    match tool.trim().to_ascii_lowercase().as_str() {
        "*" | "bash" | "shell" | "powershell" | "cmd" | "shellcommand" => {
            parts.iter().any(|part| glob(pattern, part))
        }
        "read" | "write" | "edit" => {
            parts
                .iter()
                .flat_map(|part| part.split_whitespace())
                .any(|arg| {
                    let path = arg.rsplit('=').next().unwrap_or(arg).replace('\\', "/");
                    glob(pattern, &path)
                })
        }
        // Accept a plain command pattern as well as Bash(pattern).
        _ if !rule.contains('(') => parts.iter().any(|part| glob(rule, part)),
        _ => false,
    }
}

pub(super) fn decide(command: &str, shield: &str, rules: &Value) -> Decision {
    use Decision::*;
    if shield == "Plan" {
        return Blocked;
    }
    let parts: Vec<String> = command
        .split([';', '&', '|', '\n', '\r', '(', ')', '>', '<', '\x60'])
        .map(|part| part.replace(['\'', '"'], ""))
        .map(|part| part.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|part| !part.is_empty())
        .collect();
    let matches = |key: &str| {
        rules[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|rule| matches_rule(rule, &parts))
    };
    if matches("deny") {
        return Blocked;
    }
    let complex = parts.len() != 1
        || command.contains([
            ';', '&', '|', '\n', '\r', '(', ')', '>', '<', '\x60', '$', '%',
        ]);
    if matches("ask")
        || (shield == "Guarded" && (complex || !matches("allow")))
        || (complex && shield != "Full Auto")
    {
        Confirm
    } else {
        Run
    }
}

#[cfg(test)]
mod tests {
    use super::{Decision::*, decide};
    use serde_json::json;

    #[test]
    fn deny_wins_over_ask_allow_and_full_auto() {
        let rules = json!({
            "deny": ["Bash(echo blocked*)", "Read(**/.env)", "Read(**/.env.*)"],
            "ask": ["Bash(echo review*)"],
            "allow": ["Bash(echo *)"]
        });
        for shield in ["Guarded", "Balanced", "Full Auto"] {
            for input in [
                "echo blocked",
                "echo 'blocked'",
                "echo safe && ECHO   blocked",
                "cat .env",
                "cat ./path/.env.local",
                "type folder\\.env",
                "echo ok < .env",
            ] {
                assert_eq!(decide(input, shield, &rules), Blocked, "{input} {shield}");
            }
            assert_eq!(decide("echo review", shield, &rules), Confirm);
            assert_eq!(decide("echo ok", shield, &rules), Run);
        }
        assert_eq!(decide("echo ok", "Plan", &rules), Blocked);
        assert_eq!(decide("other", "Guarded", &rules), Confirm);
        assert_eq!(decide("echo ok | other", "Balanced", &rules), Confirm);
    }
}
