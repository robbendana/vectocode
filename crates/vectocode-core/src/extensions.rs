use crate::db::{Db, DbResult, now_ms};
use crate::settings::ResolvedSettings;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSummary {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub path: String,
    pub scope: String,
}

pub type SkillInfo = SkillSummary;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleDocument {
    pub source: String,
    pub scope: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfigResponse {
    pub global: Value,
    pub project: Value,
    pub inherited: InheritedMcpReport,
    pub available: InheritedMcpReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InheritedMcpReport {
    pub claude: Vec<String>,
    pub agy: Vec<String>,
    pub codex: Vec<String>,
}

pub fn global_mcp_path(data_dir: &Path) -> PathBuf {
    data_dir.join("mcp_config.json")
}

pub fn project_mcp_path(project_root: &Path) -> PathBuf {
    project_root.join(".vectocode").join("mcp_config.json")
}

fn read_mcp_file(path: &Path) -> Value {
    if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
        return json!({ "mcpServers": {} });
    }
    if !path.exists() {
        return json!({ "mcpServers": {} });
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v.is_object())
        .map(|mut v| {
            if v.get("mcpServers").is_none() {
                v["mcpServers"] = json!({});
            }
            v
        })
        .unwrap_or_else(|| json!({ "mcpServers": {} }))
}

fn push_unique_names(dst: &mut Vec<String>, names: impl IntoIterator<Item = String>) {
    for n in names {
        let trimmed = n.trim().to_string();
        if !trimmed.is_empty() && !dst.contains(&trimmed) {
            dst.push(trimmed);
        }
    }
}

fn read_mcp_server_names(path: &Path) -> Vec<String> {
    let v = read_mcp_file(path);
    v["mcpServers"]
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default()
}

fn read_dir_plugin_names(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    names
}

fn parse_codex_toml_mcp_names(path: &Path) -> Vec<String> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if let Some(rest) = trimmed
            .strip_prefix("[mcp_servers.")
            .and_then(|s| s.strip_suffix(']'))
        {
            let name = rest
                .split('.')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"');
            if !name.is_empty() && !out.contains(&name.to_string()) {
                out.push(name.to_string());
            }
        }
    }
    out
}

fn scan_available_cli_tools(data_dir: &Path) -> InheritedMcpReport {
    let home = crate::connector_grants::profile_home(data_dir);
    let codex_home = crate::connector_grants::codex_home(&home);

    let mut claude = Vec::new();
    push_unique_names(
        &mut claude,
        read_mcp_server_names(&home.join(".claude.json")),
    );
    push_unique_names(
        &mut claude,
        read_mcp_server_names(&home.join(".claude/settings.json")),
    );
    if let Ok(raw) = std::fs::read_to_string(home.join(".claude/settings.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
        && let Some(obj) = v["enabledPlugins"].as_object()
    {
        for (k, val) in obj {
            if val.as_bool() == Some(true) {
                let short = k.split('@').next().unwrap_or(k).to_string();
                push_unique_names(&mut claude, [short]);
            }
        }
    }
    push_unique_names(
        &mut claude,
        read_dir_plugin_names(&home.join(".claude/plugins")),
    );

    let mut agy = Vec::new();
    push_unique_names(
        &mut agy,
        read_mcp_server_names(&home.join(".gemini/config/mcp_config.json")),
    );
    push_unique_names(
        &mut agy,
        read_mcp_server_names(&home.join(".gemini/antigravity/mcp_config.json")),
    );
    push_unique_names(
        &mut agy,
        read_dir_plugin_names(&home.join(".gemini/config/plugins")),
    );
    push_unique_names(
        &mut agy,
        read_dir_plugin_names(&home.join(".gemini/antigravity/plugins")),
    );

    let mut codex = Vec::new();
    push_unique_names(
        &mut codex,
        read_mcp_server_names(&codex_home.join("mcp_config.json")),
    );
    push_unique_names(
        &mut codex,
        parse_codex_toml_mcp_names(&codex_home.join("config.toml")),
    );

    InheritedMcpReport { claude, agy, codex }
}

/// Reads Layer 2 VectoCode MCP configs (global + project) and Layer 1 CLI-inherited servers
/// (only active in `inherited` when explicitly opted in per project via `cliInheritance.*`,
/// while `available` reports discovered local CLI tools/plugins).
pub fn get_mcp_config(
    data_dir: &Path,
    project_root: Option<&Path>,
    settings: &ResolvedSettings,
) -> McpConfigResponse {
    let global = read_mcp_file(&global_mcp_path(data_dir));
    let project = project_root
        .map(|r| read_mcp_file(&project_mcp_path(r)))
        .unwrap_or_else(|| json!({ "mcpServers": {} }));

    let inherit_claude = settings.effective["cliInheritance"]["claude"]
        .as_bool()
        .unwrap_or(false);
    let inherit_agy = settings.effective["cliInheritance"]["agy"]
        .as_bool()
        .unwrap_or(false);
    let inherit_codex = settings.effective["cliInheritance"]["codex"]
        .as_bool()
        .unwrap_or(false);

    let available = scan_available_cli_tools(data_dir);
    let claude = if inherit_claude {
        available.claude.clone()
    } else {
        Vec::new()
    };
    let agy = if inherit_agy {
        available.agy.clone()
    } else {
        Vec::new()
    };
    let codex = if inherit_codex {
        available.codex.clone()
    } else {
        Vec::new()
    };

    McpConfigResponse {
        global,
        project,
        inherited: InheritedMcpReport { claude, agy, codex },
        available,
    }
}

pub fn save_mcp_config(
    data_dir: &Path,
    scope: &str,
    project_root: Option<&Path>,
    mcp_servers: Value,
) -> Result<(), String> {
    let path = match scope {
        "global" => global_mcp_path(data_dir),
        "project" => {
            let root = project_root.ok_or_else(|| {
                "A project must be selected to save project MCP configuration.".to_string()
            })?;
            project_mcp_path(root)
        }
        other => return Err(format!("Unsupported MCP scope '{other}'.")),
    };
    if !mcp_servers.is_object() {
        return Err("Enter a JSON object of named tools. Existing tools are unchanged.".into());
    }
    let mut saved = existing_mcp_config(&path)?;
    saved["mcpServers"] = mcp_servers;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    // Never truncate the working configuration while preparing a replacement.
    let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts
        .open(&tmp)
        .map_err(|_| "Could not prepare the tool list.")?;
    let result = (|| -> std::io::Result<()> {
        serde_json::to_writer_pretty(&file, &saved)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, &path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return Err("Could not save the tool list. Existing tools are unchanged.".into());
    }
    Ok(())
}

pub(crate) fn existing_mcp_config(path: &Path) -> Result<Value, String> {
    let invalid = "Could not read the saved tool list. Repair it before making changes.";
    if path.is_symlink() || path.parent().is_some_and(Path::is_symlink) {
        return Err("Choose a regular VectoCode configuration file and directory.".into());
    }
    let body = match std::fs::read_to_string(path) {
        Ok(body) => body,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({"mcpServers":{}})),
        Err(_) => return Err(invalid.into()),
    };
    let config: Value = serde_json::from_str(&body).map_err(|_| invalid)?;
    if !config["mcpServers"].is_object() {
        return Err(invalid.into());
    }
    Ok(config)
}

/// Progressive-disclosure SKILL.md scanner (reads only frontmatter name + short description).
pub fn scan_skills(data_dir: &Path, project_root: Option<&Path>) -> Vec<SkillSummary> {
    let mut skills = Vec::new();
    let mut seen = HashSet::new();

    if let Some(root) = project_root {
        for rel_dir in [".vectocode/skills", ".agents/skills"] {
            scan_skills_dir(&root.join(rel_dir), "project", &mut skills, &mut seen);
        }
    }
    scan_skills_dir(&data_dir.join("skills"), "global", &mut skills, &mut seen);
    skills
}

/// Alias for `scan_skills` used by Playbooks / Skills callers and tests.
pub fn discover_skills(data_dir: &Path, project_root: Option<&Path>) -> Vec<SkillInfo> {
    scan_skills(data_dir, project_root)
}

fn sanitize_skill_slug(raw_name: &str) -> Result<String, String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return Err("Playbook name is required.".to_string());
    }
    if trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
    {
        return Err("Playbook name cannot contain path separators or '..'.".to_string());
    }

    let mut slug = String::new();
    let mut last_dash = false;
    for ch in trimmed.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            slug.push(lower);
            last_dash = false;
        } else if !slug.is_empty() && !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    let truncated: String = slug.chars().take(48).collect();
    let clean = truncated.trim_end_matches('-').to_string();
    if clean.is_empty() {
        return Err("Playbook name must contain at least one letter or number.".to_string());
    }
    Ok(clean)
}

fn validate_skill_slug(slug: &str) -> Result<&str, String> {
    if slug.is_empty() || slug.len() > 64 {
        return Err("Playbook slug must be 1 to 64 characters.".to_string());
    }
    if slug.contains("..") || slug.contains('/') || slug.contains('\\') || slug.contains('\0') {
        return Err("Invalid playbook slug.".to_string());
    }
    if !slug
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(
            "Playbook slug may only use lowercase letters, numbers, hyphens, and underscores."
                .to_string(),
        );
    }
    Ok(slug)
}

fn skill_root_for_scope(
    data_dir: &Path,
    project_root: Option<&Path>,
    scope: &str,
) -> Result<(PathBuf, &'static str), String> {
    match scope.trim().to_ascii_lowercase().as_str() {
        "global" => Ok((data_dir.join("skills"), "global")),
        "project" => {
            let root = project_root.ok_or_else(|| {
                "A project must be selected to save or delete a project playbook.".to_string()
            })?;
            Ok((root.join(".vectocode").join("skills"), "project"))
        }
        other => Err(format!(
            "Unsupported playbook scope '{other}'. Use 'global' or 'project'."
        )),
    }
}

fn collapse_single_line(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Creates or updates a playbook (`SKILL.md`) inside `<project_root>/.vectocode/skills/<slug>`
/// or `<data_dir>/skills/<slug>`.
pub fn create_skill(
    data_dir: &Path,
    project_root: Option<&Path>,
    scope: &str,
    name: &str,
    description: &str,
    instructions: &str,
) -> Result<SkillInfo, String> {
    let (skills_root, norm_scope) = skill_root_for_scope(data_dir, project_root, scope)?;
    let slug = sanitize_skill_slug(name)?;

    let display_name = collapse_single_line(name);
    let body = instructions.trim();
    let mut clean_desc = collapse_single_line(description);
    if clean_desc.is_empty() {
        clean_desc = body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("Custom playbook")
            .chars()
            .take(160)
            .collect();
    }

    std::fs::create_dir_all(&skills_root).map_err(|e| e.to_string())?;
    let skill_dir = skills_root.join(&slug);
    std::fs::create_dir_all(&skill_dir).map_err(|e| e.to_string())?;

    let canon_root = std::fs::canonicalize(&skills_root).map_err(|e| e.to_string())?;
    let canon_dir = std::fs::canonicalize(&skill_dir).map_err(|e| e.to_string())?;
    if !canon_dir.starts_with(&canon_root) || canon_dir == canon_root {
        return Err("Refused to write playbook outside the allowed skills folder.".to_string());
    }

    let quoted_name = serde_json::to_string(&display_name).map_err(|e| e.to_string())?;
    let quoted_desc = serde_json::to_string(&clean_desc).map_err(|e| e.to_string())?;
    let markdown_body = if body.is_empty() {
        format!("# {display_name}\n\n{clean_desc}\n")
    } else {
        format!("{body}\n")
    };
    let content =
        format!("---\nname: {quoted_name}\ndescription: {quoted_desc}\n---\n\n{markdown_body}");

    let skill_file = skill_dir.join("SKILL.md");
    std::fs::write(&skill_file, content).map_err(|e| e.to_string())?;

    Ok(SkillInfo {
        slug,
        name: display_name,
        description: clean_desc,
        path: skill_file.to_string_lossy().replace('\\', "/"),
        scope: norm_scope.to_string(),
    })
}

/// Safely removes a playbook folder containing `SKILL.md` from `<project_root>/.vectocode/skills`
/// or `<data_dir>/skills`.
pub fn delete_skill(
    data_dir: &Path,
    project_root: Option<&Path>,
    scope: &str,
    slug: &str,
) -> Result<bool, String> {
    let (skills_root, _) = skill_root_for_scope(data_dir, project_root, scope)?;
    let valid_slug = validate_skill_slug(slug)?;
    if !skills_root.is_dir() {
        return Ok(false);
    }

    let skill_dir = skills_root.join(valid_slug);
    if !skill_dir.exists() {
        return Ok(false);
    }
    if !skill_dir.is_dir() || !skill_dir.join("SKILL.md").is_file() {
        return Err("Target folder is not a valid playbook containing SKILL.md.".to_string());
    }

    let canon_root = std::fs::canonicalize(&skills_root).map_err(|e| e.to_string())?;
    let canon_dir = std::fs::canonicalize(&skill_dir).map_err(|e| e.to_string())?;
    if !canon_dir.starts_with(&canon_root) || canon_dir == canon_root {
        return Err("Refused to delete folder outside the allowed skills root.".to_string());
    }

    std::fs::remove_dir_all(&skill_dir).map_err(|e| e.to_string())?;
    Ok(true)
}

fn scan_skills_dir(
    dir: &Path,
    scope: &str,
    out: &mut Vec<SkillSummary>,
    seen: &mut HashSet<String>,
) {
    if !dir.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        let (slug, skill_file) = if p.is_dir() {
            let folder = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("skill")
                .to_string();
            (folder, p.join("SKILL.md"))
        } else if p.file_name().and_then(|s| s.to_str()) == Some("SKILL.md") {
            let folder = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("skill")
                .to_string();
            (folder, p)
        } else {
            continue;
        };
        if !skill_file.is_file() {
            continue;
        }
        let Ok(raw) = std::fs::read_to_string(&skill_file) else {
            continue;
        };
        let (name, description) = parse_skill_frontmatter(&raw, &slug);
        if seen.insert(format!("{scope}:{slug}")) {
            out.push(SkillSummary {
                slug,
                name,
                description,
                path: skill_file.to_string_lossy().replace('\\', "/"),
                scope: scope.to_string(),
            });
        }
    }
}

fn parse_frontmatter_scalar(raw: &str) -> String {
    let t = raw.trim();
    if t.starts_with('"')
        && t.ends_with('"')
        && t.len() >= 2
        && let Ok(parsed) = serde_json::from_str::<String>(t)
    {
        return parsed;
    }
    t.trim_matches('"').trim_matches('\'').to_string()
}

fn parse_skill_frontmatter(raw: &str, fallback_name: &str) -> (String, String) {
    let mut name = fallback_name.to_string();
    let mut desc = String::new();
    let trimmed = raw.trim_start();
    if let Some(rest) = trimmed.strip_prefix("---")
        && let Some((fm, _body)) = rest.split_once("\n---")
    {
        for line in fm.lines() {
            let l = line.trim();
            if let Some(v) = l.strip_prefix("name:") {
                let n = parse_frontmatter_scalar(v);
                if !n.is_empty() {
                    name = n;
                }
            } else if let Some(v) = l.strip_prefix("description:") {
                let d = parse_frontmatter_scalar(v);
                if !d.is_empty() {
                    desc = d;
                }
            }
        }
    }
    if desc.is_empty() {
        desc = raw
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("---") && !l.starts_with('#'))
            .unwrap_or("Workspace skill")
            .chars()
            .take(160)
            .collect();
    }
    (name, desc)
}

/// Hierarchical rule resolver (`AGENTS.md`, `CLAUDE.md`, `.vectocode/rules.md`, global rules).
pub fn list_rules(data_dir: &Path, project_root: Option<&Path>) -> Vec<RuleDocument> {
    let mut rules = Vec::new();
    if let Some(root) = project_root {
        for filename in ["AGENTS.md", "CLAUDE.md", ".vectocode/rules.md"] {
            let p = root.join(filename);
            if p.is_file()
                && let Ok(content) = std::fs::read_to_string(&p)
            {
                rules.push(RuleDocument {
                    source: filename.to_string(),
                    scope: "project".to_string(),
                    content,
                });
            }
        }
    }
    let global_rules = data_dir.join("AGENTS.md");
    if global_rules.is_file()
        && let Ok(content) = std::fs::read_to_string(&global_rules)
    {
        rules.push(RuleDocument {
            source: "global/AGENTS.md".to_string(),
            scope: "global".to_string(),
            content,
        });
    }
    rules
}

pub fn save_rule(
    data_dir: &Path,
    project_root: Option<&Path>,
    source: &str,
    content: &str,
) -> Result<(), String> {
    let path = match source.trim() {
        "AGENTS.md" | "CLAUDE.md" | ".vectocode/rules.md" => {
            let root = project_root
                .ok_or_else(|| "A project must be selected to update project rules.".to_string())?;
            root.join(source.trim())
        }
        "global/AGENTS.md" => data_dir.join("AGENTS.md"),
        other => {
            return Err(format!(
                "Unsupported rule file '{other}'. Use AGENTS.md, CLAUDE.md, .vectocode/rules.md, or global/AGENTS.md."
            ));
        }
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, content).map_err(|e| e.to_string())
}

pub fn get_project_memory(db: &Db, project_id: &str) -> DbResult<String> {
    db.with(|c| {
        let content: Option<String> = c
            .query_row(
                "SELECT content FROM project_memory WHERE project_id = ?1",
                params![project_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(content.unwrap_or_default())
    })
}

pub fn set_project_memory(db: &Db, project_id: &str, content: &str) -> DbResult<()> {
    let now = now_ms();
    db.with(|c| {
        c.execute(
            "INSERT INTO project_memory (project_id, content, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(project_id) DO UPDATE SET content = ?2, updated_at = ?3",
            params![project_id, content, now],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_tool_saves_leave_both_scopes_intact() {
        let dir = std::env::temp_dir().join(format!("vc-tools-{}", uuid::Uuid::new_v4()));
        let data = dir.join("data");
        let project = dir.join("project");
        let global = json!({ "sample": { "command": "global-example" } });
        let local = json!({ "sample": { "command": "project-example" } });
        save_mcp_config(&data, "global", Some(&project), global.clone()).unwrap();
        save_mcp_config(&data, "project", Some(&project), local.clone()).unwrap();
        for scope in ["global", "project"] {
            for bad in [Value::Null, json!([]), json!(""), json!(false), json!(17)] {
                assert!(save_mcp_config(&data, scope, Some(&project), bad).is_err());
            }
        }
        assert!(save_mcp_config(&data, "project", None, json!({})).is_err());
        assert_eq!(read_mcp_file(&global_mcp_path(&data))["mcpServers"], global);
        assert_eq!(
            read_mcp_file(&project_mcp_path(&project))["mcpServers"],
            local
        );
        save_mcp_config(&data, "project", Some(&project), json!({})).unwrap();
        assert_eq!(
            read_mcp_file(&project_mcp_path(&project))["mcpServers"],
            json!({})
        );
        assert_eq!(read_mcp_file(&global_mcp_path(&data))["mcpServers"], global);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn create_discover_and_delete_skills_with_path_safety() {
        let dir = std::env::temp_dir().join(format!("vc-ext-skill-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.join("data");
        let project_root = dir.join("project");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&project_root).unwrap();

        // Reject traversal, empty names, and missing project root
        for bad in ["", "   ", "../evil", "foo/bar", "foo\\bar", "---"] {
            assert!(
                create_skill(
                    &data_dir,
                    Some(&project_root),
                    "global",
                    bad,
                    "desc",
                    "body"
                )
                .is_err(),
                "expected create_skill to reject name '{bad}'"
            );
        }
        assert!(
            create_skill(&data_dir, None, "project", "My Playbook", "desc", "body").is_err(),
            "project scope without project_root must fail"
        );

        // Create global skill
        let global_skill = create_skill(
            &data_dir,
            Some(&project_root),
            "global",
            "Plain-English Summarizer!",
            "Explains recent changes in everyday English.",
            "Always summarize what changed in 3 short plain-English bullets.",
        )
        .unwrap();
        assert_eq!(global_skill.slug, "plain-english-summarizer");
        assert_eq!(global_skill.name, "Plain-English Summarizer!");
        assert_eq!(global_skill.scope, "global");
        assert!(
            data_dir
                .join("skills/plain-english-summarizer/SKILL.md")
                .is_file()
        );

        // Create project skill
        let project_skill = create_skill(
            &data_dir,
            Some(&project_root),
            "project",
            "Pre-Launch Checker",
            "Checks links, tests, and leftover notes before shipping.",
            "Run the checklist and flag anything missing.",
        )
        .unwrap();
        assert_eq!(project_skill.slug, "pre-launch-checker");
        assert_eq!(project_skill.scope, "project");
        assert!(
            project_root
                .join(".vectocode/skills/pre-launch-checker/SKILL.md")
                .is_file()
        );

        // Max 48-char slug enforcement
        let long_skill = create_skill(
            &data_dir,
            Some(&project_root),
            "global",
            "This Is An Extraordinarily Long Playbook Name That Must Be Truncated Cleanly",
            "Long name test.",
            "Keep it concise.",
        )
        .unwrap();
        assert!(long_skill.slug.len() <= 48);
        assert!(!long_skill.slug.ends_with('-'));

        // discover_skills finds all created skills
        let found = discover_skills(&data_dir, Some(&project_root));
        assert!(
            found
                .iter()
                .any(|s| s.slug == "plain-english-summarizer" && s.scope == "global")
        );
        assert!(
            found
                .iter()
                .any(|s| s.slug == "pre-launch-checker" && s.scope == "project")
        );
        assert!(
            found
                .iter()
                .any(|s| s.slug == long_skill.slug && s.scope == "global")
        );

        // Reject unsafe delete slugs and folders without SKILL.md
        for bad_slug in ["", "../outside", "a/b", "a\\b", "BadCaps", "has space"] {
            assert!(
                delete_skill(&data_dir, Some(&project_root), "global", bad_slug).is_err(),
                "expected delete_skill to reject slug '{bad_slug}'"
            );
        }
        let non_skill_dir = data_dir.join("skills/not-a-skill");
        std::fs::create_dir_all(&non_skill_dir).unwrap();
        std::fs::write(non_skill_dir.join("notes.txt"), "keep me").unwrap();
        assert!(delete_skill(&data_dir, Some(&project_root), "global", "not-a-skill").is_err());
        assert!(non_skill_dir.join("notes.txt").is_file());

        // Clean deletion for project and global skills
        assert!(
            delete_skill(
                &data_dir,
                Some(&project_root),
                "project",
                "pre-launch-checker"
            )
            .unwrap()
        );
        assert!(
            !delete_skill(
                &data_dir,
                Some(&project_root),
                "project",
                "pre-launch-checker"
            )
            .unwrap()
        );
        assert!(
            delete_skill(
                &data_dir,
                Some(&project_root),
                "global",
                "plain-english-summarizer"
            )
            .unwrap()
        );
        assert!(delete_skill(&data_dir, Some(&project_root), "global", &long_skill.slug).unwrap());

        let remaining = discover_skills(&data_dir, Some(&project_root));
        assert!(remaining.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
