//! Read-only review of the same masked, tracked hunks the user can inspect.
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
                    if findings.len() < 100 {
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scope {
    worktree: String,
    kind: String,
}

async fn reports(state: Arc<AppState>, id: String, scope: Scope, scan: bool) -> ApiResult {
    let Scope { worktree, kind } = scope;
    if !matches!(kind.as_str(), "security" | "review") {
        return Err(ApiError::bad_request(
            "check_kind",
            "Choose a project check.",
        ));
    }
    let root = require_project_root(&state, &id)?;
    let dir = resolve_worktree_path(&root, Some(&worktree))?;
    let result = if scan {
        let mask = state.vault.masker();
        let wt = worktree.clone();
        let report = tokio::task::spawn_blocking(move || get_diff(&dir, &wt, &mask))
            .await
            .map_err(|_| ApiError::internal("Could not load changes."))??;
        Some(inspect(&report, kind == "security").to_string())
    } else {
        None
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
        json!({"reports":history.iter().filter_map(|r|serde_json::from_str::<Value>(r).ok()).collect::<Vec<_>>()}),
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
