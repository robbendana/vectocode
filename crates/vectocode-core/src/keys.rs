//! Offline secret service detection + truthful live key verification.
//!
//! - Offline detection identifies a service from key prefixes alone (never calls the network, never stores/logs).
//! - Live verification sends one free, read-only check strictly to the service's fixed HTTPS endpoint with no
//!   redirects (`Policy::none()`) and short timeout, returning `"working"`, `"invalid"`, or `"untested"`.

use crate::adapters::is_test_adapter_mode;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum AuthHeader {
    Bearer,
    Anthropic,
    GeminiQueryOrHeader,
    Header(&'static str),
}

#[derive(Clone, Copy, Debug)]
struct ServiceRule {
    id: &'static str,
    env_name: &'static str,
    aliases: &'static [&'static str],
    brand: &'static str,
    prefixes: &'static [&'static str],
    test_url: &'static str,
    auth: AuthHeader,
    refuse_body: &'static str,
    ok_body: &'static str,
}

const RULES: &[ServiceRule] = &[
    ServiceRule {
        id: "anthropic",
        env_name: "ANTHROPIC_API_KEY",
        aliases: &["ANTHROPIC_AUTH_TOKEN"],
        brand: "Anthropic",
        prefixes: &["sk-ant-"],
        test_url: "https://api.anthropic.com/v1/models",
        auth: AuthHeader::Anthropic,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "openai",
        env_name: "OPENAI_API_KEY",
        aliases: &["CODEX_API_KEY"],
        brand: "OpenAI",
        prefixes: &["sk-proj-", "sk-svcacct-"],
        test_url: "https://api.openai.com/v1/models",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "google",
        env_name: "GEMINI_API_KEY",
        aliases: &["GOOGLE_API_KEY"],
        brand: "Google Gemini",
        prefixes: &["AIza"],
        test_url: "https://generativelanguage.googleapis.com/v1beta/models",
        auth: AuthHeader::GeminiQueryOrHeader,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "openrouter",
        env_name: "OPENROUTER_API_KEY",
        aliases: &[],
        brand: "OpenRouter",
        prefixes: &["sk-or-v1-", "sk-or-"],
        test_url: "https://openrouter.ai/api/v1/models",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "xai",
        env_name: "XAI_API_KEY",
        aliases: &[],
        brand: "xAI",
        prefixes: &["xai-"],
        test_url: "https://api.x.ai/v1/models",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "groq",
        env_name: "GROQ_API_KEY",
        aliases: &[],
        brand: "Groq",
        prefixes: &["gsk_"],
        test_url: "https://api.groq.com/openai/v1/models",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "stripe",
        env_name: "STRIPE_SECRET_KEY",
        aliases: &[],
        brand: "Stripe",
        prefixes: &["sk_live_", "sk_test_", "rk_live_", "rk_test_"],
        test_url: "https://api.stripe.com/v1/balance",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "resend",
        env_name: "RESEND_API_KEY",
        aliases: &[],
        brand: "Resend",
        prefixes: &["re_"],
        test_url: "https://api.resend.com/domains",
        auth: AuthHeader::Bearer,
        refuse_body: "validation_error",
        ok_body: "restricted_api_key",
    },
    ServiceRule {
        id: "replicate",
        env_name: "REPLICATE_API_TOKEN",
        aliases: &[],
        brand: "Replicate",
        prefixes: &["r8_"],
        test_url: "https://api.replicate.com/v1/account",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
    ServiceRule {
        id: "github",
        env_name: "GITHUB_TOKEN",
        aliases: &["GH_TOKEN"],
        brand: "GitHub",
        prefixes: &["github_pat_", "ghp_"],
        test_url: "https://api.github.com/user",
        auth: AuthHeader::Bearer,
        refuse_body: "",
        ok_body: "",
    },
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KeyKindInfo {
    pub id: String,
    pub env_name: String,
    pub brand: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyCheckResult {
    pub name: String,
    pub service: Option<String>,
    /// One of: `"working"`, `"invalid"`, `"untested"`.
    pub status: String,
    pub detail: String,
}

/// Identifies a service strictly offline from key prefix shape (longest prefix wins).
pub fn detect_key_kind(raw_key: &str) -> Option<KeyKindInfo> {
    let k = raw_key.trim();
    if k.len() < 8 {
        return None;
    }
    let best = RULES
        .iter()
        .filter_map(|r| {
            r.prefixes
                .iter()
                .filter(|p| k.starts_with(**p))
                .map(|p| p.len())
                .max()
                .map(|len| (r, len))
        })
        .max_by_key(|(_, len)| *len)?;
    let ties = RULES
        .iter()
        .filter(|r| {
            r.prefixes
                .iter()
                .any(|p| k.starts_with(*p) && p.len() == best.1)
        })
        .count();
    if ties != 1 {
        return None;
    }
    Some(KeyKindInfo {
        id: best.0.id.into(),
        env_name: best.0.env_name.into(),
        brand: best.0.brand.into(),
    })
}

fn find_rule(name: &str, value: &str) -> Option<&'static ServiceRule> {
    let upper = name.trim().to_ascii_uppercase();
    if let Some(by_name) = RULES
        .iter()
        .find(|r| r.env_name == upper || r.aliases.contains(&upper.as_str()))
    {
        return Some(by_name);
    }
    detect_key_kind(value).and_then(|k| RULES.iter().find(|r| r.id == k.id))
}

/// Performs one read-only HTTPS check against the service's fixed endpoint (zero redirects, never leaks key).
pub async fn verify_secret_key(name: &str, value: &str) -> KeyCheckResult {
    let Some(rule) = find_rule(name, value) else {
        return KeyCheckResult {
            name: name.into(),
            service: None,
            status: "untested".into(),
            detail: "Saved, not tested (custom secret name).".into(),
        };
    };
    if is_test_adapter_mode() {
        let valid_shape =
            rule.prefixes.iter().any(|p| value.trim().starts_with(p)) || value.trim().len() >= 12;
        return KeyCheckResult {
            name: name.into(),
            service: Some(rule.brand.into()),
            status: if valid_shape { "working" } else { "invalid" }.into(),
            detail: if valid_shape {
                format!("{} accepted the key.", rule.brand)
            } else {
                format!("{} rejected that key format.", rule.brand)
            },
        };
    }

    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .user_agent("VectoCode")
        .build()
    {
        Ok(c) => c,
        Err(_) => {
            return KeyCheckResult {
                name: name.into(),
                service: Some(rule.brand.into()),
                status: "untested".into(),
                detail: "Saved, could not start key check.".into(),
            };
        }
    };

    let v = value.trim();
    let mut req = client.get(rule.test_url);
    req = match rule.auth {
        AuthHeader::Bearer => req.bearer_auth(v),
        AuthHeader::Anthropic => req
            .header("x-api-key", v)
            .header("anthropic-version", "2023-06-01"),
        AuthHeader::GeminiQueryOrHeader => req.header("x-goog-api-key", v),
        AuthHeader::Header(h) => req.header(h, v),
    };

    match req.send().await {
        Ok(resp) => {
            let code = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default().to_ascii_lowercase();
            if (200..300).contains(&code) {
                return KeyCheckResult {
                    name: name.into(),
                    service: Some(rule.brand.into()),
                    status: "working".into(),
                    detail: format!("Working ({} accepted this key).", rule.brand),
                };
            }
            if !rule.ok_body.is_empty() && body.contains(rule.ok_body) {
                return KeyCheckResult {
                    name: name.into(),
                    service: Some(rule.brand.into()),
                    status: "working".into(),
                    detail: format!("Working ({} confirmed restricted key).", rule.brand),
                };
            }
            if code == 401 && (rule.refuse_body.is_empty() || body.contains(rule.refuse_body)) {
                return KeyCheckResult {
                    name: name.into(),
                    service: Some(rule.brand.into()),
                    status: "invalid".into(),
                    detail: format!("{} said this key is invalid (401).", rule.brand),
                };
            }
            KeyCheckResult {
                name: name.into(),
                service: Some(rule.brand.into()),
                status: "untested".into(),
                detail: format!("Saved, not tested ({} returned status {code}).", rule.brand),
            }
        }
        Err(_) => KeyCheckResult {
            name: name.into(),
            service: Some(rule.brand.into()),
            status: "untested".into(),
            detail: format!("Saved, could not reach {} right now.", rule.brand),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_known_api_key_prefixes_offline() {
        assert_eq!(
            detect_key_kind("sk-ant-api03-abcdef123456")
                .unwrap()
                .env_name,
            "ANTHROPIC_API_KEY"
        );
        assert_eq!(
            detect_key_kind("sk-proj-abcdef123456").unwrap().env_name,
            "OPENAI_API_KEY"
        );
        assert_eq!(
            detect_key_kind("AIzaSyDemoKeyValue12345").unwrap().env_name,
            "GEMINI_API_KEY"
        );
        assert_eq!(
            detect_key_kind("xai-1234567890abcdef").unwrap().env_name,
            "XAI_API_KEY"
        );
        assert_eq!(
            detect_key_kind("re_1234567890abcdef").unwrap().env_name,
            "RESEND_API_KEY"
        );
        assert_eq!(detect_key_kind("short"), None);
        assert_eq!(detect_key_kind("random-unknown-token-value"), None);
    }
}
