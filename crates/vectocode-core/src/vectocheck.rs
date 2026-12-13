//! Native VectoCheck. Rules are data, never executable project scripts.
//! Only the bundled policy may govern live tools.
use crate::{
    git::{list_files, read_file_content, workspace_child},
    vault::SecretMasker,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::Path, rc::Rc};
use vectocheck_validator::{
    PolicyVerdict,
    runtime::{Bindings, Engine, Value as Air},
    verify_air_source, verify_policy,
};

const POLICY: &str = include_str!("desktop-gate.air");

pub fn gate(tool: &str) -> &'static str {
    let Ok(engine) = Engine::load(POLICY) else {
        return "block";
    };
    let engine = Rc::new(engine);
    let Ok(mut instance) = engine.with_bindings(Bindings::new(), 5000) else {
        return "block";
    };
    let answer = instance.call("decide", vec![Air::str(tool)]);
    match answer.as_variant() {
        Some(("Ok", [decision])) => match decision.as_variant() {
            Some(("Allow", [])) => "allow",
            Some(("Ask", [])) => "ask",
            _ => "block",
        },
        _ => "block",
    }
}

fn check(src: &str, path: &str, mask: &SecretMasker) -> Value {
    let stamp = format!("{:x}", Sha256::digest(src));
    let Ok(module) = verify_air_source(src) else {
        return json!({"path":path,"hash":stamp,"status":"invalid"});
    };
    let mut entries = vec![];
    for entry in module.functions.iter().take(8) {
        let report = verify_policy(src, entry, 20_000);
        let status = match report.verdict {
            PolicyVerdict::Verified if report.activation_eligible => "verified",
            PolicyVerdict::Refuted => "refuted",
            _ => "inconclusive",
        };
        entries.push(json!({"name":mask.mask(entry),"status":status,"reason":report.reason_code,
            "example":report.witness_json.map(|w|mask.mask(&w).chars().take(500).collect::<String>())}));
    }
    let status = if entries.iter().any(|v| v["status"] == "refuted") {
        "refuted"
    } else if entries.is_empty()
        || entries.len() != module.functions.len()
        || entries.iter().any(|v| v["status"] != "verified")
    {
        "inconclusive"
    } else {
        "verified"
    };
    json!({"path":path,"hash":stamp,"status":status,"entries":entries,"total":module.functions.len()})
}

/// Limit unattended work. Skip links, incomplete reads and redacted content.
/// Verify the exact bytes or report that this rule could not be checked.
pub fn rules(dir: &Path, mask: &SecretMasker) -> Vec<Value> {
    let folder = ".vectocheck";
    let Ok(root) = workspace_child(dir, folder) else {
        return vec![json!({"path":folder,"status":"unavailable"})];
    };
    if !root.exists() {
        return vec![];
    }
    let Ok(files) = list_files(dir, folder, false) else {
        return vec![json!({"path":folder,"status":"unavailable"})];
    };
    let mut out = vec![];
    for f in files
        .into_iter()
        .filter(|f| f.name.ends_with(".air") && f.kind == "file")
    {
        if out.len() == 8 {
            out.push(json!({"path":folder,"status":"limit"}));
            break;
        }
        let path = mask.mask(&f.path);
        let unavailable = || json!({"path":path,"status":"unavailable"});
        let item = match read_file_content(dir, &f.path, mask) {
            Ok(file)
                if !file.binary
                    && !file.redacted
                    && file.size <= 16_384
                    && file.size == file.content.len() as u64
                    && !file.content.contains('\u{fffd}')
                    && file.path == f.path =>
            {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    check(&file.content, &path, mask)
                }))
                .unwrap_or_else(|_| unavailable())
            }
            _ => unavailable(),
        };
        out.push(item);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_policy_rehearsal() {
        assert_eq!(gate("browser_snapshot"), "allow");
        assert_eq!(gate("browser_click"), "ask");
        assert_eq!(gate("computer_press"), "ask");
        assert_eq!(gate("browser_vault_login"), "block");
        assert_eq!(gate("unknown"), "block");
    }
}
