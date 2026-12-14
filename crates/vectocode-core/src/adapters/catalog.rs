//! Provider discovery, model catalog enrichment, context-window budgets,
//! local OpenAI-compatible endpoint probing, and `/doctor` diagnostics.
use super::is_test_adapter_mode;
use super::windows_shim::{
    build_std_cli_command, parse_semver_tuple, strip_std_env, vectocode_api_url, which_bin,
};
use crate::git::{git_version, is_git_repo};
use crate::settings::{ResolvedSettings, detect_system_ram};
use crate::vault::SecretVault;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrchestratorPresetInfo {
    pub preset: String,
    pub planner: String,
    pub executor: String,
    pub effort_managed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModel {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orchestrator: Option<OrchestratorPresetInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_efforts: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_vendor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub installed: bool,
    pub authenticated: bool,
    pub models: Vec<String>,
    pub model_items: Vec<ProviderModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_vendor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalEndpointInfo {
    pub name: String,
    pub url: String,
    pub reachable: bool,
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_items: Vec<ProviderModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing_kind: Option<String>,
    pub ram_recommendation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersSnapshot {
    pub providers: Vec<ProviderStatus>,
    pub local_endpoints: Vec<LocalEndpointInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    pub id: String,
    pub label: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub ok: bool,
    pub checks: Vec<DoctorCheck>,
}

impl DoctorReport {
    /// Optional offline packs never gate other speech sources or general health.
    /// This preflight only inspects local files. Verify runs the integrity check.
    pub fn with_voice_packs(mut self, data_dir: &Path) -> Self {
        let packs = crate::voice::packs::status(data_dir);
        for (key, name) in [
            ("whisper", "Whisper"),
            ("kokoro", "Kokoro"),
            ("piper", "Piper"),
            ("kitten", "Kitten"),
        ] {
            let pack = &packs[key];
            let ready = pack["ready"] == true;
            let detail = pack["detail"].as_str().unwrap_or_default();
            let state = if ready {
                "Installed"
            } else if pack["installed"] == true {
                "Needs verification"
            } else {
                "Not installed"
            };
            self.checks.push(DoctorCheck {
                id: format!("voice-{key}"),
                label: format!("Local speech · {name}"),
                status: if ready { "pass" } else { "warn" }.into(),
                detail: format!("{state}. {detail} Settings → Voice → Local speech → Local packs → Install or Verify."),
            });
        }
        self
    }
}

/// Checks if a URL is strictly localhost/loopback (SSRF guard for local model probing).
pub fn is_safe_local_endpoint_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// Computes plain-English local model RAM fit recommendation from detected host RAM.
pub fn ram_fit_recommendation(total_ram_gb: f64) -> String {
    if total_ram_gb <= 18.0 {
        format!(
            "Up to 4B quantized models recommended on {:.0} GB RAM",
            total_ram_gb.round()
        )
    } else if total_ram_gb <= 34.0 {
        format!(
            "Up to 8B-14B quantized models fit cleanly on {:.0} GB RAM",
            total_ram_gb.round()
        )
    } else {
        format!(
            "Up to 32B+ quantized models supported on {:.0} GB RAM",
            total_ram_gb.round()
        )
    }
}

/// Removes a leading provider prefix (`agy:`, `antigravity:`, `codex:`, `claude:`, `local:`, `ollama:`)
/// while preserving inner model version/tag colons such as `qwen2.5-coder:7b`.
pub fn strip_provider_prefix(model: &str) -> &str {
    let m = model.trim();
    for prefix in [
        "agy:",
        "antigravity:",
        "codex:",
        "claude:",
        "local:",
        "ollama:",
    ] {
        if m.len() > prefix.len()
            && m.get(..prefix.len())
                .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
        {
            return m[prefix.len()..].trim();
        }
    }
    m
}

pub(crate) fn is_safe_model_arg(clean_model: &str) -> bool {
    !clean_model.is_empty()
        && !clean_model.starts_with('-')
        && !clean_model.chars().any(char::is_whitespace)
}

pub fn is_agy_orchestrator_model(model: &str) -> bool {
    strip_provider_prefix(model)
        .to_ascii_lowercase()
        .contains("orchestrator")
}

fn push_unique_model_entry(out: &mut Vec<ProviderModel>, mut item: ProviderModel) {
    if item.id.is_empty() || out.iter().any(|m| m.id.eq_ignore_ascii_case(&item.id)) {
        return;
    }
    if item.label.trim().is_empty() {
        item.label = item.id.clone();
    } else {
        item.label = item.label.trim().to_string();
    }
    out.push(item);
}

fn split_known_provider_prefix(raw: &str) -> (Option<&str>, &str) {
    let trimmed = raw.trim();
    if let Some((prefix, rest)) = trimmed.split_once(':') {
        let low = prefix.trim().to_ascii_lowercase();
        let known = matches!(
            low.as_str(),
            "claude"
                | "agy"
                | "antigravity"
                | "codex"
                | "local"
                | "ollama"
                | "lmstudio"
                | "lm-studio"
                | "llamacpp"
                | "llama.cpp"
                | "vllm"
                | "localai"
                | "openrouter"
                | "vercel"
                | "gateway"
                | "together"
                | "litellm"
                | "openai"
                | "anthropic"
                | "gemini"
                | "google"
                | "deepseek"
                | "groq"
                | "xai"
                | "mistral"
        );
        if known && !rest.trim().is_empty() {
            return (Some(prefix.trim()), rest.trim());
        }
    }
    (None, trimmed)
}

/// Classifies a provider ID or prefixed model slug into its billing category:
/// `"subscription"`, `"api"`, `"gateway"`, or `"local"`.
pub fn infer_billing_kind(provider_or_slug: &str) -> &'static str {
    let trimmed = provider_or_slug.trim();
    let head = match split_known_provider_prefix(trimmed) {
        (Some(prefix), _) => prefix,
        (None, whole) => whole.split(':').next().unwrap_or(whole),
    };
    match head.to_ascii_lowercase().as_str() {
        "claude" | "agy" | "antigravity" | "codex" => "subscription",
        "openrouter" | "vercel" | "gateway" | "together" | "litellm" => "gateway",
        "local" | "ollama" | "lmstudio" | "lm-studio" | "llamacpp" | "llama.cpp" | "vllm"
        | "localai" => "local",
        "openai" | "anthropic" | "gemini" | "google" | "deepseek" | "groq" | "xai" | "mistral" => {
            "api"
        }
        _ => "api",
    }
}

/// Extracts the canonical upstream lab/vendor key (`"anthropic"`, `"openai"`, `"google"`,
/// `"deepseek"`, `"meta"`, `"qwen"`, `"mistral"`, `"xai"`) from aggregator, API, CLI, or local slugs.
pub fn infer_upstream_vendor(model_or_slug: &str) -> Option<&'static str> {
    let (prefix, rest) = split_known_provider_prefix(model_or_slug);
    let rest_low = rest.to_ascii_lowercase();

    // Aggregator / HuggingFace style `<vendor>/<model>` takes priority over gateway prefix.
    if let Some((org, model_part)) = rest_low.split_once('/') {
        let vendor = match org.trim() {
            "anthropic" => Some("anthropic"),
            "openai" => Some("openai"),
            "google" | "gemini" => Some("google"),
            "deepseek" | "deepseek-ai" => Some("deepseek"),
            "meta" | "meta-llama" => Some("meta"),
            "qwen" | "alibaba" => Some("qwen"),
            "mistral" | "mistralai" => Some("mistral"),
            "xai" | "x-ai" => Some("xai"),
            _ => None,
        };
        if vendor.is_some() {
            return vendor;
        }
        if let Some(inferred) = infer_vendor_from_stem(model_part) {
            return Some(inferred);
        }
    }

    if let Some(inferred) = infer_vendor_from_stem(&rest_low) {
        return Some(inferred);
    }

    match prefix.map(str::to_ascii_lowercase).as_deref() {
        Some("claude" | "anthropic") => Some("anthropic"),
        Some("codex" | "openai") => Some("openai"),
        Some("agy" | "antigravity" | "gemini" | "google") => Some("google"),
        Some("deepseek") => Some("deepseek"),
        Some("xai") => Some("xai"),
        Some("mistral") => Some("mistral"),
        _ => None,
    }
}

fn infer_vendor_from_stem(stem: &str) -> Option<&'static str> {
    let s = stem.trim().to_ascii_lowercase();
    let base = s.split(':').next().unwrap_or(&s);
    if base.starts_with("claude")
        || matches!(base, "opus" | "sonnet" | "haiku" | "fable")
    {
        Some("anthropic")
    } else if base.starts_with("gemini")
        || base.starts_with("gemma")
        || base.contains("orchestrator")
    {
        Some("google")
    } else if base.starts_with("gpt")
        || base.starts_with("chatgpt")
        || base.starts_with("codex")
        || base.starts_with("o1")
        || base.starts_with("o3")
        || base.starts_with("o4")
    {
        Some("openai")
    } else if base.starts_with("deepseek") {
        Some("deepseek")
    } else if base.starts_with("llama") || base.starts_with("codellama") {
        Some("meta")
    } else if base.starts_with("qwen") || base.starts_with("qwq") {
        Some("qwen")
    } else if base.starts_with("mistral")
        || base.starts_with("mixtral")
        || base.starts_with("codestral")
        || base.starts_with("devstral")
        || base.starts_with("ministral")
        || base.starts_with("pixtral")
    {
        Some("mistral")
    } else if base.starts_with("grok") {
        Some("xai")
    } else {
        None
    }
}

fn is_param_size_token(token: &str) -> Option<String> {
    let low = token.trim().to_ascii_lowercase();
    let core = low.strip_suffix('b')?;
    if core.is_empty() {
        return None;
    }
    if let Some((a, b)) = core.split_once('x') {
        if !a.is_empty()
            && !b.is_empty()
            && a.chars().all(|c| c.is_ascii_digit())
            && b.chars().all(|c| c.is_ascii_digit() || c == '.')
            && b.chars().any(|c| c.is_ascii_digit())
        {
            return Some(format!("{a}x{b}B"));
        }
        return None;
    }
    if core.chars().all(|c| c.is_ascii_digit() || c == '.')
        && core.chars().any(|c| c.is_ascii_digit())
        && !core.starts_with('.')
        && !core.ends_with('.')
    {
        return Some(format!("{}B", core));
    }
    None
}

fn detect_quant_token(token: &str) -> Option<&'static str> {
    let low = token.trim().to_ascii_lowercase();
    if low == "fp16" || low == "f16" {
        return Some("FP16");
    }
    if low == "bf16" {
        return Some("BF16");
    }
    if low == "fp8" || low == "f8" {
        return Some("FP8");
    }
    if low == "4bit" || low == "int4" || low.starts_with("q4") || low.starts_with("iq4") {
        return Some("Q4");
    }
    if low == "8bit" || low == "int8" || low.starts_with("q8") || low.starts_with("iq8") {
        return Some("Q8");
    }
    if low.starts_with("q6") || low.starts_with("iq6") {
        return Some("Q6");
    }
    if low.starts_with("q5") || low.starts_with("iq5") {
        return Some("Q5");
    }
    if low.starts_with("q3") || low.starts_with("iq3") {
        return Some("Q3");
    }
    if low.starts_with("q2") || low.starts_with("iq2") {
        return Some("Q2");
    }
    None
}

fn format_model_word(word: &str) -> String {
    let low = word.to_ascii_lowercase();
    match low.as_str() {
        "qwen" => "Qwen".into(),
        "qwq" => "QwQ".into(),
        "llama" => "Llama".into(),
        "codellama" => "CodeLlama".into(),
        "deepseek" => "DeepSeek".into(),
        "gpt" => "GPT".into(),
        "oss" => "OSS".into(),
        "glm" => "GLM".into(),
        "vl" => "VL".into(),
        "r1" => "R1".into(),
        "v2" => "V2".into(),
        "v3" => "V3".into(),
        "o1" => "o1".into(),
        "o3" => "o3".into(),
        "o4" => "o4".into(),
        "grok" => "Grok".into(),
        "claude" => "Claude".into(),
        "gemini" => "Gemini".into(),
        "gemma" => "Gemma".into(),
        "mistral" => "Mistral".into(),
        "mixtral" => "Mixtral".into(),
        "codestral" => "Codestral".into(),
        "devstral" => "Devstral".into(),
        "phi" => "Phi".into(),
        _ => {
            if low.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return low;
            }
            let mut chars = low.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        }
    }
}

fn split_alpha_version_token(raw: &str) -> Vec<String> {
    let bytes = raw.as_bytes();
    let mut alpha_len = 0usize;
    while alpha_len < bytes.len() && bytes[alpha_len].is_ascii_alphabetic() {
        alpha_len += 1;
    }
    if alpha_len >= 2
        && alpha_len < bytes.len()
        && bytes[alpha_len].is_ascii_digit()
        && bytes[alpha_len..]
            .iter()
            .all(|b| b.is_ascii_digit() || *b == b'.')
    {
        return vec![
            format_model_word(&raw[..alpha_len]),
            raw[alpha_len..].to_string(),
        ];
    }
    vec![format_model_word(raw)]
}

/// Humanizes a local runtime model tag (Ollama, LM Studio, llama.cpp, vLLM, LocalAI)
/// into a clean display label + `"32B · Q4 · Local"` role hint with `billing_kind = "local"`.
pub fn build_local_model(_runtime: &str, raw_id: &str) -> ProviderModel {
    let trimmed = raw_id.trim();
    let (_, without_prefix) = split_known_provider_prefix(trimmed);
    let model_ref = without_prefix
        .rsplit_once('/')
        .map(|(_, tail)| tail)
        .unwrap_or(without_prefix);
    let (base_part, tag_part) = match model_ref.split_once(':') {
        Some((b, t)) => (b, Some(t)),
        None => (model_ref, None),
    };

    let mut size: Option<String> = None;
    let mut quant: Option<&'static str> = None;

    if let Some(tag) = tag_part {
        for tok in tag.split('-').filter(|s| !s.is_empty()) {
            if size.is_none()
                && let Some(sz) = is_param_size_token(tok)
            {
                size = Some(sz);
                continue;
            }
            if quant.is_none()
                && let Some(q) = detect_quant_token(tok)
            {
                quant = Some(q);
            }
        }
    }

    let mut label_parts: Vec<String> = Vec::new();
    for tok in base_part.split(['-', '_']).filter(|s| !s.is_empty()) {
        let low = tok.to_ascii_lowercase();
        if let Some(sz) = is_param_size_token(&low) {
            if size.is_none() {
                size = Some(sz);
            }
            continue;
        }
        if let Some(q) = detect_quant_token(&low) {
            if quant.is_none() {
                quant = Some(q);
            }
            continue;
        }
        if matches!(
            low.as_str(),
            "instruct" | "chat" | "it" | "gguf" | "mlx" | "latest"
        ) {
            continue;
        }
        label_parts.extend(split_alpha_version_token(tok));
    }

    let label = if label_parts.is_empty() {
        trimmed.to_string()
    } else {
        label_parts.join(" ")
    };

    let mut role_parts: Vec<String> = Vec::new();
    if let Some(sz) = size {
        role_parts.push(sz);
    }
    if let Some(q) = quant {
        role_parts.push(q.to_string());
    }
    role_parts.push("Local".into());

    ProviderModel {
        id: trimmed.to_string(),
        label,
        role: Some(role_parts.join(" · ")),
        tier: Some("flagship".into()),
        orchestrator: None,
        supported_efforts: Some(Vec::new()),
        billing_kind: Some("local".into()),
        upstream_vendor: infer_upstream_vendor(trimmed).map(str::to_string),
    }
}

fn format_external_model_label(raw_slug: &str) -> String {
    let tail = raw_slug
        .rsplit_once('/')
        .map(|(_, t)| t)
        .unwrap_or(raw_slug)
        .trim();
    let low = tail.to_ascii_lowercase();
    if low.starts_with("claude-") {
        let normalized_dots = tail.replace('.', "-");
        let claude_label = format_claude_model_label(&normalized_dots);
        if claude_label != normalized_dots {
            return claude_label;
        }
    }
    if low.starts_with("gpt-") {
        let parts: Vec<&str> = tail.split('-').filter(|s| !s.is_empty()).collect();
        if parts.len() >= 2 {
            let mut out = format!("GPT-{}", parts[1]);
            for p in &parts[2..] {
                if p.eq_ignore_ascii_case("latest") {
                    continue;
                }
                out.push(' ');
                out.push_str(&format_model_word(p));
            }
            return out;
        }
    }
    let mut words = Vec::new();
    for tok in tail.split(['-', '_']).filter(|s| !s.is_empty()) {
        if tok.eq_ignore_ascii_case("latest") {
            continue;
        }
        if let Some(sz) = is_param_size_token(tok) {
            words.push(sz);
        } else {
            words.extend(split_alpha_version_token(tok));
        }
    }
    if words.is_empty() {
        tail.to_string()
    } else {
        words.join(" ")
    }
}

/// Enriches direct API (`openai:*`, `anthropic:*`, `gemini:*`, `deepseek:*`, `groq:*`,
/// `xai:*`, `mistral:*`), gateway aggregator (`openrouter:*`, `vercel:*`, `gateway:*`,
/// `together:*`, `litellm:*`), local, or subscription model slugs with clean labels,
/// `billing_kind`, and `upstream_vendor`.
pub fn build_external_model(slug: &str) -> ProviderModel {
    let trimmed = slug.trim();
    let billing = infer_billing_kind(trimmed);
    if billing == "local" {
        return build_local_model("Local", trimmed);
    }
    let (prefix, rest) = split_known_provider_prefix(trimmed);
    let prefix_low = prefix.map(str::to_ascii_lowercase);
    if billing == "subscription" {
        return match prefix_low.as_deref() {
            Some("claude") => build_claude_model(trimmed.to_string(), format_claude_model_label(rest)),
            Some("agy" | "antigravity") => {
                build_agy_model(trimmed.to_string(), format_external_model_label(rest))
            }
            Some("codex") => build_codex_model(rest, None),
            _ => build_claude_model(trimmed.to_string(), format_external_model_label(rest)),
        };
    }

    let upstream_vendor = infer_upstream_vendor(trimmed).map(str::to_string);
    let label = format_external_model_label(rest);
    let role = if billing == "gateway" {
        let via = match prefix_low.as_deref() {
            Some("openrouter") => "OpenRouter",
            Some("vercel") => "Vercel",
            Some("together") => "Together",
            Some("litellm") => "LiteLLM",
            _ => "Gateway",
        };
        Some(format!("via {via}"))
    } else {
        Some("Direct API".into())
    };

    ProviderModel {
        id: trimmed.to_string(),
        label,
        role,
        tier: Some("flagship".into()),
        orchestrator: None,
        supported_efforts: None,
        billing_kind: Some(billing.into()),
        upstream_vendor,
    }
}

fn build_agy_model(id: String, label: String) -> ProviderModel {
    let bare = strip_provider_prefix(&id).to_ascii_lowercase();
    let low_label = label.to_ascii_lowercase();
    let upstream_vendor = infer_upstream_vendor(&id).map(str::to_string);
    if is_agy_orchestrator_model(&bare) {
        let (preset, planner) = if bare.contains("neon") || low_label.contains("neon") {
            ("neon", "Gemini 4 Neon")
        } else if bare.contains("argon") || low_label.contains("argon") {
            ("argon", "Gemini 4 Argon")
        } else {
            ("carbon", "Gemini 4 Carbon")
        };
        let executor = "Gemini 4 Hydrogen";
        return ProviderModel {
            id,
            label,
            role: Some(format!("Plans with {planner} · executes with {executor}")),
            tier: Some("orchestrator".into()),
            orchestrator: Some(OrchestratorPresetInfo {
                preset: preset.into(),
                planner: planner.into(),
                executor: executor.into(),
                effort_managed: true,
            }),
            supported_efforts: Some(Vec::new()),
            billing_kind: Some("subscription".into()),
            upstream_vendor: Some("google".into()),
        };
    }

    let (role, tier) = if bare.starts_with("gemini-4-neon") {
        (Some("Flagship reasoning"), Some("flagship"))
    } else if bare.starts_with("gemini-4-carbon") {
        (Some("Deep coding"), Some("flagship"))
    } else if bare.starts_with("gemini-4-hydrogen") {
        (Some("Fast everyday"), Some("flagship"))
    } else if bare.starts_with("claude-opus") {
        (Some("Most capable"), Some("flagship"))
    } else if bare.starts_with("claude-sonnet") {
        (Some("Balanced"), Some("flagship"))
    } else if bare.starts_with("claude-haiku") {
        (Some("Fast"), Some("flagship"))
    } else if bare.starts_with("gemini-2.5-pro") {
        (Some("Flagship reasoning"), Some("flagship"))
    } else if bare.starts_with("gemini-2.5-flash") {
        (Some("Fast everyday"), Some("flagship"))
    } else if bare.starts_with("gemini-3") || bare.starts_with("gemini-4-argon") {
        (Some("Previous generation"), Some("secondary"))
    } else {
        (None, Some("flagship"))
    };

    ProviderModel {
        id,
        label,
        role: role.map(str::to_string),
        tier: tier.map(str::to_string),
        orchestrator: None,
        supported_efforts: None,
        billing_kind: Some("subscription".into()),
        upstream_vendor,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ClaudeFamily {
    Opus,
    Sonnet,
    Fable,
    Haiku,
}

impl ClaudeFamily {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "opus" => Some(Self::Opus),
            "sonnet" => Some(Self::Sonnet),
            "fable" => Some(Self::Fable),
            "haiku" => Some(Self::Haiku),
            _ => None,
        }
    }

    fn order_rank(self) -> u8 {
        match self {
            Self::Opus => 0,
            Self::Sonnet => 1,
            Self::Fable => 2,
            Self::Haiku => 3,
        }
    }

    fn flagship_role(self) -> &'static str {
        match self {
            Self::Opus => "Most capable",
            Self::Sonnet => "Balanced",
            Self::Fable => "Requires usage credits",
            Self::Haiku => "Fast",
        }
    }

    fn secondary_role(self) -> &'static str {
        match self {
            Self::Fable => "Requires usage credits",
            Self::Opus | Self::Sonnet | Self::Haiku => "Previous generation",
        }
    }

    fn supported_efforts(self) -> Vec<String> {
        let levels: &[&str] = match self {
            Self::Haiku => &["low", "medium", "high"],
            Self::Opus | Self::Sonnet | Self::Fable => &["low", "medium", "high", "max"],
        };
        levels.iter().map(|s| (*s).to_string()).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClaudeModelMeta {
    family: ClaudeFamily,
    version: Option<(u32, u32)>,
    has_minor: bool,
    clean_base: String,
    is_dated: bool,
    is_fast: bool,
    is_1m: bool,
}

fn is_short_version_digits(s: &str) -> bool {
    (1..=2).contains(&s.len()) && s.chars().all(|c| c.is_ascii_digit())
}

fn is_eight_digit_date(s: &str) -> bool {
    s.len() == 8 && s.chars().all(|c| c.is_ascii_digit())
}

fn parse_claude_slug_meta(raw: &str) -> Option<ClaudeModelMeta> {
    let bare = strip_provider_prefix(raw).trim().to_ascii_lowercase();
    if bare.is_empty() {
        return None;
    }
    let (stem, is_1m) = if let Some(prefix) = bare.strip_suffix("[1m]") {
        (prefix, true)
    } else if bare.contains('[') || bare.contains(']') {
        return None;
    } else {
        (bare.as_str(), false)
    };
    if let Some(family) = ClaudeFamily::parse(stem) {
        return Some(ClaudeModelMeta {
            family,
            version: None,
            has_minor: false,
            clean_base: stem.to_string(),
            is_dated: false,
            is_fast: false,
            is_1m,
        });
    }
    let parts: Vec<&str> = stem.split('-').collect();
    if parts.len() < 3 || parts[0] != "claude" {
        return None;
    }
    let family = ClaudeFamily::parse(parts[1])?;
    if !is_short_version_digits(parts[2]) {
        return None;
    }
    let major: u32 = parts[2].parse().ok()?;
    let rest = &parts[3..];
    match rest {
        [] => Some(ClaudeModelMeta {
            family,
            version: Some((major, 0)),
            has_minor: false,
            clean_base: format!("claude-{}-{major}", parts[1]),
            is_dated: false,
            is_fast: false,
            is_1m,
        }),
        ["fast"] => Some(ClaudeModelMeta {
            family,
            version: Some((major, 0)),
            has_minor: false,
            clean_base: format!("claude-{}-{major}", parts[1]),
            is_dated: false,
            is_fast: true,
            is_1m,
        }),
        [d] if is_eight_digit_date(d) => Some(ClaudeModelMeta {
            family,
            version: Some((major, 0)),
            has_minor: false,
            clean_base: format!("claude-{}-{major}", parts[1]),
            is_dated: true,
            is_fast: false,
            is_1m,
        }),
        [d, "fast"] if is_eight_digit_date(d) => Some(ClaudeModelMeta {
            family,
            version: Some((major, 0)),
            has_minor: false,
            clean_base: format!("claude-{}-{major}", parts[1]),
            is_dated: true,
            is_fast: true,
            is_1m,
        }),
        [minor_s, tail @ ..] if is_short_version_digits(minor_s) => {
            let minor: u32 = minor_s.parse().ok()?;
            let (is_dated, is_fast) = match tail {
                [] => (false, false),
                ["fast"] => (false, true),
                [d] if is_eight_digit_date(d) => (true, false),
                [d, "fast"] if is_eight_digit_date(d) => (true, true),
                _ => return None,
            };
            Some(ClaudeModelMeta {
                family,
                version: Some((major, minor)),
                has_minor: true,
                clean_base: format!("claude-{}-{major}-{minor}", parts[1]),
                is_dated,
                is_fast,
                is_1m,
            })
        }
        _ => None,
    }
}

fn build_claude_model(id: String, label: String) -> ProviderModel {
    let bare = strip_provider_prefix(&id).to_ascii_lowercase();
    let family = parse_claude_slug_meta(&id).map(|m| m.family).or_else(|| {
        if bare == "opus" || bare.contains("opus") {
            Some(ClaudeFamily::Opus)
        } else if bare == "sonnet" || bare.contains("sonnet") {
            Some(ClaudeFamily::Sonnet)
        } else if bare == "fable" || bare.contains("fable") {
            Some(ClaudeFamily::Fable)
        } else if bare == "haiku" || bare.contains("haiku") {
            Some(ClaudeFamily::Haiku)
        } else {
            None
        }
    });
    ProviderModel {
        id,
        label,
        role: family.map(|f| f.flagship_role().to_string()),
        tier: Some("flagship".into()),
        orchestrator: None,
        supported_efforts: family.map(ClaudeFamily::supported_efforts),
        billing_kind: Some("subscription".into()),
        upstream_vendor: Some("anthropic".into()),
    }
}

fn parse_codex_supported_efforts(entry: &Value) -> Option<Vec<String>> {
    let levels = entry.get("supported_reasoning_levels")?.as_array()?;
    let mut out = Vec::new();
    for lvl in levels {
        let Some(raw) = lvl.get("effort").and_then(Value::as_str) else {
            continue;
        };
        let norm = raw.trim().to_ascii_lowercase();
        if matches!(norm.as_str(), "low" | "medium" | "high" | "xhigh" | "max")
            && !out.contains(&norm)
        {
            out.push(norm);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn build_codex_model(slug: &str, entry: Option<&Value>) -> ProviderModel {
    let label = entry
        .and_then(|e| e["display_name"].as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(slug)
        .to_string();
    let desc = entry
        .and_then(|e| e["description"].as_str())
        .unwrap_or("")
        .trim();
    let low_desc = desc.to_ascii_lowercase();
    let low_slug = slug.to_ascii_lowercase();

    let (tier, role) = if low_desc.contains("legacy") {
        ("secondary", Some("Legacy"))
    } else if low_desc.contains("previous generation") {
        ("secondary", Some("Previous generation"))
    } else if low_desc.contains("most capable") {
        ("flagship", Some("Most capable"))
    } else if low_desc.contains("visual") || low_desc.contains("computer use") {
        ("flagship", Some("Visual & computer use"))
    } else if low_desc.contains("go-to") || low_desc.contains("everyday") {
        ("flagship", Some("Fast go-to coding"))
    } else if low_desc.contains("affordable")
        || low_desc.contains("easier")
        || low_desc.contains("simpler")
    {
        ("flagship", Some("Fast & lightweight"))
    } else if low_slug.contains("mini") {
        ("flagship", Some("Fast"))
    } else if low_slug.contains("codex") {
        ("flagship", Some("Coding"))
    } else {
        ("flagship", None)
    };

    ProviderModel {
        id: format!("codex:{slug}"),
        label,
        role: role.map(str::to_string),
        tier: Some(tier.into()),
        orchestrator: None,
        supported_efforts: entry.and_then(parse_codex_supported_efforts),
        billing_kind: Some("subscription".into()),
        upstream_vendor: Some("openai".into()),
    }
}

/// Parses `agy models` stdout (`<slug>\t<display>` rows) into `agy:<slug>` items.
pub fn parse_agy_models_output(raw: &str) -> Vec<ProviderModel> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
            continue;
        }
        if let Some((slug, display)) = trimmed.split_once('\t') {
            let slug = slug.trim();
            if is_safe_model_arg(slug) {
                push_unique_model_entry(
                    &mut out,
                    build_agy_model(format!("agy:{slug}"), display.trim().to_string()),
                );
            }
        } else if !trimmed.ends_with("...")
            && !trimmed.chars().any(char::is_whitespace)
            && (trimmed.contains('-') || trimmed.contains('_'))
            && is_safe_model_arg(trimmed)
        {
            push_unique_model_entry(
                &mut out,
                build_agy_model(format!("agy:{trimmed}"), trimmed.to_string()),
            );
        }
    }
    out
}

/// Extracts top-level `model = "..."` from non-secret `~/.codex/config.toml` before any `[section]`.
pub fn parse_codex_configured_model(toml_text: &str) -> Option<String> {
    for line in toml_text.lines() {
        let no_comment = line.split('#').next().unwrap_or("").trim();
        if no_comment.is_empty() {
            continue;
        }
        if no_comment.starts_with('[') {
            break;
        }
        if let Some((k, v)) = no_comment.split_once('=')
            && k.trim() == "model"
        {
            let unquoted = v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if is_safe_model_arg(unquoted) {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

pub(crate) fn codex_home_dir() -> PathBuf {
    std::env::var("CODEX_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::db::home_dir().join(".codex"))
}

fn is_codex_models_cache_filename(name: &str) -> bool {
    name == "models_cache.json"
        || (name.starts_with("models_cache.") && name.ends_with(".json"))
}

fn codex_cache_sort_key(
    raw: &str,
    file_name: &str,
) -> (bool, (u32, u32, u32), Option<(i64, u32)>, String, bool, String) {
    let clean = raw.trim_start_matches('\u{FEFF}');
    if let Ok(v) = serde_json::from_str::<Value>(clean) {
        let has_models = v["models"].as_array().is_some();
        let client_ver = v["client_version"]
            .as_str()
            .and_then(parse_semver_tuple)
            .unwrap_or((0, 0, 0));
        let fetched_raw = v["fetched_at"].as_str().unwrap_or("").trim().to_string();
        let fetched_ts = chrono::DateTime::parse_from_rfc3339(&fetched_raw)
            .ok()
            .map(|dt| (dt.timestamp(), dt.timestamp_subsec_nanos()));
        return (
            has_models,
            client_ver,
            fetched_ts,
            fetched_raw,
            file_name == "models_cache.json",
            file_name.to_string(),
        );
    }
    (
        false,
        (0, 0, 0),
        None,
        String::new(),
        file_name == "models_cache.json",
        file_name.to_string(),
    )
}

/// Reads `models_cache.json` and any sibling `models_cache.*.json` in `base`,
/// stripping any leading UTF-8 BOM and sorting descending by `(semver(client_version), fetched_at)`.
pub(crate) fn read_codex_models_caches_sorted(base: &Path) -> Vec<String> {
    let mut entries: Vec<(
        (bool, (u32, u32, u32), Option<(i64, u32)>, String, bool, String),
        String,
    )> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(base) {
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !is_codex_models_cache_filename(name) {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&path) {
                let clean = raw.trim_start_matches('\u{FEFF}').to_string();
                let key = codex_cache_sort_key(&clean, name);
                entries.push((key, clean));
            }
        }
    } else if let Ok(raw) = std::fs::read_to_string(base.join("models_cache.json")) {
        let clean = raw.trim_start_matches('\u{FEFF}').to_string();
        let key = codex_cache_sort_key(&clean, "models_cache.json");
        entries.push((key, clean));
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0));
    entries.into_iter().map(|(_, raw)| raw).collect()
}

/// Returns the highest-version Codex models cache JSON in `base` (BOM-stripped).
#[allow(dead_code)]
pub(crate) fn read_best_codex_models_cache(base: &Path) -> Option<String> {
    read_codex_models_caches_sorted(base).into_iter().next()
}

fn sort_codex_entries_by_priority(entries: &mut [Value]) {
    entries.sort_by_key(|e| e["priority"].as_i64().unwrap_or(i64::MAX));
}

/// Parses `~/.codex/models_cache.json` (`models[]`) into `codex:<slug>` items, putting `preferred` first.
pub fn parse_codex_models_cache(raw: &str, preferred: Option<&str>) -> Vec<ProviderModel> {
    let mut out = Vec::new();
    let clean = raw.trim_start_matches('\u{FEFF}');
    let v: Value = match serde_json::from_str(clean) {
        Ok(v) => v,
        Err(_) => {
            if let Some(pref) = preferred.map(str::trim).filter(|s| is_safe_model_arg(s)) {
                push_unique_model_entry(&mut out, build_codex_model(pref, None));
            }
            return out;
        }
    };
    let mut entries = v["models"].as_array().cloned().unwrap_or_default();
    if let Some(pref) = preferred.map(str::trim).filter(|s| is_safe_model_arg(s)) {
        let entry = entries.iter().find(|e| e["slug"].as_str() == Some(pref));
        push_unique_model_entry(&mut out, build_codex_model(pref, entry));
    }
    sort_codex_entries_by_priority(&mut entries);
    for e in &entries {
        if e["visibility"].as_str() == Some("hide") {
            continue;
        }
        if let Some(slug) = e["slug"].as_str().map(str::trim)
            && is_safe_model_arg(slug)
        {
            push_unique_model_entry(&mut out, build_codex_model(slug, Some(e)));
        }
    }
    out
}

/// Parses Codex models caches in descending version precedence order, keeping
/// `preferred` first and merging any extra non-hidden visible slugs from sibling caches.
pub(crate) fn parse_codex_models_caches(
    raws: &[String],
    preferred: Option<&str>,
) -> Vec<ProviderModel> {
    let mut out = Vec::new();
    let mut parsed_lists: Vec<Vec<Value>> = Vec::with_capacity(raws.len());
    for raw in raws {
        let clean = raw.trim_start_matches('\u{FEFF}');
        if let Ok(v) = serde_json::from_str::<Value>(clean)
            && let Some(arr) = v["models"].as_array()
        {
            let mut entries = arr.clone();
            sort_codex_entries_by_priority(&mut entries);
            parsed_lists.push(entries);
        }
    }
    if let Some(pref) = preferred.map(str::trim).filter(|s| is_safe_model_arg(s)) {
        let entry = parsed_lists
            .iter()
            .flatten()
            .find(|e| e["slug"].as_str() == Some(pref));
        push_unique_model_entry(&mut out, build_codex_model(pref, entry));
    }
    let mut hidden_in_newer: std::collections::HashSet<String> = std::collections::HashSet::new();
    for entries in &parsed_lists {
        for e in entries {
            let Some(slug) = e["slug"].as_str().map(str::trim) else {
                continue;
            };
            if !is_safe_model_arg(slug) {
                continue;
            }
            let key = slug.to_ascii_lowercase();
            if e["visibility"].as_str() == Some("hide") {
                hidden_in_newer.insert(key);
                continue;
            }
            if hidden_in_newer.contains(&key) {
                continue;
            }
            push_unique_model_entry(&mut out, build_codex_model(slug, Some(e)));
        }
    }
    out
}

/// A local compaction budget is available even when a provider has not
/// published the selected model's limit. Keep those two facts separate.
#[derive(Debug, Clone, Copy)]
pub struct ModelBudget {
    pub tokens: i64,
    pub source: &'static str,
    pub provider_window: Option<i64>,
}

pub fn model_context_window(model: &str) -> i64 {
    model_budget(model).tokens
}

/// Account for an explicit transport override (e.g. a local endpoint serving
/// a model whose name also appears in Codex's cache).
pub fn model_budget_for(provider: &str, model: &str) -> ModelBudget {
    if provider.trim().is_empty() {
        return model_budget(model);
    }
    model_budget(&format!(
        "{}:{}",
        provider.trim(),
        strip_provider_prefix(model)
    ))
}

pub fn model_budget(model: &str) -> ModelBudget {
    let base = codex_home_dir();
    resolve_budget(model, &base)
}

fn resolve_budget_from_raws(model: &str, raws: &[String]) -> ModelBudget {
    let low = model.trim().to_ascii_lowercase();
    let bare = strip_provider_prefix(&low);
    let explicit = low.split_once(':').map(|(prefix, _)| prefix);
    if explicit == Some("codex") || explicit.is_none() {
        for raw in raws {
            let clean = raw.trim_start_matches('\u{FEFF}');
            if let Ok(v) = serde_json::from_str::<Value>(clean)
                && let Some(found) = v["models"].as_array().and_then(|models| {
                    models.iter().find(|entry| {
                        entry["slug"]
                            .as_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case(bare))
                    })
                })
                && let Some(tokens) = found["context_window"].as_i64().filter(|&n| n > 0)
            {
                return ModelBudget {
                    tokens,
                    source: "codex_cache",
                    provider_window: Some(tokens),
                };
            }
        }
    }
    if bare.starts_with("claude-")
        && bare.ends_with("[1m]")
        && matches!(explicit, None | Some("claude"))
    {
        return ModelBudget {
            tokens: 1_000_000,
            source: "model_option",
            provider_window: None,
        };
    }

    // Existing application planning defaults are not measured provider limits.
    // Unknown local deployments get the generic budget regardless of their name.
    let tokens = if matches!(explicit, Some("local" | "ollama")) {
        200_000
    } else if bare.starts_with("gemini") {
        1_000_000
    } else if ["gpt-6.2-sol", "gpt-6.1-sol", "gpt-6.1-terra"].contains(&bare) {
        500_000
    } else if ["gpt-6", "gpt-5", "o3", "o4"]
        .iter()
        .any(|prefix| bare.starts_with(prefix))
    {
        272_000
    } else {
        200_000
    };
    ModelBudget {
        tokens,
        source: "app_default",
        provider_window: None,
    }
}

fn resolve_budget(model: &str, cache: &std::path::Path) -> ModelBudget {
    let raws = if cache.is_dir() {
        read_codex_models_caches_sorted(cache)
    } else {
        std::fs::read_to_string(cache)
            .ok()
            .map(|raw| vec![raw.trim_start_matches('\u{FEFF}').to_string()])
            .unwrap_or_default()
    };
    resolve_budget_from_raws(model, &raws)
}

#[test]
fn context_budget_distinguishes_a_matching_cache_from_local_planning_defaults() {
    let path = std::env::temp_dir().join(format!("vc-budget-{}.json", uuid::Uuid::new_v4()));
    std::fs::write(&path, r#"{"models":[{"slug":"gpt-5-demo","context_window":123456},{"slug":"bad","context_window":0}]}"#).unwrap();
    let cached = resolve_budget("codex:GPT-5-Demo", &path);
    assert_eq!(
        (cached.source, cached.provider_window, cached.tokens),
        ("codex_cache", Some(123456), 123456)
    );
    for model in ["local:gpt-5-demo", "ollama:gemini", "bad", "other"] {
        let fallback = resolve_budget(model, &path);
        assert_eq!(
            (fallback.source, fallback.provider_window, fallback.tokens),
            ("app_default", None, 200000)
        );
    }
    assert_eq!(model_budget_for("local", "gpt-5-demo").tokens, 200_000);
    let option = resolve_budget("claude:claude-sonnet-4-6[1m]", &path);
    assert_eq!(
        (option.source, option.tokens, option.provider_window),
        ("model_option", 1_000_000, None)
    );
    let _ = std::fs::remove_file(path);
}

fn format_claude_model_label(slug: &str) -> String {
    let lower = slug.trim().to_ascii_lowercase();
    let has_1m = lower.ends_with("[1m]");
    let base = lower.split('[').next().unwrap_or(&lower);
    let formatted = match base {
        "opus" => "Claude Opus".to_string(),
        "sonnet" => "Claude Sonnet".to_string(),
        "fable" => "Claude Fable".to_string(),
        "haiku" => "Claude Haiku".to_string(),
        _ => {
            let parts: Vec<&str> = base.split('-').filter(|p| !p.is_empty()).collect();
            if parts.first().copied() == Some("claude") && parts.len() >= 3 {
                let family = parts[1];
                let fam_cap = format!(
                    "{}{}",
                    family
                        .chars()
                        .next()
                        .map(|c| c.to_ascii_uppercase())
                        .unwrap_or('C'),
                    &family[family.chars().next().map(|c| c.len_utf8()).unwrap_or(0)..]
                );
                let nums: Vec<&str> = parts[2..]
                    .iter()
                    .copied()
                    .take_while(|p| is_short_version_digits(p))
                    .collect();
                if nums.len() >= 2 {
                    format!("Claude {fam_cap} {}.{}", nums[0], nums[1])
                } else if !nums.is_empty() {
                    format!("Claude {fam_cap} {}", nums[0])
                } else {
                    slug.to_string()
                }
            } else {
                slug.to_string()
            }
        }
    };
    if has_1m {
        format!("{formatted} (1M)")
    } else {
        formatted
    }
}

fn extract_clean_claude_slugs_from_text(text: &str, out: &mut Vec<String>) {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = lower[pos..].find("claude-") {
        let start = pos + rel;
        let boundary_ok = start == 0
            || !matches!(
                bytes[start - 1],
                b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'
            );
        let mut end = start + "claude-".len();
        while end < bytes.len()
            && matches!(
                bytes[end],
                b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'[' | b']' | b'@' | b'_'
            )
        {
            end += 1;
        }
        if boundary_ok {
            let token = lower[start..end].trim_end_matches(|c| matches!(c, '-' | '.'));
            if let Some(meta) = parse_claude_slug_meta(token)
                && meta.version.is_some()
                && !meta.is_dated
                && !meta.is_fast
                && !meta.is_1m
                && !out.iter().any(|existing| existing == &meta.clean_base)
            {
                out.push(meta.clean_base);
            }
        }
        pos = end.max(start + 1);
    }
}

fn extract_claude_models_from_json(raw: &str) -> Vec<String> {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return Vec::new();
    };
    let mut slugs = Vec::new();
    let mut stack = vec![&root];
    while let Some(node) = stack.pop() {
        match node {
            Value::Object(map) => {
                for (k, v) in map {
                    if k.len() >= 10 && k.to_ascii_lowercase().contains("claude-") {
                        extract_clean_claude_slugs_from_text(k, &mut slugs);
                    }
                    stack.push(v);
                }
            }
            Value::Array(arr) => {
                for item in arr {
                    stack.push(item);
                }
            }
            Value::String(s) => {
                if s.len() >= 10 && s.to_ascii_lowercase().contains("claude-") {
                    extract_clean_claude_slugs_from_text(s, &mut slugs);
                }
            }
            _ => {}
        }
    }
    slugs
}

fn claude_state_json_path(base: &Path) -> PathBuf {
    if std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .is_some_and(|s| !s.trim().is_empty())
    {
        if let Some(parent) = base.parent() {
            let sibling = parent.join(".claude.json");
            if sibling.is_file() {
                return sibling;
            }
        }
        return base.join(".claude.json");
    }
    crate::db::home_dir().join(".claude.json")
}

fn finalize_claude_models(items: Vec<ProviderModel>) -> Vec<ProviderModel> {
    use std::collections::{HashMap, HashSet};

    let mut clean_bases: HashSet<String> = HashSet::new();
    let mut families_with_concrete: HashSet<ClaudeFamily> = HashSet::new();

    for item in &items {
        if let Some(meta) = parse_claude_slug_meta(&item.id)
            && meta.version.is_some()
            && !meta.is_dated
            && !meta.is_fast
        {
            if !meta.is_1m {
                clean_bases.insert(meta.clean_base);
            }
            families_with_concrete.insert(meta.family);
        }
    }

    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut concrete: Vec<(ClaudeModelMeta, ProviderModel)> = Vec::new();
    let mut bare_aliases: Vec<(ClaudeFamily, ProviderModel)> = Vec::new();
    let mut other: Vec<ProviderModel> = Vec::new();

    for mut item in items {
        let key = item.id.trim().to_ascii_lowercase();
        if key.is_empty() || !seen_ids.insert(key) {
            continue;
        }
        if item.label.trim().is_empty() {
            item.label = format_claude_model_label(&item.id);
        }
        match parse_claude_slug_meta(&item.id) {
            Some(meta) if meta.is_fast || meta.is_dated => {
                // Skip -fast speed variants and redundant 8-digit dated snapshots.
                continue;
            }
            Some(meta) if meta.is_1m && clean_bases.contains(&meta.clean_base) => {
                // Skip [1m] duplicate whenever the clean base slug is present.
                continue;
            }
            Some(meta) if meta.version.is_some() => {
                concrete.push((meta, item));
            }
            Some(meta) => {
                if !families_with_concrete.contains(&meta.family) {
                    bare_aliases.push((meta.family, item));
                }
            }
            None => other.push(item),
        }
    }

    let mut best_version: HashMap<ClaudeFamily, (u32, u32, bool)> = HashMap::new();
    for (meta, _) in &concrete {
        let Some((maj, min)) = meta.version else {
            continue;
        };
        let ver = (maj, min, meta.has_minor);
        best_version
            .entry(meta.family)
            .and_modify(|cur| {
                if ver > *cur {
                    *cur = ver;
                }
            })
            .or_insert(ver);
    }

    let mut claimed_flagship: HashSet<ClaudeFamily> = HashSet::new();
    let mut flagships: Vec<(u8, ProviderModel)> = Vec::new();
    let mut secondaries: Vec<(u32, u32, bool, u8, ProviderModel)> = Vec::new();

    for (meta, mut model) in concrete {
        let (maj, min) = meta.version.unwrap_or((0, 0));
        let ver = (maj, min, meta.has_minor);
        model.supported_efforts = Some(meta.family.supported_efforts());
        if best_version.get(&meta.family).copied() == Some(ver)
            && claimed_flagship.insert(meta.family)
        {
            model.tier = Some("flagship".into());
            model.role = Some(meta.family.flagship_role().into());
            flagships.push((meta.family.order_rank(), model));
        } else {
            model.tier = Some("secondary".into());
            model.role = Some(meta.family.secondary_role().into());
            secondaries.push((maj, min, meta.has_minor, meta.family.order_rank(), model));
        }
    }

    for (family, mut model) in bare_aliases {
        if claimed_flagship.insert(family) {
            model.tier = Some("flagship".into());
            model.role = Some(family.flagship_role().into());
            model.supported_efforts = Some(family.supported_efforts());
            flagships.push((family.order_rank(), model));
        }
    }

    // Only synthesize bare fallback aliases for default families with zero concrete models.
    for (alias, family, label) in [
        ("opus", ClaudeFamily::Opus, "Claude Opus"),
        ("sonnet", ClaudeFamily::Sonnet, "Claude Sonnet"),
        ("haiku", ClaudeFamily::Haiku, "Claude Haiku"),
    ] {
        if claimed_flagship.insert(family) {
            flagships.push((
                family.order_rank(),
                build_claude_model(alias.to_string(), label.to_string()),
            ));
        }
    }

    // Flagships ordered Opus -> Sonnet -> Fable -> Haiku.
    flagships.sort_by_key(|(rank, _)| *rank);
    // Older discovered versions ordered newest-first, ties broken by Opus -> Sonnet -> Fable -> Haiku.
    secondaries.sort_by_key(|(maj, min, has_minor, rank, _)| {
        (std::cmp::Reverse((*maj, *min, *has_minor)), *rank)
    });

    let mut out = Vec::with_capacity(flagships.len() + secondaries.len() + other.len());
    out.extend(flagships.into_iter().map(|(_, m)| m));
    out.extend(secondaries.into_iter().map(|(_, _, _, _, m)| m));
    out.extend(other);
    out
}

fn discover_agy_models() -> (Vec<ProviderModel>, bool) {
    struct Discovery {
        fetched_at: std::time::Instant,
        models: Vec<ProviderModel>,
        available: bool,
    }
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<Discovery>>> =
        std::sync::OnceLock::new();
    let cell = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(g) = cell.lock()
        && let Some(cached) = g.as_ref()
    {
        let ttl = if cached.available {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(15)
        };
        if cached.fetched_at.elapsed() < ttl {
            return (cached.models.clone(), cached.available);
        }
    }

    let Some(mut cmd) = build_std_cli_command("agy") else {
        return (Vec::new(), false);
    };
    strip_std_env(&mut cmd);
    cmd.env("VECTOCODE_API_URL", vectocode_api_url());
    cmd.arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut result = (Vec::new(), false);
    if let Ok(mut child) = cmd.spawn() {
        let stdout = child.stdout.take();
        let reader_h = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(mut s) = stdout
                && let Err(error) = std::io::Read::read_to_string(&mut s, &mut buf)
            {
                tracing::warn!(%error, "Error reading 'agy models' stdout");
            }
            buf
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let success = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.success(),
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    if let Err(error) = child.kill() {
                        tracing::warn!(%error, "Could not kill timed-out 'agy models' probe");
                    }
                    if let Err(error) = child.wait() {
                        tracing::warn!(%error, "Could not reap timed-out 'agy models' probe");
                    }
                    break false;
                }
            }
        };
        let raw = reader_h.join().unwrap_or_default();
        if success {
            let parsed = parse_agy_models_output(&raw);
            let ok = !parsed.is_empty();
            result = (parsed, ok);
        }
    }

    if let Ok(mut g) = cell.lock() {
        *g = Some(Discovery {
            fetched_at: std::time::Instant::now(),
            models: result.0.clone(),
            available: result.1,
        });
    }
    result
}

fn discover_codex_models() -> (Vec<ProviderModel>, bool) {
    let base = codex_home_dir();
    let configured = std::fs::read_to_string(base.join("config.toml"))
        .ok()
        .and_then(|t| parse_codex_configured_model(&t));
    let caches = read_codex_models_caches_sorted(&base);
    let items = parse_codex_models_caches(&caches, configured.as_deref());
    let signed_in = base.join("auth.json").exists() || !items.is_empty();
    (items, signed_in)
}

fn collect_recent_claude_logs(
    dir: &Path,
    out: &mut Vec<(std::time::SystemTime, PathBuf)>,
    depth: usize,
) {
    if depth > 2 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_recent_claude_logs(&p, out, depth + 1);
        } else if p.extension().and_then(|s| s.to_str()) == Some("jsonl")
            && let Ok(m) = entry.metadata().and_then(|m| m.modified())
        {
            out.push((m, p));
        }
    }
}

fn discover_claude_models() -> (Vec<ProviderModel>, bool) {
    let base = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::db::home_dir().join(".claude"));
    let mut items = Vec::new();

    if let Ok(raw) = std::fs::read_to_string(base.join("settings.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
    {
        if let Some(m) = v["model"].as_str().map(str::trim)
            && is_safe_model_arg(m)
        {
            push_unique_model_entry(
                &mut items,
                build_claude_model(m.to_string(), format_claude_model_label(m)),
            );
        }
        if let Some(arr) = v["availableModels"].as_array() {
            for entry in arr {
                if let Some(m) = entry.as_str().map(str::trim)
                    && is_safe_model_arg(m)
                {
                    push_unique_model_entry(
                        &mut items,
                        build_claude_model(m.to_string(), format_claude_model_label(m)),
                    );
                }
            }
        }
    }

    let claude_json = claude_state_json_path(&base);
    if let Ok(raw) = std::fs::read_to_string(&claude_json) {
        for slug in extract_claude_models_from_json(&raw) {
            if is_safe_model_arg(&slug) {
                let label = format_claude_model_label(&slug);
                push_unique_model_entry(&mut items, build_claude_model(slug, label));
            }
        }
    }

    let projects_dir = base.join("projects");
    if projects_dir.is_dir() {
        let mut logs = Vec::new();
        collect_recent_claude_logs(&projects_dir, &mut logs, 0);
        logs.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
        for (_, path) in logs.into_iter().take(5) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                for line in text.lines().rev().take(80) {
                    if !line.contains("\"model\"") {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(line)
                        && let Some(m) = v["message"]["model"].as_str().map(str::trim)
                        && is_safe_model_arg(m)
                        && !m.starts_with('<')
                    {
                        push_unique_model_entry(
                            &mut items,
                            build_claude_model(m.to_string(), format_claude_model_label(m)),
                        );
                    }
                }
            }
        }
    }

    let items = finalize_claude_models(items);

    let signed_in =
        base.exists() || base.join(".credentials.json").exists() || claude_json.is_file();
    (items, signed_in)
}

/// Quota groups are provider facts. Unknown aliases have no inferred limit.
pub fn subscription_pool(provider: &str, model: &str) -> Option<&'static str> {
    let model = strip_provider_prefix(model).to_ascii_lowercase();
    match provider {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "agy" | "antigravity" if model.starts_with("gemini-") => Some("antigravity"),
        "agy" | "antigravity" if model.starts_with("claude-") || model.starts_with("gpt-") => {
            Some("antigravity_claude")
        }
        _ => None,
    }
}

/// Supports an explicit planning constraint in the native command line.
pub fn can_request_plan(provider: &str) -> bool {
    matches!(provider, "claude" | "codex")
}

pub fn default_model_for_provider(provider: &str) -> String {
    let target = match provider {
        "antigravity" => "agy",
        other => other,
    };
    list_providers()
        .providers
        .into_iter()
        .find(|p| p.id == target)
        .and_then(|p| p.models.into_iter().next())
        .unwrap_or_default()
}

pub fn list_providers() -> ProvidersSnapshot {
    let test_mode = is_test_adapter_mode();
    let claude_installed = test_mode || which_bin("claude");
    let agy_installed = test_mode || which_bin("agy");
    let codex_installed = test_mode || which_bin("codex");

    if test_mode {
        let claude_items = vec![
            build_claude_model("claude-sonnet-4-6".into(), "Claude Sonnet 4.6".into()),
            build_claude_model("claude-opus-4-6".into(), "Claude Opus 4.6".into()),
            build_claude_model("claude-haiku-4-5".into(), "Claude Haiku 4.5".into()),
        ];
        let agy_items = vec![
            build_agy_model("gemini-2.5-pro".into(), "Gemini 2.5 Pro".into()),
            build_agy_model("gemini-2.5-flash".into(), "Gemini 2.5 Flash".into()),
        ];
        let codex_items = vec![
            ProviderModel {
                id: "gpt-5-codex".into(),
                label: "GPT-5 Codex".into(),
                role: Some("Coding".into()),
                tier: Some("flagship".into()),
                orchestrator: None,
                supported_efforts: None,
                billing_kind: Some("subscription".into()),
                upstream_vendor: Some("openai".into()),
            },
            ProviderModel {
                id: "o4-mini".into(),
                label: "o4-mini".into(),
                role: Some("Fast".into()),
                tier: Some("flagship".into()),
                orchestrator: None,
                supported_efforts: None,
                billing_kind: Some("subscription".into()),
                upstream_vendor: Some("openai".into()),
            },
        ];
        return ProvidersSnapshot {
            providers: vec![
                ProviderStatus {
                    id: "claude".into(),
                    name: "Claude CLI".into(),
                    kind: "cli_subscription".into(),
                    installed: true,
                    authenticated: true,
                    models: claude_items.iter().map(|m| m.id.clone()).collect(),
                    model_items: claude_items,
                    billing_kind: Some("subscription".into()),
                    upstream_vendor: Some("anthropic".into()),
                },
                ProviderStatus {
                    id: "agy".into(),
                    name: "Antigravity CLI".into(),
                    kind: "cli_subscription".into(),
                    installed: true,
                    authenticated: true,
                    models: agy_items.iter().map(|m| m.id.clone()).collect(),
                    model_items: agy_items,
                    billing_kind: Some("subscription".into()),
                    upstream_vendor: Some("google".into()),
                },
                ProviderStatus {
                    id: "codex".into(),
                    name: "Codex CLI".into(),
                    kind: "cli_subscription".into(),
                    installed: true,
                    authenticated: true,
                    models: codex_items.iter().map(|m| m.id.clone()).collect(),
                    model_items: codex_items,
                    billing_kind: Some("subscription".into()),
                    upstream_vendor: Some("openai".into()),
                },
            ],
            local_endpoints: Vec::new(),
        };
    }

    let (claude_items, claude_auth) = if claude_installed {
        discover_claude_models()
    } else {
        (Vec::new(), false)
    };
    let (agy_items, agy_auth) = if agy_installed {
        discover_agy_models()
    } else {
        (Vec::new(), false)
    };
    let (codex_items, codex_auth) = if codex_installed {
        discover_codex_models()
    } else {
        (Vec::new(), false)
    };

    ProvidersSnapshot {
        providers: vec![
            ProviderStatus {
                id: "claude".into(),
                name: "Claude CLI".into(),
                kind: "cli_subscription".into(),
                installed: claude_installed,
                authenticated: claude_installed && claude_auth,
                models: claude_items.iter().map(|m| m.id.clone()).collect(),
                model_items: claude_items,
                billing_kind: Some("subscription".into()),
                upstream_vendor: Some("anthropic".into()),
            },
            ProviderStatus {
                id: "agy".into(),
                name: "Antigravity CLI".into(),
                kind: "cli_subscription".into(),
                installed: agy_installed,
                authenticated: agy_installed && agy_auth,
                models: agy_items.iter().map(|m| m.id.clone()).collect(),
                model_items: agy_items,
                billing_kind: Some("subscription".into()),
                upstream_vendor: Some("google".into()),
            },
            ProviderStatus {
                id: "codex".into(),
                name: "Codex CLI".into(),
                kind: "cli_subscription".into(),
                installed: codex_installed,
                authenticated: codex_installed && codex_auth,
                models: codex_items.iter().map(|m| m.id.clone()).collect(),
                model_items: codex_items,
                billing_kind: Some("subscription".into()),
                upstream_vendor: Some("openai".into()),
            },
        ],
        local_endpoints: Vec::new(),
    }
}

/// Probes localhost-only OpenAI-compatible runtimes (Ollama, LM Studio, llama.cpp, vLLM)
/// with short timeouts, SSRF loopback enforcement, and `sysinfo` RAM fit verdicts.
pub async fn detect_local_endpoints() -> Vec<LocalEndpointInfo> {
    let ram = detect_system_ram();
    let rec = ram_fit_recommendation(ram.total_ram_gb);
    let targets = [
        ("Ollama", "http://127.0.0.1:11434", "/api/tags"),
        ("LM Studio", "http://127.0.0.1:1234", "/v1/models"),
        ("llama.cpp", "http://127.0.0.1:8080", "/v1/models"),
        ("vLLM", "http://127.0.0.1:8000", "/v1/models"),
    ];

    if is_test_adapter_mode() {
        return targets
            .iter()
            .map(|(name, url, _)| LocalEndpointInfo {
                name: (*name).into(),
                url: (*url).into(),
                reachable: false,
                models: Vec::new(),
                model_items: Vec::new(),
                billing_kind: Some("local".into()),
                ram_recommendation: rec.clone(),
            })
            .collect();
    }

    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(600))
        .build()
    else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for (name, base_url, path) in targets {
        if !is_safe_local_endpoint_url(base_url) {
            continue;
        }
        let full = format!("{base_url}{path}");
        let mut reachable = false;
        let mut models = Vec::new();
        if let Ok(resp) = client.get(&full).send().await
            && resp.status().is_success()
        {
            reachable = true;
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(arr) = v["models"].as_array() {
                    for m in arr {
                        if let Some(id) = m["name"].as_str().or(m["id"].as_str()) {
                            models.push(id.to_string());
                        }
                    }
                } else if let Some(arr) = v["data"].as_array() {
                    for m in arr {
                        if let Some(id) = m["id"].as_str() {
                            models.push(id.to_string());
                        }
                    }
                }
            }
        }
        let model_items = models.iter().map(|m| build_local_model(name, m)).collect();
        out.push(LocalEndpointInfo {
            name: name.into(),
            url: base_url.into(),
            reachable,
            models,
            model_items,
            billing_kind: Some("local".into()),
            ram_recommendation: rec.clone(),
        });
    }
    out
}

/// Real `/doctor` diagnostics checking Git, installed CLIs, Keychain vault,
/// `.worktreeinclude`, and setup script readiness.
pub fn run_doctor(
    vault: &SecretVault,
    settings: &ResolvedSettings,
    project_root: Option<&Path>,
) -> DoctorReport {
    let mut checks = Vec::new();

    match git_version() {
        Some(ver) => checks.push(DoctorCheck {
            id: "git".into(),
            label: "Git CLI".into(),
            status: "pass".into(),
            detail: ver,
        }),
        None => checks.push(DoctorCheck {
            id: "git".into(),
            label: "Git CLI".into(),
            status: "fail".into(),
            detail: "git was not found on PATH".into(),
        }),
    }

    for (id, label, bin) in [
        ("claude", "Claude CLI", "claude"),
        ("agy", "Antigravity CLI", "agy"),
        ("codex", "Codex CLI", "codex"),
    ] {
        let found = which_bin(bin);
        checks.push(DoctorCheck {
            id: id.into(),
            label: label.into(),
            status: if found { "pass" } else { "warn" }.into(),
            detail: if found {
                format!("{bin} CLI found on PATH")
            } else {
                format!("{bin} CLI not installed (optional BYOA provider)")
            },
        });
    }

    let secret_count = vault.list_secrets(None).map(|v| v.len()).unwrap_or(0);
    checks.push(DoctorCheck {
        id: "vault".into(),
        label: "Secrets Vault".into(),
        status: "pass".into(),
        detail: format!(
            "Active ({}, {} sealed secret(s), dynamic masking enabled)",
            vault.backend_kind(),
            secret_count
        ),
    });

    let ram = detect_system_ram();
    checks.push(DoctorCheck {
        id: "ram".into(),
        label: "Hardware & Heavy Build Cap".into(),
        status: "pass".into(),
        detail: format!(
            "{:.1} GB RAM ({:.1} GB free) | cap {} concurrent heavy builds",
            ram.total_ram_gb,
            ram.available_ram_gb,
            settings.effective["ramHeavyBuildCap"]
                .as_u64()
                .unwrap_or(ram.recommended_heavy_build_cap as u64)
        ),
    });

    if let Some(root) = project_root {
        let is_repo = is_git_repo(root);
        checks.push(DoctorCheck {
            id: "worktree_health".into(),
            label: "Git Worktree Health".into(),
            status: if is_repo { "pass" } else { "warn" }.into(),
            detail: if is_repo {
                "Active project is a valid Git repository ready for isolated worktrees".into()
            } else {
                "Active project folder is not initialized as a Git repository".into()
            },
        });
        let has_include = root.join(".worktreeinclude").exists();
        checks.push(DoctorCheck {
            id: "worktree_include".into(),
            label: ".worktreeinclude".into(),
            status: "pass".into(),
            detail: if has_include {
                ".worktreeinclude present in project root".into()
            } else {
                "Using default safe worktreeInclude rules (.env.example, .nvmrc, ...)".into()
            },
        });
    }

    let setup_hooks = settings.effective["hooks"]["Setup"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(0);
    let hooks_disabled = settings.effective["hooks"]["disableAllHooks"]
        .as_bool()
        .unwrap_or(false);
    checks.push(DoctorCheck {
        id: "hooks".into(),
        label: "Lifecycle Hooks & Setup Scripts".into(),
        status: "pass".into(),
        detail: if hooks_disabled {
            "All hooks disabled via disableAllHooks".into()
        } else {
            format!("{setup_hooks} Setup hook(s) configured")
        },
    });

    let ok = !checks.iter().any(|c| c.status == "fail");
    DoctorReport { ok, checks }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ssrf_guard_allows_only_loopback_and_agy_home_copies_safely() {
        assert!(is_safe_local_endpoint_url("http://127.0.0.1:11434"));
        assert!(is_safe_local_endpoint_url("http://localhost:1234"));
        assert!(!is_safe_local_endpoint_url(
            "http://169.254.169.254/latest/meta-data"
        ));
        assert!(!is_safe_local_endpoint_url("https://example.com"));
        assert!(!is_safe_local_endpoint_url("file:///etc/passwd"));

        let tmp = std::env::temp_dir().join(format!("vc-agy-home-{}", uuid::Uuid::new_v4()));
        let fake_home = tmp.join("home");
        let state = tmp.join("state");
        std::fs::create_dir_all(fake_home.join(".gemini/config/plugins/demo")).unwrap();
        std::fs::write(fake_home.join(".gemini/config/settings.json"), "{}").unwrap();
        std::fs::write(
            fake_home.join(".gemini/config/plugins/demo/plugin.json"),
            r#"{"name":"demo"}"#,
        )
        .unwrap();

        let prepared = super::super::prepare_agy_home(&state, Some(&fake_home), true).unwrap();
        assert!(prepared.join(".gemini/config/settings.json").exists());
        assert!(
            prepared
                .join(".gemini/config/plugins/demo/plugin.json")
                .exists()
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_live_cli_models_and_strips_prefixes() {
        assert_eq!(
            strip_provider_prefix("agy:claude-opus-5-5-high"),
            "claude-opus-5-5-high"
        );
        assert_eq!(strip_provider_prefix("codex:gpt-6.1-sol"), "gpt-6.1-sol");
        assert_eq!(
            strip_provider_prefix("ollama:qwen2.5-coder:7b"),
            "qwen2.5-coder:7b"
        );
        assert_eq!(strip_provider_prefix("claude-opus-5-5"), "claude-opus-5-5");

        let agy_raw = "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5-high\tClaude Opus 5.5 (High)\n";
        let agy = parse_agy_models_output(agy_raw);
        assert_eq!(agy.len(), 2);
        assert_eq!(agy[0].id, "agy:gemini-4-neon-high");
        assert_eq!(agy[0].label, "Gemini 4 Neon (High)");
        assert_eq!(agy[1].id, "agy:claude-opus-5-5-high");

        let codex_toml = "model = \"gpt-6.1-sol\"\n[projects.demo]\ntrust_level = \"trusted\"\n";
        let pref = parse_codex_configured_model(codex_toml);
        assert_eq!(pref.as_deref(), Some("gpt-6.1-sol"));

        let codex_cache = json!({
            "models": [
                { "slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list" },
                { "slug": "gpt-hidden", "display_name": "Hidden", "visibility": "hide" },
                { "slug": "gpt-6.1-sol", "display_name": "GPT-6.1-Sol", "visibility": "list" }
            ]
        })
        .to_string();
        let cdx = parse_codex_models_cache(&codex_cache, pref.as_deref());
        assert_eq!(cdx.len(), 2);
        assert_eq!(cdx[0].id, "codex:gpt-6.1-sol");
        assert_eq!(cdx[1].id, "codex:gpt-6.2-sol");
    }

    #[test]
    fn model_catalog_enriches_orchestrator_presets_claude_aliases_and_codex_tiers() {
        let agy_raw = concat!(
            "gemini-4-neon-high\tGemini 4 Neon (High)\n",
            "gemini-pro-orchestrator-neon\tOrchestrator (Neon)\n",
            "gemini-pro-orchestrator\tOrchestrator (Carbon)\n",
            "gemini-pro-orchestrator-argon\tOrchestrator (Argon)\n",
        );
        let agy = parse_agy_models_output(agy_raw);
        assert_eq!(agy.len(), 4);
        assert_eq!(agy[0].tier.as_deref(), Some("flagship"));
        assert_eq!(agy[0].role.as_deref(), Some("Flagship reasoning"));
        assert!(agy[0].orchestrator.is_none());

        assert_eq!(agy[1].tier.as_deref(), Some("orchestrator"));
        let orch = agy[1].orchestrator.as_ref().expect("neon orchestrator info");
        assert_eq!(orch.preset, "neon");
        assert_eq!(orch.planner, "Gemini 4 Neon");
        assert_eq!(orch.executor, "Gemini 4 Hydrogen");
        assert!(orch.effort_managed);
        assert_eq!(agy[1].supported_efforts.as_deref(), Some(&[][..]));

        assert_eq!(
            agy[2].orchestrator.as_ref().map(|o| o.preset.as_str()),
            Some("carbon")
        );
        assert_eq!(
            agy[3].orchestrator.as_ref().map(|o| o.preset.as_str()),
            Some("argon")
        );

        // Claude aliases are omitted when concrete versioned models exist, and clean when needed
        let concrete = vec![
            build_claude_model("claude-opus-4-6".into(), format_claude_model_label("claude-opus-4-6")),
            build_claude_model("claude-sonnet-4-6[1m]".into(), format_claude_model_label("claude-sonnet-4-6[1m]")),
        ];
        let claude = finalize_claude_models(concrete);
        assert_eq!(claude.len(), 3);
        assert_eq!(claude[0].label, "Claude Opus 4.6");
        assert_eq!(claude[0].role.as_deref(), Some("Most capable"));
        assert_eq!(claude[1].label, "Claude Sonnet 4.6 (1M)");
        assert_eq!(claude[1].role.as_deref(), Some("Balanced"));
        assert_eq!(claude[2].id, "haiku");
        assert_eq!(claude[2].label, "Claude Haiku");
        assert_eq!(claude[2].role.as_deref(), Some("Fast"));
        assert!(!claude.iter().any(|m| m.label.contains("alias")));

        // Codex cache extracts flagship/secondary tier, role, and supported efforts
        let codex_cache = json!({
            "models": [
                {
                    "slug": "gpt-6.3-astra",
                    "display_name": "GPT-6.3-Astra",
                    "description": "Our most capable and intuitive model.",
                    "visibility": "list",
                    "supported_reasoning_levels": [
                        {"effort": "low"}, {"effort": "medium"}, {"effort": "high"}, {"effort": "xhigh"}, {"effort": "ultra"}
                    ]
                },
                {
                    "slug": "gpt-6-sol",
                    "display_name": "GPT-6-Sol",
                    "description": "Legacy model for coding and everyday work.",
                    "visibility": "list",
                    "supported_reasoning_levels": [{"effort": "medium"}, {"effort": "high"}]
                }
            ]
        })
        .to_string();
        let cdx = parse_codex_models_cache(&codex_cache, None);
        assert_eq!(cdx.len(), 2);
        assert_eq!(cdx[0].tier.as_deref(), Some("flagship"));
        assert_eq!(cdx[0].role.as_deref(), Some("Most capable"));
        assert_eq!(
            cdx[0].supported_efforts.as_deref(),
            Some(&["low".to_string(), "medium".to_string(), "high".to_string(), "xhigh".to_string()][..])
        );
        assert_eq!(cdx[1].tier.as_deref(), Some("secondary"));
        assert_eq!(cdx[1].role.as_deref(), Some("Legacy"));
    }

    #[test]
    fn codex_multi_cache_prefers_newer_client_version_surfaces_astra_and_handles_bom() {
        let dir = std::env::temp_dir().join(format!("vc-codex-caches-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        // Stale 0.172.0 models_cache.json written more recently (missing gpt-6.3-astra)
        let stale_cache = json!({
            "client_version": "0.172.0",
            "fetched_at": "2026-12-14T06:00:00Z",
            "models": [
                {
                    "slug": "gpt-6.2-sol",
                    "display_name": "GPT-6.2-Sol",
                    "description": "Fast, go-to model for coding and everyday work.",
                    "visibility": "list",
                    "priority": 1,
                    "context_window": 272000
                },
                {
                    "slug": "gpt-sibling-only",
                    "display_name": "GPT-Sibling-Only",
                    "description": "Fast coding model.",
                    "visibility": "list",
                    "priority": 10,
                    "context_window": 300000
                }
            ]
        })
        .to_string();
        std::fs::write(dir.join("models_cache.json"), &stale_cache).unwrap();

        // Newer 0.177.1 Codex Desktop cache with UTF-8 BOM and Priority #1 gpt-6.3-astra
        let newer_cache = json!({
            "client_version": "0.177.1",
            "fetched_at": "2026-12-12T06:04:28Z",
            "models": [
                {
                    "slug": "gpt-6.2-sol",
                    "display_name": "GPT-6.2-Sol",
                    "description": "Fast, go-to model for coding and everyday work.",
                    "visibility": "list",
                    "priority": 2,
                    "context_window": 500000
                },
                {
                    "slug": "gpt-6.3-astra",
                    "display_name": "GPT-6.3-Astra",
                    "description": "Our most capable and intuitive model.",
                    "visibility": "list",
                    "priority": 1,
                    "context_window": 500000
                }
            ]
        })
        .to_string();
        std::fs::write(
            dir.join("models_cache.codex_work_desktop.json"),
            format!("\u{FEFF}{newer_cache}"),
        )
        .unwrap();

        let caches = read_codex_models_caches_sorted(&dir);
        assert_eq!(caches.len(), 2);
        assert!(caches[0].contains("gpt-6.3-astra"));
        assert!(!caches[0].starts_with('\u{FEFF}'));

        let best = read_best_codex_models_cache(&dir).expect("best cache");
        assert!(best.contains("0.177.1"));

        // Direct BOM-prefixed single-cache parse also succeeds and orders by priority ascending
        let bom_raw = format!("\u{FEFF}{newer_cache}");
        let single = parse_codex_models_cache(&bom_raw, None);
        assert_eq!(single.len(), 2);
        assert_eq!(single[0].id, "codex:gpt-6.3-astra");
        assert_eq!(single[1].id, "codex:gpt-6.2-sol");

        // Multi-cache merge puts Astra first with flagship/Most capable and merges extra visible slug
        let merged = parse_codex_models_caches(&caches, None);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].id, "codex:gpt-6.3-astra");
        assert_eq!(merged[0].label, "GPT-6.3-Astra");
        assert_eq!(merged[0].tier.as_deref(), Some("flagship"));
        assert_eq!(merged[0].role.as_deref(), Some("Most capable"));
        assert_eq!(merged[1].id, "codex:gpt-6.2-sol");
        assert_eq!(merged[2].id, "codex:gpt-sibling-only");

        // Multi-cache budget resolves from newest cache first and falls back to sibling cache
        let astra_budget = resolve_budget("codex:gpt-6.3-astra", &dir);
        assert_eq!((astra_budget.source, astra_budget.tokens), ("codex_cache", 500_000));
        let sol_budget = resolve_budget("codex:gpt-6.2-sol", &dir);
        assert_eq!((sol_budget.source, sol_budget.tokens), ("codex_cache", 500_000));
        let sibling_budget = resolve_budget("codex:gpt-sibling-only", &dir);
        assert_eq!((sibling_budget.source, sibling_budget.tokens), ("codex_cache", 300_000));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claude_json_extraction_latest_only_flagships_and_secondary_pruning() {
        let sample_claude_json = json!({
            "cachedGrowthBookFeatures": {
                "catalog": "claude-opus-5-5,claude-sonnet-5-5,claude-fable-5-2,claude-haiku-5-5",
                "legacy": [
                    "claude-fable-5-1",
                    "claude-haiku-4-5",
                    "claude-sonnet-5",
                    "claude-opus-5",
                    "claude-fable-5",
                    "claude-opus-4-8",
                    "claude-opus-4-7",
                    "claude-opus-4-6",
                    "claude-sonnet-4-6"
                ],
                "noise": [
                    "claude-haiku-4-5-20251001",
                    "claude-opus-4-5-20251101",
                    "claude-sonnet-5-5-fast",
                    "claude-sonnet-5-5[1m]",
                    "claude-opus-5-5@20260101"
                ]
            },
            "projects": {
                "/workspace/demo": {
                    "lastModelUsage": {
                        "claude-opus-4-6": { "inputTokens": 10 },
                        "claude-haiku-4-5-20251001": { "inputTokens": 5 }
                    }
                }
            }
        })
        .to_string();

        let extracted = extract_claude_models_from_json(&sample_claude_json);
        assert!(extracted.contains(&"claude-opus-5-5".to_string()));
        assert!(extracted.contains(&"claude-sonnet-5-5".to_string()));
        assert!(extracted.contains(&"claude-fable-5-2".to_string()));
        assert!(extracted.contains(&"claude-haiku-5-5".to_string()));
        assert!(extracted.contains(&"claude-opus-5".to_string()));
        assert!(extracted.contains(&"claude-sonnet-5".to_string()));
        assert!(extracted.contains(&"claude-fable-5".to_string()));
        assert!(!extracted.iter().any(|s| s.contains("20251001") || s.contains("20251101")));
        assert!(!extracted.iter().any(|s| s.contains("fast") || s.contains("[1m]") || s.contains('@')));

        // Also feed noisy variants directly into finalize_claude_models to verify pruning
        let mut raw_models: Vec<ProviderModel> = extracted
            .into_iter()
            .map(|id| {
                let label = format_claude_model_label(&id);
                build_claude_model(id, label)
            })
            .collect();
        for noisy in [
            "claude-haiku-4-5-20251001",
            "claude-opus-4-5-20251101",
            "claude-sonnet-5-5-fast",
            "claude-sonnet-5-5[1m]",
            "claude-sonnet-4-6[1m]",
            "opus",
            "haiku",
        ] {
            raw_models.push(build_claude_model(
                noisy.into(),
                format_claude_model_label(noisy),
            ));
        }

        let finalized = finalize_claude_models(raw_models);
        let flagships: Vec<&ProviderModel> = finalized
            .iter()
            .filter(|m| m.tier.as_deref() == Some("flagship"))
            .collect();
        let flagship_ids: Vec<&str> = flagships.iter().map(|m| m.id.as_str()).collect();
        let flagship_labels: Vec<&str> = flagships.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(
            flagship_ids,
            vec![
                "claude-opus-5-5",
                "claude-sonnet-5-5",
                "claude-fable-5-2",
                "claude-haiku-5-5",
            ]
        );
        assert_eq!(
            flagship_labels,
            vec![
                "Claude Opus 5.5",
                "Claude Sonnet 5.5",
                "Claude Fable 5.2",
                "Claude Haiku 5.5",
            ]
        );
        assert_eq!(flagships[0].role.as_deref(), Some("Most capable"));
        assert_eq!(flagships[1].role.as_deref(), Some("Balanced"));
        assert_eq!(flagships[2].role.as_deref(), Some("Requires usage credits"));
        assert_eq!(flagships[3].role.as_deref(), Some("Fast"));

        let secondaries: Vec<&ProviderModel> = finalized
            .iter()
            .filter(|m| m.tier.as_deref() == Some("secondary"))
            .collect();
        let secondary_labels: Vec<&str> = secondaries.iter().map(|m| m.label.as_str()).collect();
        assert_eq!(
            secondary_labels,
            vec![
                "Claude Fable 5.1",
                "Claude Opus 5",
                "Claude Sonnet 5",
                "Claude Fable 5",
                "Claude Opus 4.8",
                "Claude Opus 4.7",
                "Claude Opus 4.6",
                "Claude Sonnet 4.6",
                "Claude Haiku 4.5",
            ]
        );
        for s in &secondaries {
            if s.id.contains("fable") {
                assert_eq!(s.role.as_deref(), Some("Requires usage credits"));
            } else {
                assert_eq!(s.role.as_deref(), Some("Previous generation"));
            }
        }
        // Dated snapshots, -fast, duplicate [1m], and redundant bare aliases must all be gone
        assert!(!finalized.iter().any(|m| {
            m.id.contains("20251001")
                || m.id.contains("20251101")
                || m.id.contains("-fast")
                || m.id.contains("[1m]")
                || m.id == "opus"
                || m.id == "haiku"
        }));
    }

    #[test]
    fn universal_model_metadata_billing_kinds_local_humanization_and_vendors() {
        // 1. All 4 billing kinds: subscription, api, gateway, local
        assert_eq!(infer_billing_kind("claude"), "subscription");
        assert_eq!(infer_billing_kind("agy:gemini-4-neon-high"), "subscription");
        assert_eq!(infer_billing_kind("codex:gpt-5-codex"), "subscription");
        assert_eq!(infer_billing_kind("openai:gpt-5.4"), "api");
        assert_eq!(infer_billing_kind("anthropic:claude-opus-5-5"), "api");
        assert_eq!(infer_billing_kind("gemini:gemini-2.5-pro"), "api");
        assert_eq!(infer_billing_kind("deepseek:deepseek-r1"), "api");
        assert_eq!(infer_billing_kind("groq:llama-3.3-70b-versatile"), "api");
        assert_eq!(infer_billing_kind("xai:grok-3"), "api");
        assert_eq!(infer_billing_kind("mistral:mistral-large-latest"), "api");
        assert_eq!(infer_billing_kind("openrouter:anthropic/claude-sonnet-5.5"), "gateway");
        assert_eq!(infer_billing_kind("vercel:google/gemini-4-carbon"), "gateway");
        assert_eq!(infer_billing_kind("together:meta-llama/Llama-3.3-70B-Instruct-Turbo"), "gateway");
        assert_eq!(infer_billing_kind("litellm:openai/gpt-5"), "gateway");
        assert_eq!(infer_billing_kind("gateway:deepseek/deepseek-r1"), "gateway");
        assert_eq!(infer_billing_kind("ollama:qwen2.5-coder:32b"), "local");
        assert_eq!(infer_billing_kind("lmstudio:llama3.3:70b"), "local");
        assert_eq!(infer_billing_kind("vllm:deepseek-r1:14b"), "local");
        assert_eq!(infer_billing_kind("local:phi4:14b"), "local");

        // 2. Local quantized tag humanization
        let qwen = build_local_model("Ollama", "qwen2.5-coder:32b-instruct-q4_K_M");
        assert_eq!(qwen.label, "Qwen 2.5 Coder");
        assert_eq!(qwen.role.as_deref(), Some("32B · Q4 · Local"));
        assert_eq!(qwen.billing_kind.as_deref(), Some("local"));
        assert_eq!(qwen.upstream_vendor.as_deref(), Some("qwen"));
        assert_eq!(qwen.supported_efforts.as_deref(), Some(&[][..]));

        let llama = build_local_model("Ollama", "llama3.3:70b");
        assert_eq!(llama.label, "Llama 3.3");
        assert_eq!(llama.role.as_deref(), Some("70B · Local"));
        assert_eq!(llama.billing_kind.as_deref(), Some("local"));
        assert_eq!(llama.upstream_vendor.as_deref(), Some("meta"));

        let deepseek = build_local_model("LM Studio", "deepseek-r1:14b");
        assert_eq!(deepseek.label, "DeepSeek R1");
        assert_eq!(deepseek.role.as_deref(), Some("14B · Local"));
        assert_eq!(deepseek.billing_kind.as_deref(), Some("local"));
        assert_eq!(deepseek.upstream_vendor.as_deref(), Some("deepseek"));

        // 3. Aggregator & direct API upstream_vendor extraction and clean labels
        let or_claude = build_external_model("openrouter:anthropic/claude-sonnet-5.5");
        assert_eq!(or_claude.billing_kind.as_deref(), Some("gateway"));
        assert_eq!(or_claude.upstream_vendor.as_deref(), Some("anthropic"));
        assert_eq!(or_claude.label, "Claude Sonnet 5.5");
        assert_eq!(or_claude.role.as_deref(), Some("via OpenRouter"));

        let vc_gemini = build_external_model("vercel:google/gemini-4-carbon");
        assert_eq!(vc_gemini.billing_kind.as_deref(), Some("gateway"));
        assert_eq!(vc_gemini.upstream_vendor.as_deref(), Some("google"));
        assert_eq!(vc_gemini.label, "Gemini 4 Carbon");
        assert_eq!(vc_gemini.role.as_deref(), Some("via Vercel"));

        let or_xai = build_external_model("openrouter:x-ai/grok-3");
        assert_eq!(or_xai.billing_kind.as_deref(), Some("gateway"));
        assert_eq!(or_xai.upstream_vendor.as_deref(), Some("xai"));
        assert_eq!(or_xai.label, "Grok 3");

        let api_openai = build_external_model("openai:gpt-5.4");
        assert_eq!(api_openai.billing_kind.as_deref(), Some("api"));
        assert_eq!(api_openai.upstream_vendor.as_deref(), Some("openai"));
        assert_eq!(api_openai.label, "GPT-5.4");

        let api_mistral = build_external_model("mistral:mistral-large-latest");
        assert_eq!(api_mistral.billing_kind.as_deref(), Some("api"));
        assert_eq!(api_mistral.upstream_vendor.as_deref(), Some("mistral"));
        assert_eq!(api_mistral.label, "Mistral Large");

        // 4. CamelCase JSON serialization emits billingKind and upstreamVendor cleanly
        let serialized = serde_json::to_value(&or_claude).unwrap();
        assert_eq!(serialized["billingKind"], "gateway");
        assert_eq!(serialized["upstreamVendor"], "anthropic");

        // 5. Subscription providers in list_providers() expose billingKind = "subscription"
        let _mode = super::super::override_test_adapter_mode(true);
        let snap = list_providers();
        for p in &snap.providers {
            assert_eq!(p.billing_kind.as_deref(), Some("subscription"));
            for m in &p.model_items {
                assert_eq!(m.billing_kind.as_deref(), Some("subscription"));
            }
        }
    }
}
