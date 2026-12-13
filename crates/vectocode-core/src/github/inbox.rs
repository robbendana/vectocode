//! Read-only pull request inbox. Resolve the repository from the selected
//! checkout, never from a pasted URL. No fork is fetched or checked out.
use super::*;
use crate::git::{is_forbidden_secret_path, is_safe_relative_path};
use crate::vault::SecretMasker;

fn requested(pr: &Value, login: &str, teams: Option<&[Value]>) -> (bool, Option<bool>) {
    let mine = pr["requested_reviewers"].as_array().is_some_and(|users| {
        users.iter().any(|u| {
            u["login"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(login))
        })
    });
    let team = teams.map(|list| {
        pr["requested_teams"].as_array().is_some_and(|requested| {
            requested.iter().any(|r| {
                r["id"]
                    .as_u64()
                    .is_some_and(|id| list.iter().any(|t| t["id"] == id))
            })
        })
    });
    (mine, team)
}

fn summary(pr: &Value, login: &str, teams: Option<&[Value]>, mask: &SecretMasker) -> Value {
    let (mine, team) = requested(pr, login, teams);
    let clean = |v: &Value| mask.mask(v.as_str().unwrap_or_default());
    json!({"number":pr["number"],"title":clean(&pr["title"]),"author":clean(&pr["user"]["login"]),
       "updated":pr["updated_at"],"merged":pr["merged_at"],"draft":pr["draft"],"state":pr["state"],
       "head":pr["head"]["sha"],"baseSha":pr["base"]["sha"],"branch":clean(&pr["head"]["ref"]),"base":clean(&pr["base"]["ref"]),
       "requested":mine,"team":team})
}

pub async fn list(db: &Db, vault: &SecretVault, dir: &Path) -> Result<Value, String> {
    let repo = selected_origin(dir, None)?;
    let identity = status(db, vault);
    let login = identity["login"].as_str().unwrap_or_default();
    if login.is_empty() || identity["state"] != "connected" || is_test_adapter_mode() {
        return Ok(json!({"repo":repo,"connected":false,"pulls":[]}));
    }
    let token = user_token(vault).await?;
    let api = api_base();
    let path = format!("{api}/repos/{repo}/pulls");
    let open_url = format!("{path}?state=open&sort=updated&per_page=100");
    let closed_url = format!("{path}?state=closed&sort=updated&per_page=50");
    let (open, closed) = tokio::join!(
        gh_call(reqwest::Method::GET, &open_url, Some(&token), None),
        gh_call(reqwest::Method::GET, &closed_url, Some(&token), None)
    );
    let mut rows = available_reviews(open).ok_or("Open requests unavailable.")?;
    let closed = available_reviews(closed);
    let partial = rows.len() == 100;
    let teams = if rows.iter().any(|v| {
        v["requested_teams"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty())
    }) {
        gh_call(
            reqwest::Method::GET,
            &format!("{api}/user/teams?per_page=100"),
            Some(&token),
            None,
        )
        .await
        .ok()
        .and_then(|v| v.as_array().cloned())
    } else {
        Some(vec![])
    };
    if let Some(closed) = &closed {
        rows.extend(
            closed
                .iter()
                .filter(|v| v["merged_at"].is_string())
                .cloned(),
        );
    }
    let mask = vault.masker();
    selected_origin(dir, Some(&repo))?;
    Ok(
        json!({"repo":repo,"login":login,"connected":true,"partial":partial,
        "teamsAvailable":teams.as_ref().is_some_and(|t|t.len()<100),"mergedAvailable":closed.is_some(),
        "pulls":rows.iter().map(|p|summary(p,login,teams.as_deref(),&mask)).collect::<Vec<_>>()}),
    )
}

fn allowed_file(v: &Value) -> bool {
    ["filename", "previous_filename"]
        .iter()
        .filter_map(|k| v[*k].as_str())
        .all(|s| is_safe_relative_path(s) && !is_forbidden_secret_path(s))
}

pub async fn detail(
    vault: &SecretVault,
    dir: &Path,
    repo: &str,
    n: u64,
    head: Option<&str>,
) -> Result<Value, String> {
    if is_test_adapter_mode() || n == 0 {
        return Err("Request unavailable.".into());
    }
    selected_origin(dir, Some(repo))?;
    let path = format!("/repos/{repo}/pulls/{n}");
    let fetch =
        |path: String| async move { repo_api(vault, reqwest::Method::GET, &path, None).await };
    let pr = fetch(path.clone()).await?;
    let sha = pr["head"]["sha"]
        .as_str()
        .filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("No revision.")?;
    if head.is_some_and(|expected| expected != sha) {
        return Err("Revision changed.".into());
    }
    let (files, comments, checks, discussion) = tokio::join!(
        fetch(format!("{path}/files?per_page=100")),
        fetch(format!("{path}/comments?per_page=50")),
        fetch(format!(
            "/repos/{repo}/commits/{sha}/check-runs?per_page=50"
        )),
        fetch(format!("/repos/{repo}/issues/{n}/comments?per_page=50"))
    );
    let after = fetch(path).await?;
    selected_origin(dir, Some(repo))?;
    if after["head"]["sha"] != sha || after["base"]["sha"] != pr["base"]["sha"] {
        return Err("Revision changed.".into());
    }
    let mask = vault.masker();
    let files = files?;
    let files = files.as_array().ok_or("Files unavailable.")?;
    let mut budget = 512_000;
    let mut patches = Vec::new();
    for f in files {
        if !allowed_file(f) {
            continue;
        }
        let raw = f["patch"].as_str().unwrap_or("");
        let patch = if raw.len() <= budget {
            budget -= raw.len();
            mask.mask(raw)
        } else {
            String::new()
        };
        patches.push(
            json!({"path":mask.mask(f["filename"].as_str().unwrap_or_default()),
            "added":f["additions"],"removed":f["deletions"],"patch":patch}),
        );
    }
    let mut notes = vec![];
    let mut notes_partial = false;
    for result in [&discussion, &comments] {
        if let Some(rows) = result.as_ref().ok().and_then(|r| r.as_array()) {
            notes_partial |= rows.len() == 50;
            for row in rows {
                let file = row["path"].as_str().unwrap_or("");
                if !file.is_empty() && is_forbidden_secret_path(file) {
                    notes_partial = true;
                    continue;
                }
                notes.push(json!({"author":row["user"]["login"],"path":mask.mask(file),
                    "body":mask.mask(row["body"].as_str().unwrap_or("")).chars().take(2000).collect::<String>()}));
            }
        } else {
            notes_partial = true;
        }
    }
    let runs = checks.ok();
    let checks=runs.as_ref().and_then(|v|v["check_runs"].as_array()).map(|rows|rows.iter().map(|r|
        json!({"name":mask.mask(r["name"].as_str().unwrap_or("")),"state":r["conclusion"].as_str().or(r["status"].as_str())})).collect::<Vec<_>>());
    Ok(
        json!({"pull":summary(&pr,"",None,&mask),"body":mask.mask(pr["body"].as_str().unwrap_or("")).chars().take(6000).collect::<String>(),
        "files":patches,"total":pr["changed_files"],"notes":notes,"notesPartial":notes_partial,"checks":checks,
        "checkCount":runs.as_ref().map(|r|&r["total_count"])}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matches_real_assignments_and_protects_renames() {
        let pr = json!({"requested_reviewers":[{"login":"Alice"}],"requested_teams":[{"id":35}]});
        assert_eq!(requested(&pr, "alice", None), (true, None));
        assert_eq!(
            requested(&pr, "bob", Some(&[json!({"id":35})])),
            (false, Some(true))
        );
        assert_eq!(
            requested(&pr, "bob", Some(&[json!({"id":27})])),
            (false, Some(false))
        );
        assert!(!allowed_file(
            &json!({"filename":"notes","previous_filename":".env"})
        ));
        assert!(allowed_file(&json!({"filename":"src/main.rs"})));
    }
}
