//! Local review history for project scans, changes, commits and pull requests.
//! Persist bounded metadata, never the patch, source lines or matched values.
use super::*;
use vectocode_core::git::DiffReport;

fn inspect(report: &DiffReport, security: bool) -> Value {
    let mut findings = Vec::new();
    let mut lines = 0usize;
    let mut checked = 0usize;
    let mut total = 0usize;
    for file in &report.files {
        if matches!(file.status.as_str(), "protected" | "binary") || file.hunks.is_empty() {
            continue;
        }
        checked += 1;
        for h in &file.hunks {
            let Some(mut line) = h.header.split_whitespace().find_map(|v| {
                v.strip_prefix('+')?
                    .split(',')
                    .next()?
                    .parse::<usize>()
                    .ok()
            }) else {
                continue;
            };
            for raw in h
                .patch
                .lines()
                .skip_while(|line| !line.starts_with("@@ "))
                .skip(1)
            {
                if raw.starts_with(' ') {
                    line += 1;
                    continue;
                }
                let Some(text) = raw.strip_prefix('+') else {
                    continue;
                };
                let at = line;
                lines += 1;
                line += 1;
                let trimmed = text.trim();
                let lower = trimmed.to_ascii_lowercase();
                let issue = if security {
                    if lower.contains("-----begin ") && lower.contains("private key-----") {
                        Some((
                            "High",
                            "Private key marker",
                            "Remove the material from the change. Rotate any exposed key.",
                        ))
                    } else if lower.contains("rejectunauthorized: false")
                        || lower.contains("verify=false")
                        || lower.contains("danger_accept_invalid_certs(true)")
                    {
                        Some((
                            "High",
                            "Certificate checks may be disabled",
                            "Confirm the code path. Use a trusted certificate authority and enable verification.",
                        ))
                    } else if lower.contains("0.0.0.0:") || lower.contains("0.0.0.0\"") {
                        Some((
                            "Review",
                            "All-interface binding",
                            "Check intended exposure and prefer loopback for local services.",
                        ))
                    } else if lower.contains("permissions: write-all") {
                        Some((
                            "Review",
                            "Broad workflow permissions",
                            "Grant only the permissions this job requires.",
                        ))
                    } else {
                        None
                    }
                } else if trimmed.starts_with("<<<<<<< ") || trimmed.starts_with(">>>>>>> ") {
                    Some((
                        "High",
                        "Possible unresolved merge",
                        "Resolve the conflict and rerun the affected tests.",
                    ))
                } else if lower.contains(".only(")
                    || lower.contains("pytest.mark.skip")
                    || lower == "#[ignore]"
                {
                    Some((
                        "Review",
                        "Test coverage may be reduced",
                        "Confirm the intended test set runs without filters.",
                    ))
                } else if lower.starts_with("debugger;")
                    || lower.contains("dbg!(")
                    || lower.contains("breakpoint()")
                {
                    Some((
                        "Review",
                        "Debug statement",
                        "Remove temporary debugging before shipping.",
                    ))
                } else if lower.contains("todo!()") || lower.contains("unimplemented!()") {
                    Some((
                        "Review",
                        "Unfinished path",
                        "Complete this path or explicitly handle unsupported input.",
                    ))
                } else {
                    None
                };
                if let Some((level, title, fix)) = issue {
                    total += 1;
                    if findings.len() < 100
                        || (level == "High"
                            && findings.iter().any(|v: &Value| v["level"] != "High"))
                    {
                        if findings.len() == 100
                            && let Some(idx) = findings.iter().rposition(|v| v["level"] != "High")
                        {
                            findings.remove(idx);
                        }
                        findings.push(json!({"path":file.path,"line":at,"staged":h.staged,"level":level,"title":title,"fix":fix}));
                    }
                }
            }
        }
    }
    findings.sort_by_key(|v| v["level"] != "High");
    json!({"checked":checked,"skipped":report.files.len()-checked+report.untracked_count,
      "lines":lines,"total":total,"findings":findings,"at":now_ms(),"base":report.base})
}

pub(crate) mod fix;
mod source;
use vectocode_core::routing::Target;

fn invalid() -> ApiError {
    ApiError::bad_request(
        "check_scope",
        "Choose an available project, folder or revision.",
    )
}
fn changed() -> ApiError {
    ApiError::conflict(
        "request_changed",
        "Refresh the request. Its revision changed or is unavailable.",
    )
}

#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Scope {
    worktree: String,
    kind: String,
    area: String,
    folder: String,
    commit: String,
    deep: bool,
    number: u64,
    repo: String,
    head: String,
    base: String,
    reviewer: Option<Target>,
    effort: String,
    context: String,
    #[serde(rename = "threadId")]
    thread_id: Option<String>,
}
impl Default for Scope {
    fn default() -> Self {
        Self {
            worktree: "main".into(),
            kind: String::new(),
            area: "changes".into(),
            folder: String::new(),
            commit: String::new(),
            deep: false,
            number: 0,
            repo: String::new(),
            head: String::new(),
            base: String::new(),
            reviewer: None,
            effort: "medium".into(),
            context: String::new(),
            thread_id: None,
        }
    }
}

pub(super) async fn inbox(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(s): Query<Scope>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let dir = resolve_worktree_path(&root, Some(&s.worktree))?;
    if s.number == 0 {
        if github::selected_origin(&dir, None).is_err() {
            return Ok(Json(json!({"connected":false,"pulls":[]})));
        }
        return github::inbox::list(&state.db, &state.vault, &dir)
            .await
            .map(Json)
            .map_err(|_| changed());
    }
    github::inbox::detail(
        &state.vault,
        &dir,
        &s.repo,
        s.number,
        (!s.head.is_empty()).then_some(s.head.as_str()),
    )
    .await
    .map(Json)
    .map_err(|_| changed())
}

async fn examine(
    state: &AppState,
    id: &str,
    s: &Scope,
    root: &Path,
    dir: PathBuf,
) -> Result<(Value, Option<String>), ApiError> {
    if (!s.folder.is_empty() && s.area != "tree")
        || s.folder.len() > 512
        || s.context.chars().count() > 1200
        || !matches!(s.effort.as_str(), "low" | "medium" | "high")
        || (s.kind == "review" && s.area == "tree")
        || (s.deep && s.area != "tree" && s.reviewer.is_none())
    {
        return Err(invalid());
    }
    let mask = state.vault.masker();
    let data = if s.area == "pull" {
        if s.kind != "review" || s.number == 0 || s.head.is_empty() || s.base.is_empty() {
            return Err(invalid());
        }
        let pr = github::inbox::detail(&state.vault, &dir, &s.repo, s.number, Some(&s.head))
            .await
            .map_err(|_| changed())?;
        if pr["pull"]["baseSha"] != s.base {
            return Err(changed());
        }
        Some(pr)
    } else {
        None
    };
    let origin = s
        .thread_id
        .as_ref()
        .map(|tid| fix::origin(state, id, &s.worktree, tid))
        .transpose()?;
    let input = s.clone();
    let m = mask.clone();
    let (mut result, prompt) = tokio::task::spawn_blocking(move || {
        let report = match data {
            Some(pr) => source::pull(&pr, &input),
            None => source::local(&dir, &input, &m)?,
        };
        let mut result = inspect(&report, input.kind == "security");
        if let Some(origin) = origin {
            result["origin"] = origin;
            result["seal"] = json!(fix::seal(&dir, &report, &result, &m, &input.area));
        }
        let prompt = input
            .reviewer
            .as_ref()
            .and_then(|_| source::prompt(&input, &report, &result));
        Ok::<_, ApiError>((result, prompt))
    })
    .await
    .map_err(|_| ApiError::internal("Could not load the selected files."))??;
    result["id"] = json!(uuid::Uuid::new_v4().to_string());
    result["area"] = json!(s.area);
    result["folder"] = json!(mask.mask(&s.folder));
    result["deep"] = json!(s.deep);
    if s.area == "pull" {
        result["number"] = json!(s.number);
        result["repo"] = json!(mask.mask(&s.repo));
        result["baseSha"] = json!(s.base);
    }
    let mut advice = None;
    if let Some(target) = &s.reviewer {
        let status = if let Some(prompt) = prompt {
            let settings = state.settings.resolve(Some(id), Some(root));
            let response = vectocode_core::verification::workspace_opinion(
                &state.db,
                &settings,
                &mask,
                target,
                &s.effort,
                mask.mask(&prompt),
            )
            .await;
            advice = response.ok();
            if advice.is_none() {
                "unavailable"
            } else if is_test_adapter_mode() {
                "simulated"
            } else {
                "received"
            }
        } else {
            "no-evidence"
        };
        result["opinion"] = json!({"status":status,"provider":mask.mask(&target.provider),"model":mask.mask(&target.model),"effort":s.effort});
    }
    Ok((result, advice))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    kind: String,
    worktree: String,
    report: String,
    index: usize,
    status: String,
}

pub(super) async fn decide(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(d): Json<Decision>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    resolve_worktree_path(&root, Some(&d.worktree))?;
    if !matches!(d.status.as_str(), "open" | "reviewed" | "dismissed") || d.report.is_empty() {
        return Err(invalid());
    }
    let saved=state.db.with(|c|{
        let tx=c.unchecked_transaction()?;
        let row=tx.query_row("SELECT id,report FROM project_checks WHERE project_id=?1 AND worktree=?2 AND kind=?3 AND json_extract(report,'$.id')=?4",rusqlite::params![id,d.worktree,d.kind,d.report],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
        let Some((key,body))=row else{return Ok(false);};
        let Ok(mut data)=serde_json::from_str::<Value>(&body)else{return Ok(false);};
        let Some(finding)=data["findings"].get_mut(d.index)else{return Ok(false);};
        finding["status"]=json!(d.status);
        tx.execute("UPDATE project_checks SET report=?1 WHERE id=?2",rusqlite::params![data.to_string(),key])?;
        tx.commit()?;
        Ok(true)
    }).map_err(|_|ApiError::internal("Could not save that decision."))?;
    if !saved {
        return Err(invalid());
    }
    Ok(Json(json!({"saved":true})))
}

pub(super) async fn repositories(State(state): State<Arc<AppState>>) -> ApiResult {
    let rows=state.db.with(|c|{
        let mut stmt=c.prepare("SELECT project_id,worktree,report FROM project_checks WHERE id IN (SELECT max(id) FROM project_checks WHERE kind='security' GROUP BY project_id,worktree)")?;
        Ok(stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?.collect::<Result<Vec<_>,_>>()?)
    }).map_err(|_|ApiError::internal("Could not read the last scans."))?;
    let mut summaries = vec![];
    for (project, worktree, row) in rows {
        if let Ok(data) = serde_json::from_str::<Value>(&row) {
            let open = data["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|f| !matches!(f["status"].as_str(), Some("dismissed" | "reviewed")))
                .count();
            summaries.push(json!({"project":project,"worktree":worktree,"at":data["at"],"open":open,"total":data["total"],"area":data["area"]}));
        }
    }
    Ok(Json(json!({"repositories":summaries})))
}

async fn reports(state: Arc<AppState>, id: String, scope: Scope, scan: bool) -> ApiResult {
    let Scope { worktree, kind, .. } = &scope;
    if !matches!(kind.as_str(), "security" | "review") {
        return Err(ApiError::bad_request(
            "check_kind",
            "Choose a project check.",
        ));
    }
    let root = require_project_root(&state, &id)?;
    let dir = resolve_worktree_path(&root, Some(worktree))?;
    let (result, advice) = if scan {
        let (data, advice) = examine(&state, &id, &scope, &root, dir).await?;
        (Some(data.to_string()), advice)
    } else {
        (None, None)
    };
    let history=state.db.with(|c|{
        let tx=c.unchecked_transaction()?;
        let args=rusqlite::params![id,worktree,kind];
        if let Some(data)=result {
            tx.execute("INSERT INTO project_checks(project_id,worktree,kind,report) VALUES(?1,?2,?3,?4)",rusqlite::params![id,worktree,kind,data])?;
            tx.execute("DELETE FROM project_checks WHERE id IN (SELECT id FROM project_checks WHERE project_id=?1 AND worktree=?2 AND kind=?3 ORDER BY id DESC LIMIT -1 OFFSET 10)",args)?;
        }
        let data=tx.prepare("SELECT report FROM project_checks WHERE project_id=?1 AND worktree=?2 AND kind=?3 ORDER BY id DESC LIMIT 10")?.query_map(args,|r|r.get::<_,String>(0))?.collect::<Result<Vec<_>,_>>()?;
        tx.commit()?;
        Ok(data)
    }).map_err(|_|ApiError::internal("Could not load check history."))?;
    Ok(Json(
        json!({"advice":advice,"reports":history.iter().filter_map(|r|serde_json::from_str::<Value>(r).ok()).collect::<Vec<_>>()}),
    ))
}
pub(super) async fn list(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(scope): Query<Scope>,
) -> ApiResult {
    reports(state, id, scope, false).await
}
pub(super) async fn run(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(scope): Json<Scope>,
) -> ApiResult {
    reports(state, id, scope, true).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn added_lines_only_and_no_source_retained() {
        let report=serde_json::from_value(json!({"worktree":"main","base":"HEAD","untrackedCount":2,
 "files":[{"path":"src/app.rs","status":"modified","added":2,"removed":1,"hunks":[{"id":"a","staged":false,"header":"@@ -5,2 +5,3 @@","patch":"@@ -5,2 +5,3 @@\n-debugger;\n context\n+verify=False # hidden-sample\n+dbg!(token);"}]}]})).unwrap();
        let security = inspect(&report, true);
        assert_eq!(security["findings"][0]["line"], 6);
        assert_eq!(security["skipped"], 2);
        assert!(!security.to_string().contains("hidden-sample"));
        let code = inspect(&report, false);
        assert_eq!(code["total"], 1);
        assert_eq!(code["findings"][0]["line"], 7);
    }
}

pub(crate) mod guard;
pub(super) async fn rules(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(s): Query<Scope>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let dir = resolve_worktree_path(&root, Some(&s.worktree))?;
    let mask = state.vault.masker();
    let rules = tokio::task::spawn_blocking(move || vectocode_core::vectocheck::rules(&dir, &mask))
        .await
        .map_err(|_| invalid())?;
    Ok(Json(json!({"rules":rules})))
}
