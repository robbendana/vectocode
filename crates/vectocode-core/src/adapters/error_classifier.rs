//! Honest, secret-masked CLI failure classification so users see the real
//! reason a provider CLI stopped and the exact action to fix it.
use crate::connector_grants::Access;
use crate::vault::SecretMasker;
use crate::workbench_atlas::redact_high_entropy;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliFailureKind {
    FlagConflict,
    AuthExpired,
    RateLimited,
    BinaryMissing,
    Timeout,
    EmptyOutput,
    ProcessError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliFailure {
    pub kind: CliFailureKind,
    pub message: String,
    /// When true, retrying a warm-pool failure via a cold one-shot spawn will
    /// fail identically and must be skipped.
    pub fatal_no_fallback: bool,
}

pub struct CliFailureClassifier;

impl CliFailureClassifier {
    /// Classifies a CLI failure from its exit status, stderr, and stdout using
    /// `SecretMasker` and high-entropy token redaction before surfacing text.
    pub fn classify(
        bin: &str,
        exit_code: Option<i32>,
        stderr: &str,
        stdout: &str,
        access: Option<&Access>,
        masker: &SecretMasker,
    ) -> CliFailure {
        let safe_stderr = sanitize(stderr, masker);
        let safe_stdout = sanitize(stdout, masker);
        let combined = if !safe_stderr.is_empty() && !safe_stdout.is_empty() {
            format!("{safe_stderr}\n{safe_stdout}")
        } else if !safe_stderr.is_empty() {
            safe_stderr.clone()
        } else {
            safe_stdout.clone()
        };
        let low = combined.to_ascii_lowercase();
        let detail = extract_headline(&safe_stderr)
            .or_else(|| extract_headline(&safe_stdout))
            .unwrap_or_default();

        if matches_flag_conflict(&low) {
            let msg = if detail.is_empty() {
                format!(
                    "The '{bin}' CLI rejected one of its launch flags. Update '{bin}' or check Settings → AI Plans & Usage."
                )
            } else {
                format!(
                    "The '{bin}' CLI rejected a launch flag: {detail}. Update '{bin}' or switch models."
                )
            };
            return CliFailure {
                kind: CliFailureKind::FlagConflict,
                message: msg,
                fatal_no_fallback: true,
            };
        }

        if matches_auth_error(&low) {
            let login_cmd = login_command_for(bin);
            let msg = if detail.is_empty() {
                format!(
                    "Your '{bin}' sign-in expired or is missing. Run '{login_cmd}' in Terminal, then try again."
                )
            } else {
                format!(
                    "Your '{bin}' sign-in needs attention: {detail}. Run '{login_cmd}' in Terminal, then try again."
                )
            };
            return CliFailure {
                kind: CliFailureKind::AuthExpired,
                message: msg,
                fatal_no_fallback: true,
            };
        }

        if matches_rate_limit(&low) {
            let msg = if detail.is_empty() {
                format!(
                    "The '{bin}' plan hit a rate or usage limit. Check Settings → AI Plans & Usage or switch to another model."
                )
            } else {
                format!(
                    "The '{bin}' plan hit a limit: {detail}. Check Settings → AI Plans & Usage or pick another model."
                )
            };
            return CliFailure {
                kind: CliFailureKind::RateLimited,
                message: msg,
                fatal_no_fallback: true,
            };
        }

        if matches_binary_missing(&low) {
            return CliFailure {
                kind: CliFailureKind::BinaryMissing,
                message: format!(
                    "VectoCode could not find the '{bin}' CLI on PATH. Install '{bin}' or pick another model."
                ),
                fatal_no_fallback: true,
            };
        }

        if matches_timeout(&low) {
            return CliFailure {
                kind: CliFailureKind::Timeout,
                message: format!(
                    "The '{bin}' CLI timed out before finishing. Try again or break the task into smaller steps."
                ),
                fatal_no_fallback: false,
            };
        }

        if combined.trim().is_empty() {
            if exit_code == Some(0) {
                return CliFailure {
                    kind: CliFailureKind::EmptyOutput,
                    message: format!(
                        "The '{bin}' CLI finished without returning a reply. Try sending your request again or switch models."
                    ),
                    fatal_no_fallback: false,
                };
            }
            let mut msg = match exit_code {
                Some(code) => format!("The '{bin}' CLI exited unexpectedly (code {code})."),
                None => format!("The '{bin}' CLI did not complete successfully."),
            };
            append_connection_hints(&mut msg, bin, access);
            return CliFailure {
                kind: CliFailureKind::ProcessError,
                message: msg,
                fatal_no_fallback: false,
            };
        }

        let mut msg = match exit_code {
            Some(code) if !detail.is_empty() => {
                format!("The '{bin}' CLI stopped (code {code}): {detail}")
            }
            _ if !detail.is_empty() => format!("The '{bin}' CLI stopped: {detail}"),
            Some(code) => format!("The '{bin}' CLI stopped unexpectedly (code {code})."),
            None => format!("The '{bin}' CLI did not complete successfully."),
        };
        append_tool_hints(&mut msg, access);
        CliFailure {
            kind: CliFailureKind::ProcessError,
            message: msg,
            fatal_no_fallback: false,
        }
    }

    /// Classifies an already-parsed CLI error message (for NDJSON `result.error` /
    /// warm-pool diagnostics).
    pub fn classify_error_text(bin: &str, text: &str, masker: &SecretMasker) -> CliFailure {
        Self::classify(bin, None, text, "", None, masker)
    }
}

fn sanitize(raw: &str, masker: &SecretMasker) -> String {
    let masked = masker.mask(raw.trim());
    redact_high_entropy(&masked)
}

fn extract_headline(text: &str) -> Option<String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| {
            !line.is_empty()
                && !line.starts_with("Usage:")
                && !line.starts_with("For more information")
                && !line.starts_with("at ")
        })?;
    let clean: String = line.chars().take(240).collect();
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn login_command_for(bin: &str) -> &'static str {
    match bin {
        "claude" => "claude login",
        "agy" => "agy login",
        "codex" => "codex login",
        _ => "login",
    }
}

fn matches_flag_conflict(low: &str) -> bool {
    [
        "cannot be used with",
        "unknown setting",
        "unknown option",
        "unexpected argument",
        "unrecognized flag",
        "unrecognized option",
        "flag provided but not defined",
        "invalid option",
        "--settings must be a json object",
    ]
    .iter()
    .any(|needle| low.contains(needle))
}

fn matches_auth_error(low: &str) -> bool {
    [
        "failed to authenticate",
        "oauth",
        "not authenticated",
        "unauthorized",
        "status 401",
        "http 401",
        "401 ",
        "token expired",
        "expired token",
        "invalid api key",
        "please log in",
        "login required",
        "sign in",
        "not logged in",
    ]
    .iter()
    .any(|needle| low.contains(needle))
}

fn matches_rate_limit(low: &str) -> bool {
    [
        "rate limit",
        "rate_limit",
        "too many requests",
        "status 429",
        "http 429",
        "429 ",
        "quota exceeded",
        "usage limit",
        "overloaded",
        "capacity",
    ]
    .iter()
    .any(|needle| low.contains(needle))
}

fn matches_binary_missing(low: &str) -> bool {
    [
        "enoent",
        "no such file or directory",
        "is not recognized as an internal or external command",
        "program not found",
        "command not found",
    ]
    .iter()
    .any(|needle| low.contains(needle))
}

fn matches_timeout(low: &str) -> bool {
    ["timed out", "timeout", "deadline exceeded"]
        .iter()
        .any(|needle| low.contains(needle))
}

fn append_connection_hints(message: &mut String, bin: &str, access: Option<&Access>) {
    if bin == "agy" {
        message.push_str(" Check that the Antigravity CLI is signed in.");
    } else {
        message.push_str(" Check the CLI connection.");
    }
    append_tool_hints(message, access);
}

fn append_tool_hints(message: &mut String, access: Option<&Access>) {
    if let Some(approved) = access {
        let mut names = approved
            .servers
            .keys()
            .chain(approved.enabled_native.iter())
            .peekable();
        if names.peek().is_some() {
            message.push_str(" Assigned tools may be offline.");
            if names.any(|name| name.eq_ignore_ascii_case("blender")) {
                message.push_str(" Check that Blender and its MCP bridge are running.");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_every_cli_failure_class_and_masks_secrets() {
        let masker = SecretMasker::new();
        masker.add_secret("super-secret-value-42");
        let dummy_key = ["sk", "ant", "abcdefghijklmnopqrstuv"].join("-");

        // 1) Flag conflict (fatal, never blames sign-in)
        let flag = CliFailureClassifier::classify(
            "codex",
            Some(2),
            "error: the argument '--sandbox <SANDBOX_MODE>' cannot be used with '--approve-for-me'",
            "",
            None,
            &masker,
        );
        assert_eq!(flag.kind, CliFailureKind::FlagConflict);
        assert!(flag.fatal_no_fallback);
        assert!(flag.message.contains("cannot be used with"));
        assert!(!flag.message.to_ascii_lowercase().contains("sign in"));

        // 2) Auth expired (fatal, masks secrets & gives exact login command)
        let auth = CliFailureClassifier::classify(
            "claude",
            Some(1),
            &format!(
                "Failed to authenticate OAuth token {dummy_key} for super-secret-value-42"
            ),
            "",
            None,
            &masker,
        );
        assert_eq!(auth.kind, CliFailureKind::AuthExpired);
        assert!(auth.fatal_no_fallback);
        assert!(auth.message.contains("claude login"));
        assert!(!auth.message.contains(&dummy_key));
        assert!(!auth.message.contains("super-secret-value-42"));

        // 3) Rate limited (fatal)
        let rate = CliFailureClassifier::classify(
            "agy",
            Some(1),
            "Error 429: rate limit exceeded for workspace",
            "",
            None,
            &masker,
        );
        assert_eq!(rate.kind, CliFailureKind::RateLimited);
        assert!(rate.fatal_no_fallback);
        assert!(rate.message.contains("AI Plans & Usage"));

        // 4) Missing binary (fatal)
        let missing = CliFailureClassifier::classify(
            "codex",
            Some(127),
            "'codex' is not recognized as an internal or external command",
            "",
            None,
            &masker,
        );
        assert_eq!(missing.kind, CliFailureKind::BinaryMissing);
        assert!(missing.fatal_no_fallback);
        assert!(missing.message.contains("PATH"));

        // 5) Timeout
        let timeout = CliFailureClassifier::classify(
            "claude",
            Some(124),
            "Request timed out waiting for upstream model",
            "",
            None,
            &masker,
        );
        assert_eq!(timeout.kind, CliFailureKind::Timeout);
        assert!(!timeout.fatal_no_fallback);
        assert!(timeout.message.contains("timed out"));

        // 6) Empty output on clean exit
        let empty = CliFailureClassifier::classify("agy", Some(0), "", "", None, &masker);
        assert_eq!(empty.kind, CliFailureKind::EmptyOutput);
        assert!(!empty.fatal_no_fallback);
        assert!(empty.message.contains("without returning a reply"));

        // 7) Process error surfaces sanitized real stderr line instead of blaming sign-in
        let proc_err = CliFailureClassifier::classify(
            "agy",
            Some(1),
            "Disk full while writing workspace cache super-secret-value-42",
            "",
            None,
            &masker,
        );
        assert_eq!(proc_err.kind, CliFailureKind::ProcessError);
        assert!(proc_err.message.contains("Disk full"));
        assert!(!proc_err.message.contains("super-secret-value-42"));
        assert!(!proc_err.message.contains("signed in"));
    }
}
