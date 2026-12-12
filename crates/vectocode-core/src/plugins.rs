//! Local, declarative prompt plugins. Installing never writes repository files,
//! grants a tool, launches a program or sends text to a provider.
use crate::commands::{CommandExecutionResult, CommandInfo};
use crate::db::{Db, DbError};
use crate::vault::SecretMasker;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;

#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("{0}")]
    Invalid(String),
    #[error(
        "This ID may already exist in another scope, or the plugin or project changed. Refresh Plugins and review it again."
    )]
    Changed,
    #[error("Plugin storage is unavailable.")]
    Storage(#[from] DbError),
}

type Result<T> = std::result::Result<T, PluginError>;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub name: String,
    pub description: String,
    pub prompt: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u8,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub commands: Vec<Entry>,
    #[serde(default)]
    pub skills: Vec<Entry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Installed {
    pub scope: String,
    pub excluded: bool,
    pub manifest: Manifest,
    pub enabled: bool,
    pub revision: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    pub scope: String,
    pub project_id: String,
    pub action: String,
    pub id: String,
    pub expected_revision: Option<String>,
    pub manifest: Option<Manifest>,
}

fn invalid(reason: &str) -> PluginError {
    PluginError::Invalid(reason.into())
}

fn slug(value: &str) -> bool {
    (1..=36).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn text(value: &str, limit: usize, multiline: bool, masker: &SecretMasker) -> bool {
    value.len() <= limit
        && !value.chars().any(|c| {
            (c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
                || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
        && masker.mask(value) == value
}

fn ordinary_prompt(value: &str) -> bool {
    let first = value.trim();
    !first.is_empty() && !first.starts_with(['!', '/']) && first != "?"
}

impl Manifest {
    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.commands.iter().chain(self.skills.iter())
    }
    fn validate(&self, masker: &SecretMasker, existing: &[CommandInfo]) -> Result<String> {
        if self.format != 1 || !slug(&self.id) {
            return Err(invalid(
                "Use plugin format 1 and a lowercase ID starting with a letter, up to 36 letters, digits or hyphens.",
            ));
        }
        if self.name.trim().is_empty()
            || !text(&self.name, 96, false, masker)
            || !text(&self.description, 512, false, masker)
        {
            return Err(invalid(
                "Check the name and description. Remove secrets or control characters.",
            ));
        }
        if !(1..=32).contains(&(self.commands.len() + self.skills.len())) {
            return Err(invalid(
                "Add between 1 and 32 commands and skills in total.",
            ));
        }
        let mut names = HashSet::new();
        for e in self.entries() {
            if !slug(&e.name) || !names.insert(&e.name) {
                return Err(invalid(
                    "Each command or skill needs a unique lowercase name starting with a letter, up to 36 letters, digits or hyphens.",
                ));
            }
            if e.description.trim().is_empty()
                || !text(&e.description, 256, false, masker)
                || !text(&e.prompt, 16384, true, masker)
                || !ordinary_prompt(&e.prompt)
            {
                return Err(invalid(
                    "Use a short description and ordinary prompt text. Remove secrets, slash or shell commands and control characters.",
                ));
            }
            let cmd = format!("/{}:{}", self.id, e.name);
            if existing.iter().any(|c| {
                c.name.eq_ignore_ascii_case(&cmd)
                    || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(&cmd))
            }) {
                return Err(invalid(
                    "A built-in or custom command already has this name. Rename the plugin entry.",
                ));
            }
        }
        let raw = serde_json::to_string(self).map_err(|_| invalid("Invalid plugin data."))?;
        if raw.len() > 65536 {
            return Err(invalid("A plugin can contain up to 64 KiB of JSON."));
        }
        Ok(raw)
    }
}

pub fn list(db: &Db, pid: &str) -> Result<Vec<Installed>> {
    let rows=db.with(|c|{
        let mut s=c.prepare(
            "SELECT p.manifest_json,p.enabled,p.revision,'project',0
             FROM prompt_plugins p JOIN projects x ON x.id=p.project_id
             WHERE p.project_id=?1 AND x.archived=0
             UNION ALL
             SELECT w.manifest_json,w.enabled,w.revision,'workspace',
                 EXISTS (SELECT 1 FROM prompt_plugin_exclusions e WHERE e.plugin_id=w.plugin_id AND e.project_id=?1)
             FROM workspace_prompt_plugins w
             WHERE ?1='default' OR EXISTS (SELECT 1 FROM projects WHERE id=?1 AND archived=0)
             ORDER BY 4 DESC,1"
        )?;
        let rows=s.query_map([pid],|r|Ok((r.get::<_,String>(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<_>,_>>()?)
    })?;
    rows.into_iter()
        .map(|(raw, enabled, revision, scope, excluded)| {
            let manifest = serde_json::from_str(&raw).map_err(|_| {
                invalid("A stored plugin is unreadable. Restore a reviewed export.")
            })?;
            Ok(Installed {
                manifest,
                enabled,
                revision,
                scope,
                excluded,
            })
        })
        .collect()
}

pub fn change(db: &Db, req: Change, masker: &SecretMasker, existing: &[CommandInfo]) -> Result<()> {
    let id = req.id.as_str();
    let pid = req.project_id.as_str();
    let action = req.action.as_str();
    let prev = req.expected_revision.as_deref();
    let workspace = req.scope == "workspace";
    let override_action = matches!(action, "exclude" | "inherit");
    if !matches!(req.scope.as_str(), "project" | "workspace")
        || !slug(id)
        || pid.is_empty()
        || (!workspace && pid == "default")
        || (override_action && (!workspace || pid == "default"))
    {
        return Err(invalid(
            "Choose a valid plugin and scope. A project is required for project-only changes.",
        ));
    }
    let json = if action == "save" {
        let m = req
            .manifest
            .ok_or_else(|| invalid("Review a plugin manifest before saving."))?;
        if m.id != id {
            return Err(invalid("A plugin update cannot change its ID."));
        }
        Some(m.validate(masker, existing)?)
    } else {
        if req.manifest.is_some()
            || prev.is_none()
            || !matches!(
                action,
                "enable" | "disable" | "remove" | "exclude" | "inherit"
            )
        {
            return Err(invalid(
                "Review the current plugin before choosing an action.",
            ));
        }
        if action == "enable" {
            let target = list(db, pid)?
                .into_iter()
                .find(|b| {
                    b.manifest.id == id && b.scope == req.scope && Some(b.revision.as_str()) == prev
                })
                .ok_or(PluginError::Changed)?;
            target.manifest.validate(masker, existing)?;
        }
        None
    };

    let revision = uuid::Uuid::new_v4().to_string();
    // Project and workspace registries cannot shadow one another. Hold the
    // writer lock across validation, revision checks and any exclusion update.
    let changed=db.with(|c|{
        let tx=rusqlite::Transaction::new_unchecked(c,rusqlite::TransactionBehavior::Immediate)?;
        if pid!="default" && !tx.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND archived=0)",[pid],|r|r.get::<_,bool>(0))? {
            return Ok(false);
        }
        let count=if override_action {
            let n=tx.execute(
                "UPDATE workspace_prompt_plugins SET revision=?1 WHERE plugin_id=?2 AND revision=?3",
                params![revision,id,prev])?;
            if n!=1{return Ok(false)}
            if action=="exclude" {
                tx.execute("INSERT OR IGNORE INTO prompt_plugin_exclusions(project_id,plugin_id) VALUES (?1,?2)",params![pid,id])?
            } else {
                tx.execute("DELETE FROM prompt_plugin_exclusions WHERE project_id=?1 AND plugin_id=?2",params![pid,id])?
            }
        } else if workspace {
            match (action,prev) {
                ("save",None)=>tx.execute(
                    "INSERT INTO workspace_prompt_plugins(plugin_id,manifest_json,enabled,revision)
                     SELECT ?1,?2,0,?3 WHERE NOT EXISTS(SELECT 1 FROM prompt_plugins WHERE plugin_id=?1)
                     ON CONFLICT(plugin_id) DO NOTHING",params![id,json,revision])?,
                ("save",Some(v))=>tx.execute(
                    "UPDATE workspace_prompt_plugins SET manifest_json=?1,enabled=0,revision=?2 WHERE plugin_id=?3 AND revision=?4",
                    params![json,revision,id,v])?,
                ("remove",Some(v))=>tx.execute(
                    "DELETE FROM workspace_prompt_plugins WHERE plugin_id=?1 AND revision=?2",params![id,v])?,
                ("enable"|"disable",Some(v))=>tx.execute(
                    "UPDATE workspace_prompt_plugins SET enabled=?1,revision=?2 WHERE plugin_id=?3 AND revision=?4",
                    params![action=="enable",revision,id,v])?,
                _=>0,
            }
        } else {
            match (action,prev) {
                ("save",None)=>tx.execute(
                    "INSERT INTO prompt_plugins(project_id,plugin_id,manifest_json,enabled,revision)
                     SELECT ?1,?2,?3,0,?4 WHERE NOT EXISTS(SELECT 1 FROM workspace_prompt_plugins WHERE plugin_id=?2)
                     ON CONFLICT(project_id,plugin_id) DO NOTHING",params![pid,id,json,revision])?,
                ("save",Some(v))=>tx.execute(
                    "UPDATE prompt_plugins SET manifest_json=?3,enabled=0,revision=?4
                     WHERE project_id=?1 AND plugin_id=?2 AND revision=?5",params![pid,id,json,revision,v])?,
                ("remove",Some(v))=>tx.execute(
                    "DELETE FROM prompt_plugins WHERE project_id=?1 AND plugin_id=?2 AND revision=?3",params![pid,id,v])?,
                ("enable"|"disable",Some(v))=>tx.execute(
                    "UPDATE prompt_plugins SET enabled=?3,revision=?4 WHERE project_id=?1 AND plugin_id=?2 AND revision=?5",
                    params![pid,id,action=="enable",revision,v])?,
                _=>0,
            }
        };
        if count!=1{return Ok(false)}
        tx.commit()?;
        Ok(true)
    })?;
    if !changed {
        return Err(PluginError::Changed);
    }
    Ok(())
}

pub fn append_commands(db: &Db, pid: &str, commands: &mut Vec<CommandInfo>) -> Result<()> {
    for p in list(db, pid)?
        .into_iter()
        .filter(|x| x.enabled && !x.excluded)
    {
        for e in p.manifest.entries() {
            let name = format!("/{}:{}", p.manifest.id, e.name);
            if commands.iter().any(|c| {
                c.name.eq_ignore_ascii_case(&name)
                    || c.aliases.iter().any(|a| a.eq_ignore_ascii_case(&name))
            }) {
                continue;
            }
            commands.push(CommandInfo {
                name,
                aliases: Vec::new(),
                category: if p.scope == "workspace" {
                    "Workspace plugins"
                } else {
                    "Project plugins"
                }
                .into(),
                args: "[details]".into(),
                description: format!("{} · {}", p.manifest.name, e.description),
                source: format!("{}_plugin", p.scope),
                file_path: None,
            });
        }
    }
    Ok(())
}

pub fn expand(
    db: &Db,
    pid: &str,
    command: &str,
    args: &str,
    masker: &SecretMasker,
) -> Result<Option<CommandExecutionResult>> {
    let Some((id, entry)) = command.strip_prefix('/').and_then(|s| s.split_once(':')) else {
        return Ok(None);
    };
    if !slug(id) || !slug(entry) {
        return Ok(None);
    }
    let Some(plugin) = list(db, pid)?
        .into_iter()
        .find(|p| p.enabled && !p.excluded && p.manifest.id == id)
    else {
        return Ok(None);
    };
    let manifest = plugin.manifest;
    let Some(item) = manifest.entries().find(|e| e.name == entry) else {
        return Ok(None);
    };
    let uses = item.prompt.matches("$ARGUMENTS").count();
    let length = item
        .prompt
        .len()
        .saturating_add(args.len().saturating_mul(uses.max(1)));
    if length > 65536 {
        return Err(invalid(
            "Shorten the request. A plugin can prepare up to 64 KiB of draft text.",
        ));
    }
    let prompt = if uses > 0 {
        item.prompt.replace("$ARGUMENTS", args)
    } else if args.is_empty() {
        item.prompt.clone()
    } else {
        format!("{}\n\n{args}", item.prompt)
    };
    if !ordinary_prompt(&prompt) {
        return Err(invalid("A plugin can only prepare ordinary chat text."));
    }
    Ok(Some(CommandExecutionResult {
        ok: true,
        command: command.into(),
        kind: "plugin_draft".into(),
        message: format!(
            "{} prepared a draft. Review it before sending.",
            manifest.name
        ),
        ui_action: None,
        data: json!({"draft":masker.mask(&prompt),"pluginId":id,"entry":entry,"revision":plugin.revision,"scope":plugin.scope}),
    }))
}
#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Manifest {
        serde_json::from_value(json!({
            "format": 1, "id": "quality", "name": "Release quality",
            "commands": [{"name":"review", "description":"Check a change", "prompt":"Check $ARGUMENTS"}],
            "skills": [{"name":"notes", "description":"Prepare release notes", "prompt":"Write concise notes."}]
        })).unwrap()
    }

    #[test]
    fn rejects_code_secrets_overflow_and_ambiguous_plugin_entries() {
        let mask = SecretMasker::new();
        mask.add_secret("fixture-secret-823");
        let m = sample();
        assert!(m.validate(&mask, &[]).is_ok());
        let mut v = serde_json::to_value(&m).unwrap();
        v["hooks"] = json!({"install": "unsupported"});
        assert!(serde_json::from_value::<Manifest>(v).is_err());
        let mut m = sample();
        for name in ["", "../other", "Bad Name", "abc:review", "notes"] {
            m.commands[0].name = name.into();
            assert!(m.validate(&mask, &[]).is_err());
        }
        let mut m = sample();
        for prompt in ["", " !command", "/clear", "?", "Do fixture-secret-823"] {
            m.commands[0].prompt = prompt.into();
            assert!(m.validate(&mask, &[]).is_err());
        }
        m.commands[0].prompt = "X".repeat(16385);
        assert!(m.validate(&mask, &[]).is_err());
        let mut collision = CommandInfo {
            name: "/another".into(),
            aliases: Vec::new(),
            category: "Fixture".into(),
            args: String::new(),
            description: String::new(),
            source: "builtin".into(),
            file_path: None,
        };
        collision.aliases.push("/QUALITY:REVIEW".into());
        assert!(sample().validate(&mask, &[collision]).is_err());
    }

    #[test]
    fn plugin_revision_survives_restart_and_staging_never_dispatches_a_command() {
        let dir = std::env::temp_dir().join(format!("vc-plugin-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let mask = SecretMasker::new();
        db.with(|c| {
            Ok(c.execute_batch(
                "INSERT INTO projects (id,name,path,created_at,updated_at)
            VALUES ('alpha','A','a',1,1), ('beta','B','b',1,1)",
            )?)
        })
        .unwrap();
        let save = |m: Manifest| Change {
            scope: "project".into(),
            project_id: "alpha".into(),
            id: m.id.clone(),
            action: "save".into(),
            manifest: Some(m),
            expected_revision: None,
        };
        let mut m = sample();
        m.commands[0].prompt = "$ARGUMENTS".into();
        change(&db, save(m.clone()), &mask, &[]).unwrap();
        assert!(change(&db, save(m.clone()), &mask, &[]).is_err());
        let first = list(&db, "alpha").unwrap().remove(0);
        assert!(!first.enabled);
        let enable = || Change {
            scope: "project".into(),
            project_id: "alpha".into(),
            id: "quality".into(),
            action: "enable".into(),
            expected_revision: Some(first.revision.clone()),
            manifest: None,
        };
        change(&db, enable(), &mask, &[]).unwrap();
        drop(db);
        let db = Db::open_in_dir(&dir).unwrap();
        assert!(matches!(
            change(&db, enable(), &mask, &[]),
            Err(PluginError::Changed)
        ));
        assert!(
            expand(&db, "beta", "/quality:review", "issue", &mask)
                .unwrap()
                .is_none()
        );
        assert!(expand(&db, "alpha", "/quality:review", "!command", &mask).is_err());
        assert!(expand(&db, "alpha", "/quality:review", "/clear", &mask).is_err());
        assert!(expand(&db, "alpha", "/quality:review", &"X".repeat(65537), &mask).is_err());
        let r = expand(&db, "alpha", "/quality:notes", "Current milestone", &mask)
            .unwrap()
            .unwrap();
        assert_eq!(r.data["draft"], "Write concise notes.\n\nCurrent milestone");
        assert!(r.ui_action.is_none());
        let mut commands = vec![];
        append_commands(&db, "alpha", &mut commands).unwrap();
        append_commands(&db, "alpha", &mut commands).unwrap();
        assert_eq!(commands.len(), 2);
        db.with(|c| Ok(c.execute_batch("UPDATE projects SET archived=1 WHERE id='alpha'")?))
            .unwrap();
        assert!(list(&db, "alpha").unwrap().is_empty());
        assert!(
            expand(&db, "alpha", "/quality:notes", "scope", &mask)
                .unwrap()
                .is_none()
        );
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
