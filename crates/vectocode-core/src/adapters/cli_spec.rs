//! Typed CLI invocation builders for `claude`, `agy`, and `codex`.
//! Enforces mutually exclusive flags (such as Codex `--approve-for-me` vs
//! `--sandbox`, and fresh `exec` vs `exec resume`) in the type system so
//! invalid flag combinations cannot be constructed.
use super::StreamRunRequest;
use super::catalog::{is_agy_orchestrator_model, is_safe_model_arg, strip_provider_prefix};
use super::connections::{
    RunFiles, agy_uses_stream_stdin, codex_settings_args, json_servers, pipe_prompt,
    prepare_agy_home, private_json,
};
use crate::connector_grants::Access;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

/// Tools explicitly denied in headless `agy` Plan mode so read-only inspection
/// works cleanly without allowing file writes or external MCP mutations.
pub const AGY_PLAN_DENIED_TOOLS: &[&str] = &[
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "sed_file",
    "notebook_edit",
    "delete_knowledge",
    "write_file",
    "edit_file",
    "call_mcp_tool",
    "mcp__*",
];

pub fn agy_plan_settings_json() -> String {
    serde_json::json!({
        "permissions": {
            "deny": AGY_PLAN_DENIED_TOOLS
        }
    })
    .to_string()
}

fn has_embedded_effort_suffix(clean_model: &str) -> bool {
    let lower = clean_model.to_ascii_lowercase();
    ["-none", "-low", "-medium", "-high", "-xhigh", "-max"]
        .iter()
        .any(|sfx| lower.ends_with(sfx))
}

fn normalized_effort(effort: &str) -> Option<String> {
    let eff = effort.trim().to_ascii_lowercase();
    matches!(eff.as_str(), "low" | "medium" | "high" | "xhigh" | "max").then_some(eff)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudePermissionMode {
    Plan,
    AcceptEdits,
    BypassPermissions,
    Default,
}

impl ClaudePermissionMode {
    pub fn from_shield(shield: &str) -> Self {
        match shield {
            "Plan" => Self::Plan,
            "Balanced" => Self::AcceptEdits,
            "Full Auto" => Self::BypassPermissions,
            _ => Self::Default,
        }
    }

    pub fn flag_value(self) -> Option<&'static str> {
        match self {
            Self::Plan => Some("plan"),
            Self::AcceptEdits => Some("acceptEdits"),
            Self::BypassPermissions => Some("bypassPermissions"),
            Self::Default => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaudeTransport {
    StreamJsonWarm,
    StreamJsonImages,
    PipedStdin,
    PositionalPrompt(String),
}

#[derive(Debug, Clone)]
pub struct ClaudeInvocation {
    pub permission: ClaudePermissionMode,
    pub strict_mcp: bool,
    pub disable_claudeai_mcp: bool,
    pub mcp_config_path: Option<PathBuf>,
    pub resume_session: Option<String>,
    pub append_system_prompt: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub transport: ClaudeTransport,
}

impl ClaudeInvocation {
    pub(super) fn from_request(
        req: &StreamRunRequest,
        access: &Access,
        session: Option<&str>,
        has_frames: bool,
        warm: bool,
    ) -> Result<(Self, Option<RunFiles>), String> {
        let base = &req.base;
        let strict_mcp = !access.inherit_cli
            || !access.servers.is_empty()
            || !access.enabled_native.is_empty()
            || !access.disabled_native.is_empty();
        let mut files = None;
        let mut mcp_config_path = None;
        if !access.servers.is_empty() || !access.enabled_native.is_empty() {
            let mut run = RunFiles::create(&req.state_dir)?;
            let path = run.path().join("mcp.json");
            let servers = json_servers(access, false)?;
            run.own_servers(&servers)?;
            private_json(&path, &servers)?;
            mcp_config_path = Some(path);
            files = Some(run);
        }
        let clean_model = strip_provider_prefix(&base.model);
        let model = is_safe_model_arg(clean_model).then(|| clean_model.to_string());
        let effort = normalized_effort(&base.effort);
        let append_system_prompt = if session.is_none() {
            req.system_prompt
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        } else {
            None
        };
        let transport = if warm {
            ClaudeTransport::StreamJsonWarm
        } else if has_frames {
            ClaudeTransport::StreamJsonImages
        } else if pipe_prompt(&base.prompt) {
            ClaudeTransport::PipedStdin
        } else {
            ClaudeTransport::PositionalPrompt(base.prompt.clone())
        };
        Ok((
            Self {
                permission: ClaudePermissionMode::from_shield(&base.shield_mode),
                strict_mcp,
                disable_claudeai_mcp: !access.inherit_cli,
                mcp_config_path,
                resume_session: session.map(str::to_string),
                append_system_prompt,
                model,
                effort,
                transport,
            },
            files,
        ))
    }

    pub fn apply(&self, cmd: &mut Command) {
        cmd.arg("-p");
        if matches!(self.transport, ClaudeTransport::StreamJsonWarm) {
            cmd.args(["--input-format", "stream-json"]);
        }
        cmd.args([
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ]);
        if let Some(pm) = self.permission.flag_value() {
            cmd.args(["--permission-mode", pm]);
        }
        if self.strict_mcp {
            cmd.arg("--strict-mcp-config");
        }
        if self.disable_claudeai_mcp {
            cmd.env("ENABLE_CLAUDEAI_MCP_SERVERS", "false");
        }
        if let Some(path) = &self.mcp_config_path {
            cmd.arg("--mcp-config").arg(path);
        }
        if let Some(sid) = &self.resume_session {
            cmd.args(["--resume", sid]);
        } else if let Some(sp) = &self.append_system_prompt {
            cmd.args(["--append-system-prompt", sp]);
        }
        if let Some(m) = &self.model {
            cmd.args(["--model", m]);
        }
        if let Some(eff) = &self.effort {
            cmd.args(["--effort", eff]);
        }
        match &self.transport {
            ClaudeTransport::StreamJsonWarm => {
                cmd.stdin(Stdio::piped());
            }
            ClaudeTransport::StreamJsonImages => {
                cmd.args(["--input-format", "stream-json", "--no-session-persistence"])
                    .stdin(Stdio::piped());
            }
            ClaudeTransport::PipedStdin => {
                cmd.stdin(Stdio::piped());
            }
            ClaudeTransport::PositionalPrompt(prompt) => {
                cmd.args(["--", prompt]);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgyPermissionMode {
    PlanReadOnly,
    AcceptEdits,
    Auto,
    Guarded,
}

impl AgyPermissionMode {
    pub fn from_shield(shield: &str) -> Self {
        match shield {
            "Plan" => Self::PlanReadOnly,
            "Balanced" => Self::AcceptEdits,
            "Full Auto" => Self::Auto,
            _ => Self::Guarded,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgyTransport {
    StreamJsonWarm,
    StreamJsonStdin,
    PrintFlag(String),
}

#[derive(Debug, Clone)]
pub struct AgyInvocation {
    pub permission: AgyPermissionMode,
    pub scoped_home: Option<PathBuf>,
    pub conversation_id: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub transport: AgyTransport,
}

impl AgyInvocation {
    pub(super) fn from_request(
        req: &StreamRunRequest,
        access: &Access,
        session: Option<&str>,
        home: &Path,
        warm: bool,
    ) -> Result<(Self, Option<RunFiles>), String> {
        let base = &req.base;
        let permission = AgyPermissionMode::from_shield(&base.shield_mode);
        // Fast path (zero temp files, zero HOME override) keeps signed-in OAuth
        // intact whenever Plan mode denies writes + MCP via `--settings` or
        // native CLI inheritance needs no custom/disabled MCP overrides.
        let fast_path = (permission == AgyPermissionMode::PlanReadOnly || access.inherit_cli)
            && access.servers.is_empty()
            && access.disabled_native.is_empty();
        let mut files = None;
        let mut scoped_home = None;
        if !fast_path {
            let mut run = RunFiles::create(&req.state_dir)?;
            let servers = json_servers(access, true)?;
            let agy_home = prepare_agy_home(run.path(), Some(home), access.inherit_cli)?;
            private_json(&agy_home.join(".gemini/config/mcp_config.json"), &servers)?;
            private_json(
                &agy_home.join(".gemini/antigravity/mcp_config.json"),
                &servers,
            )?;
            run.own_servers(&servers)?;
            scoped_home = Some(agy_home);
            files = Some(run);
        }
        let clean_model = strip_provider_prefix(&base.model);
        let model = is_safe_model_arg(clean_model).then(|| clean_model.to_string());
        let effort = normalized_effort(&base.effort).filter(|_| {
            !has_embedded_effort_suffix(clean_model) && !is_agy_orchestrator_model(clean_model)
        });
        let transport = if warm {
            AgyTransport::StreamJsonWarm
        } else if agy_uses_stream_stdin(&base.prompt) {
            AgyTransport::StreamJsonStdin
        } else {
            AgyTransport::PrintFlag(base.prompt.clone())
        };
        Ok((
            Self {
                permission,
                scoped_home,
                conversation_id: session.map(str::to_string),
                model,
                effort,
                transport,
            },
            files,
        ))
    }

    pub fn apply(&self, cmd: &mut Command) {
        if let Some(agy_home) = &self.scoped_home {
            cmd.env("HOME", agy_home)
                .env("USERPROFILE", agy_home)
                .env("GEMINI_CLI_HOME", agy_home);
        }
        if matches!(self.transport, AgyTransport::StreamJsonWarm) {
            cmd.args([
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
            ])
            .stdin(Stdio::piped());
        }
        match self.permission {
            AgyPermissionMode::PlanReadOnly => {
                // Headless `agy --mode plan` aborts read-only tool calls under request-review.
                // Run in auto mode with explicit write + MCP deny rules so read-only inspection
                // works while file mutations and MCP tool calls are natively blocked.
                cmd.args([
                    "--mode",
                    "auto",
                    "--disable-slash-commands",
                    "--settings",
                    &agy_plan_settings_json(),
                ]);
            }
            AgyPermissionMode::AcceptEdits => {
                cmd.args(["--mode", "accept-edits", "--disable-slash-commands"]);
            }
            AgyPermissionMode::Auto => {
                cmd.args(["--mode", "auto", "--disable-slash-commands"]);
            }
            AgyPermissionMode::Guarded => {
                cmd.arg("--disable-slash-commands");
            }
        }
        if let Some(sid) = &self.conversation_id {
            cmd.args(["--conversation", sid]);
        }
        if let Some(m) = &self.model {
            cmd.args(["--model", m]);
        }
        if let Some(eff) = &self.effort {
            cmd.args(["--effort", eff]);
        }
        match &self.transport {
            AgyTransport::StreamJsonWarm => {}
            AgyTransport::StreamJsonStdin => {
                cmd.args([
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                ])
                .stdin(Stdio::piped());
            }
            AgyTransport::PrintFlag(prompt) => {
                cmd.arg(format!("--print={prompt}"))
                    .args(["--output-format", "stream-json"]);
            }
        }
    }
}

/// Compile-time mutually exclusive Codex sandbox / approval policies.
/// `FreshApproveForMe` cannot emit `--sandbox`; `Resume*` cannot emit `--sandbox`
/// or `--approve-for-me` (which `codex exec resume` rejects).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexSandboxPolicy {
    FreshReadOnly,
    FreshWorkspaceWrite,
    FreshApproveForMe,
    ResumeReadOnly { session_id: String },
    ResumeWorkspaceWrite { session_id: String },
}

impl CodexSandboxPolicy {
    pub fn from_shield(shield: &str, session: Option<&str>) -> Self {
        match (shield, session) {
            ("Plan", Some(sid)) => Self::ResumeReadOnly {
                session_id: sid.to_string(),
            },
            ("Plan", None) => Self::FreshReadOnly,
            ("Full Auto", None) => Self::FreshApproveForMe,
            (_, Some(sid)) => Self::ResumeWorkspaceWrite {
                session_id: sid.to_string(),
            },
            (_, None) => Self::FreshWorkspaceWrite,
        }
    }

    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::ResumeReadOnly { session_id } | Self::ResumeWorkspaceWrite { session_id } => {
                Some(session_id.as_str())
            }
            Self::FreshReadOnly | Self::FreshWorkspaceWrite | Self::FreshApproveForMe => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CodexInvocation {
    pub sandbox: CodexSandboxPolicy,
    pub config_overrides: Vec<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub ephemeral: bool,
    pub prompt_via_stdin: bool,
    pub prompt: String,
}

impl CodexInvocation {
    pub fn from_request(
        req: &StreamRunRequest,
        access: &Access,
        session: Option<&str>,
        home: &Path,
        has_frames: bool,
    ) -> Result<Self, String> {
        let base = &req.base;
        let config_overrides = codex_settings_args(access, &base.cwd, home)?;
        let clean_model = strip_provider_prefix(&base.model);
        let model = is_safe_model_arg(clean_model).then(|| clean_model.to_string());
        let reasoning_effort = normalized_effort(&base.effort).map(|eff| {
            if eff == "max" {
                "xhigh".to_string()
            } else {
                eff
            }
        });
        Ok(Self {
            sandbox: CodexSandboxPolicy::from_shield(&base.shield_mode, session),
            config_overrides,
            model,
            reasoning_effort,
            ephemeral: has_frames,
            prompt_via_stdin: pipe_prompt(&base.prompt),
            prompt: base.prompt.clone(),
        })
    }

    pub(super) fn apply(
        &self,
        cmd: &mut Command,
        frames: Option<&super::images::ApprovedFrames>,
        state_dir: &Path,
    ) -> Result<Option<RunFiles>, String> {
        cmd.arg("exec");
        if self.sandbox.session_id().is_some() {
            cmd.arg("resume");
        }
        cmd.args(["--json", "--skip-git-repo-check"]);
        match &self.sandbox {
            CodexSandboxPolicy::FreshReadOnly => {
                cmd.args(["--sandbox", "read-only"]);
            }
            CodexSandboxPolicy::FreshWorkspaceWrite => {
                cmd.args(["--sandbox", "workspace-write"]);
            }
            CodexSandboxPolicy::FreshApproveForMe => {
                // --approve-for-me implies workspace-write and rejects --sandbox.
                cmd.arg("--approve-for-me");
            }
            CodexSandboxPolicy::ResumeReadOnly { .. } => {
                cmd.args(["-c", "sandbox_mode=\"read-only\""]);
            }
            CodexSandboxPolicy::ResumeWorkspaceWrite { .. } => {
                cmd.args(["-c", "sandbox_mode=\"workspace-write\""]);
            }
        }
        for override_kv in &self.config_overrides {
            cmd.args(["-c", override_kv]);
        }
        if let Some(m) = &self.model {
            cmd.args(["-m", m]);
        }
        if let Some(eff) = &self.reasoning_effort {
            cmd.args(["-c", &format!("model_reasoning_effort=\"{eff}\"")]);
        }
        let mut files = None;
        if let Some(frames) = frames {
            let dir = RunFiles::create(state_dir)?;
            if self.ephemeral {
                cmd.arg("--ephemeral");
            }
            frames.write_codex(dir.path(), cmd)?;
            files = Some(dir);
        }
        cmd.arg("--");
        if let Some(sid) = self.sandbox.session_id() {
            cmd.arg(sid);
        }
        if self.prompt_via_stdin {
            cmd.arg("-").stdin(Stdio::piped());
        } else {
            cmd.arg(&self.prompt);
        }
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::AdapterRunRequest;
    use serde_json::Value;

    fn sample_req(provider: &str, model: &str, shield: &str, effort: &str) -> StreamRunRequest {
        let dir = std::env::temp_dir().join(format!("vc-clispec-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        StreamRunRequest {
            base: AdapterRunRequest {
                provider: provider.into(),
                model: model.into(),
                effort: effort.into(),
                gear: "Quick".into(),
                shield_mode: shield.into(),
                prompt: "Inspect repo".into(),
                cwd: dir.clone(),
                connections: Ok(Access::default()),
                env_vars: vec![],
            },
            session_id: None,
            state_dir: dir.join("adapter-state"),
            local_endpoint_url: None,
            system_prompt: None,
            thread_id: None,
        }
    }

    fn cmd_args(cmd: &Command) -> Vec<String> {
        cmd.as_std()
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn codex_spec_enforces_mutual_exclusion_between_approve_for_me_and_sandbox() {
        let req = sample_req("codex", "codex:gpt-5-codex", "Full Auto", "max");
        let spec =
            CodexInvocation::from_request(&req, &Access::default(), None, &req.base.cwd, false)
                .unwrap();
        assert_eq!(spec.sandbox, CodexSandboxPolicy::FreshApproveForMe);
        let mut cmd = Command::new("codex");
        spec.apply(&mut cmd, None, &req.state_dir).unwrap();
        let args = cmd_args(&cmd);
        assert!(args.contains(&"--approve-for-me".to_string()));
        assert!(!args.contains(&"--sandbox".to_string()));
        assert!(args.contains(&"model_reasoning_effort=\"xhigh\"".to_string()));
        let _ = std::fs::remove_dir_all(&req.base.cwd);
    }

    #[test]
    fn agy_plan_spec_denies_write_and_mcp_tools_without_overriding_home() {
        let req = sample_req("agy", "agy:gemini-4-neon-high", "Plan", "high");
        let (spec, files) =
            AgyInvocation::from_request(&req, &Access::default(), None, &req.base.cwd, false)
                .unwrap();
        assert!(files.is_none());
        assert!(spec.scoped_home.is_none());
        assert_eq!(spec.permission, AgyPermissionMode::PlanReadOnly);
        let mut cmd = Command::new("agy");
        spec.apply(&mut cmd);
        let args = cmd_args(&cmd);
        let idx = args.iter().position(|a| a == "--settings").unwrap();
        let parsed: Value = serde_json::from_str(&args[idx + 1]).unwrap();
        assert!(parsed.get("mcpServers").is_none());
        let deny = parsed["permissions"]["deny"].as_array().unwrap();
        for tool in ["write_to_file", "edit_file", "call_mcp_tool", "mcp__*"] {
            assert!(
                deny.iter().any(|v| v == tool),
                "Plan mode must deny {tool}: {deny:?}"
            );
        }
        // Embedded -high effort suffix must not duplicate --effort
        assert!(!args.contains(&"--effort".to_string()));
        let _ = std::fs::remove_dir_all(&req.base.cwd);
    }

    #[test]
    fn agy_orchestrator_model_omits_standalone_effort_flag() {
        let req = sample_req(
            "agy",
            "agy:gemini-pro-orchestrator-neon",
            "Balanced",
            "high",
        );
        let (spec, _files) =
            AgyInvocation::from_request(&req, &Access::default(), None, &req.base.cwd, false)
                .unwrap();
        assert_eq!(spec.model.as_deref(), Some("gemini-pro-orchestrator-neon"));
        assert!(spec.effort.is_none());
        let _ = std::fs::remove_dir_all(&req.base.cwd);
    }
}
