//! Bounded, local observations. A provider response is never a check result.
use crate::git::{is_forbidden_secret_path, is_safe_relative_path, run_git};
use crate::vault::SecretMasker;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckStatus {
    Passed,
    Failed,
    Incomplete,
    Changed,
    Unavailable,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitEvidence {
    pub base_commit: Option<String>,
    pub candidate: Option<String>,
    pub checked_at: String,
    pub status: CheckStatus,
    pub summary: String,
    pub changed_files: Vec<String>,
    pub files_omitted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Freshness {
    Current,
    Stale,
    Unavailable,
    NotChecked,
}

pub fn head_commit(cwd: &Path) -> Option<String> {
    let id = run_git(cwd, &["rev-parse", "--verify", "HEAD^{commit}"]).ok()?;
    valid_commit(id.trim()).then(|| id.trim().to_owned())
}

fn valid_commit(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|c| c.is_ascii_hexdigit())
}

// Include the index separately. A staged change can be hidden by a second
// edit that restores the original worktree bytes. Never save raw patch data.
fn patch_hash(cwd: &Path, base: &str, staged: bool) -> Option<[u8; 32]> {
    let mut git = Command::new("git");
    crate::adapters::no_window_std(&mut git);
    git.current_dir(cwd).args([
        "-c",
        "core.autocrlf=false",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--binary",
        "--full-index",
        "--relative",
        "--no-renames",
        "--no-color",
        "--ignore-submodules=none",
    ]);
    if staged {
        git.arg("--cached");
    }
    let mut child = git
        .args([base, "--", "."])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut hash = Sha256::new();
    const MAX_BYTES: u64 = 32 * 1024 * 1024;
    let size = child
        .stdout
        .take()
        .and_then(|stdout| io::copy(&mut stdout.take(MAX_BYTES + 1), &mut hash).ok());
    let complete = size.is_some_and(|n| n <= MAX_BYTES);
    if !complete {
        let _ = child.kill();
    }
    let success = child.wait().ok()?.success();
    (success && complete).then(|| hash.finalize().into())
}

fn fingerprint(cwd: &Path, base: &str) -> Option<String> {
    if !valid_commit(base) {
        return None;
    }
    let head = head_commit(cwd)?;
    // A dirty submodule's contents cannot be identified by the parent's diff.
    let raw = run_git(
        cwd,
        &[
            "diff",
            "--raw",
            "--ignore-submodules=none",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            base,
            "--",
            ".",
        ],
    )
    .ok()?;
    if raw
        .lines()
        .any(|row| row.starts_with(":160000 ") || row.get(8..14) == Some("160000"))
        || !run_git(cwd, &["ls-files", "-u", "--", "."])
            .ok()?
            .is_empty()
    {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(b"vectocode-git-v1");
    hash.update(checkout_key(cwd)?.as_bytes());
    hash.update(base.as_bytes());
    hash.update(head.as_bytes());
    hash.update(patch_hash(cwd, base, false)?);
    hash.update(patch_hash(cwd, base, true)?);
    Some(format!("{:x}", hash.finalize()))
}

fn untracked(cwd: &Path) -> Option<String> {
    run_git(
        cwd,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
    )
    .ok()
}

/// A review is bound to the current checkout, branch, index and working files.
/// Include regular untracked files by content, never by name/count alone. Ignore
/// Git-ignored paths, reject hidden index edits, links and unsafe/oversize reads.
pub(crate) fn review_fingerprint(cwd: &Path) -> Option<String> {
    let mut hash = Sha256::new();
    hash.update(b"vectocode-review-v1");
    let files: Vec<String> = if crate::git::is_git_repo(cwd) {
        crate::git::visible_index(cwd).ok()?;
        let base = head_commit(cwd)?;
        hash.update(fingerprint(cwd, &base)?.as_bytes());
        untracked(cwd)?
            .split_terminator('\0')
            .map(str::to_owned)
            .collect()
    } else {
        // Local folders without a Git index can still host work requests.
        if !cwd.is_dir() || cwd.join(".git").exists() {
            return None;
        }
        hash.update(checkout_key(cwd)?.as_bytes());
        crate::git::list_workspace_files_recursive(cwd, false, 4097)
    };
    if files.len() > 4096 {
        return None;
    }
    let mut remaining = 32 * 1024 * 1024;
    for file in files {
        if file.contains('\u{fffd}') || is_forbidden_secret_path(&file) {
            return None;
        }
        let path = crate::git::workspace_child(cwd, &file).ok()?;
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > remaining {
            return None;
        }
        hash.update((file.len() as u64).to_le_bytes());
        hash.update(file.as_bytes());
        hash.update(meta.len().to_le_bytes());
        let read = io::copy(
            &mut std::fs::File::open(path).ok()?.take(meta.len() + 1),
            &mut hash,
        )
        .ok()?;
        if read != meta.len() {
            return None;
        }
        remaining -= read;
    }
    Some(format!("{:x}", hash.finalize()))
}

pub async fn freshness(cwd: Option<PathBuf>, check: Option<&GitEvidence>) -> Freshness {
    let Some(check) = check else {
        return Freshness::NotChecked;
    };
    let (Some(cwd), Some(base), Some(candidate)) =
        (cwd, check.base_commit.clone(), check.candidate.clone())
    else {
        return Freshness::Unavailable;
    };
    tokio::task::spawn_blocking(move || match (fingerprint(&cwd, &base), untracked(&cwd)) {
        (Some(now), Some(files)) if now == candidate && files.is_empty() => Freshness::Current,
        (Some(_), Some(_)) => Freshness::Stale,
        _ => Freshness::Unavailable,
    })
    .await
    .unwrap_or(Freshness::Unavailable)
}

pub async fn check_candidate(cwd: &Path, base: Option<&str>, masker: &SecretMasker) -> GitEvidence {
    let cwd = cwd.to_owned();
    let base = base.map(str::to_owned);
    let masker = masker.clone();
    tokio::task::spawn_blocking(move || inspect(&cwd, base.as_deref(), &masker))
        .await
        .unwrap_or_else(|_| unavailable(None))
}

fn unavailable(base: Option<&str>) -> GitEvidence {
    GitEvidence {
        base_commit: base.map(str::to_owned),
        candidate: None,
        checked_at: chrono::Utc::now().to_rfc3339(),
        status: CheckStatus::Unavailable,
        summary: "Git diff check unavailable. No stable, supported Git comparison was available."
            .into(),
        changed_files: vec![],
        files_omitted: false,
    }
}

fn inspect(cwd: &Path, base: Option<&str>, masker: &SecretMasker) -> GitEvidence {
    let Some(base) = base.filter(|base| valid_commit(base)) else {
        return unavailable(None);
    };
    let Some(before) = fingerprint(cwd, base) else {
        return unavailable(Some(base));
    };
    let Some(others) = untracked(cwd) else {
        return unavailable(Some(base));
    };
    inspect_snapshot(cwd, base, masker, before, others)
}

fn inspect_snapshot(
    cwd: &Path,
    base: &str,
    masker: &SecretMasker,
    before: String,
    others: String,
) -> GitEvidence {
    let mut check = unavailable(Some(base));
    for suffix in [&[][..], &["--cached"][..]] {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--relative",
            "--no-renames",
        ];
        args.extend_from_slice(suffix);
        args.extend(["--name-only", "-z", base, "--", "."]);
        let Ok(names) = run_git(cwd, &args) else {
            return unavailable(Some(base));
        };
        for name in names
            .split_terminator('\0')
            .chain(others.split_terminator('\0'))
        {
            if name.is_empty()
                || !is_safe_relative_path(name)
                || is_forbidden_secret_path(name)
                || name.len() > 240
                || name.chars().any(char::is_control)
            {
                check.files_omitted = true;
                continue;
            }
            let name = masker.mask(name);
            if !check.changed_files.contains(&name) {
                if check.changed_files.len() == 24 {
                    check.files_omitted = true;
                    break;
                }
                check.changed_files.push(name);
            }
        }
        args.truncate(5 + suffix.len());
        args.extend(["--check", base, "--", "."]);
        check.status = CheckStatus::Unavailable;
        check.summary = "Git diff check unavailable for this comparison.".into();
        if let Err(error) = run_git(cwd, &args) {
            // Git includes offending lines in its output. Keep only a safe diagnostic.
            let detail = error.to_string();
            let Some(line) = detail.lines().next() else {
                return check;
            };
            let Some((name, kind)) = line.rsplit_once(": ") else {
                return check;
            };
            let Some((file, number)) = name.rsplit_once(':') else {
                return check;
            };
            if number.parse::<usize>().is_err() {
                return check;
            }
            let reason = if kind.contains("trailing whitespace") {
                "trailing whitespace"
            } else if kind.contains("conflict marker") {
                "conflict marker"
            } else {
                "formatting issue"
            };
            let location = if check.changed_files.iter().any(|n| n == file) {
                format!(" at {file}:{number}")
            } else {
                String::new()
            };
            check.status = CheckStatus::Failed;
            check.summary = format!("Git diff check failed{location} ({reason}).");
            break;
        }
        check.status = CheckStatus::Passed;
        check.summary = "Git diff check passed for tracked files. Project tests and independent review were not run by this check.".into();
    }
    let Some(after) = fingerprint(cwd, base) else {
        return unavailable(Some(base));
    };
    let Some(now) = untracked(cwd) else {
        return unavailable(Some(base));
    };
    check.checked_at = chrono::Utc::now().to_rfc3339();
    if before != after || others != now {
        check.status = CheckStatus::Changed;
        check.summary =
            "Files changed during the Git check. Check the updated version again.".into();
    } else if !others.is_empty() {
        if check.status == CheckStatus::Passed {
            check.status = CheckStatus::Incomplete;
            check.summary =
                "Tracked Git diff passed, but untracked files still need review.".into();
        } else {
            check.summary.push_str(" Untracked files also need review.");
        }
    } else {
        check.candidate = Some(after);
    }
    check
}

impl Freshness {
    pub fn description(self) -> &'static str {
        match self {
            Self::Current => "The Git check matches the current files.",
            Self::Stale => "The files have changed since the Git check.",
            Self::Unavailable => "The earlier Git check cannot be matched to this version.",
            Self::NotChecked => "No earlier Git check was recorded.",
        }
    }
}

/// Bind a recovery to this checkout and branch without retaining the user's
/// local filesystem paths. HEAD itself is allowed to advance during a task.
pub fn checkout_key(cwd: &Path) -> Option<String> {
    let mut hash = Sha256::new();
    hash.update(cwd.canonicalize().ok()?.as_os_str().as_encoded_bytes());
    if let Ok(git_dir) = run_git(cwd, &["rev-parse", "--absolute-git-dir"]) {
        hash.update(b"\0");
        hash.update(git_dir.as_bytes());
        if let Ok(branch) = run_git(cwd, &["symbolic-ref", "-q", "HEAD"]) {
            hash.update(branch.as_bytes());
        } else {
            hash.update(head_commit(cwd)?.as_bytes());
        }
    }
    Some(format!("{:x}", hash.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vc-check-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("README.md"), "# Sample\n").unwrap();
        run_git(&dir, &["init"]).unwrap();
        run_git(&dir, &["add", "README.md"]).unwrap();
        run_git(
            &dir,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "-m",
                "Fixture",
            ],
        )
        .unwrap();
        dir
    }

    #[tokio::test]
    async fn tracked_checks_detect_both_staged_and_unstaged_changes_without_storing_text() {
        let dir = repo();
        let path = dir.join("README.md");
        let masker = SecretMasker::new();
        let base = head_commit(&dir);
        let check = inspect(&dir, None, &masker);
        assert_eq!(check.status, CheckStatus::Unavailable);
        assert_eq!(
            freshness(Some(dir.clone()), None).await,
            Freshness::NotChecked
        );
        assert_eq!(
            freshness(Some(dir.clone()), Some(&check)).await,
            Freshness::Unavailable
        );
        std::fs::write(&path, "# Sample\n\nA clean change.\n").unwrap();
        let check = inspect(&dir, base.as_deref(), &masker);
        assert_eq!(check.status, CheckStatus::Passed);
        assert!(
            check
                .summary
                .contains("Project tests and independent review were not run")
        );
        assert_eq!(check.changed_files, ["README.md"]);
        assert_eq!(
            freshness(Some(dir.clone()), Some(&check)).await,
            Freshness::Current
        );
        run_git(&dir, &["add", "README.md"]).unwrap();
        assert_eq!(
            freshness(Some(dir.clone()), Some(&check)).await,
            Freshness::Stale
        );
        std::fs::write(&path, "# Sample\n\nPrivate text.  \n").unwrap();
        let check = inspect(&dir, base.as_deref(), &masker);
        assert_eq!(check.status, CheckStatus::Failed);
        assert!(check.summary.contains("trailing whitespace"));
        assert!(
            !serde_json::to_string(&check)
                .unwrap()
                .contains("Private text")
        );
        run_git(&dir, &["add", "README.md"]).unwrap();
        std::fs::write(&path, "# Sample\n").unwrap();
        let check = inspect(&dir, base.as_deref(), &masker);
        assert_eq!(check.status, CheckStatus::Failed);
        assert!(check.summary.contains("README.md:3"));
        assert_eq!(freshness(None, Some(&check)).await, Freshness::Unavailable);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn changed_during_check_and_oversized_patches_are_not_verified() {
        let dir = repo();
        let base = head_commit(&dir).unwrap();
        let masker = SecretMasker::new();
        let snapshot = fingerprint(&dir, &base).unwrap();
        let others = untracked(&dir).unwrap();
        let file = dir.join("README.md");
        std::fs::write(&file, "Saved while checking\n").unwrap();
        let changed = inspect_snapshot(&dir, &base, &masker, snapshot, others);
        assert_eq!(changed.status, CheckStatus::Changed);
        assert!(changed.candidate.is_none());

        // Write a text patch larger than the cap without allocating it in RAM.
        let mut output = std::fs::File::create(&file).unwrap();
        io::copy(
            &mut io::repeat(b'x').take(32 * 1024 * 1024 + 1),
            &mut output,
        )
        .unwrap();
        drop(output);
        let huge = inspect(&dir, Some(&base), &masker);
        assert_eq!(huge.status, CheckStatus::Unavailable);
        assert!(huge.candidate.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn evidence_omits_extra_paths_and_never_verifies_unmerged_files() {
        let dir = repo();
        let base = head_commit(&dir).unwrap();
        let masker = SecretMasker::new();
        for n in 0..30 {
            std::fs::write(dir.join(format!("file{n}.txt")), "draft").unwrap();
        }
        let broad = inspect(&dir, Some(&base), &masker);
        assert_eq!(broad.changed_files.len(), 24);
        assert!(broad.files_omitted && broad.candidate.is_none());

        run_git(&dir, &["config", "user.name", "Test"]).unwrap();
        run_git(&dir, &["config", "user.email", "test@local"]).unwrap();
        for branch in ["one", "two"] {
            run_git(&dir, &["switch", "-c", branch, &base]).unwrap();
            std::fs::write(dir.join("README.md"), format!("{branch}\n")).unwrap();
            run_git(&dir, &["commit", "-am", "Local change"]).unwrap();
        }
        assert!(run_git(&dir, &["merge", "--no-edit", "one"]).is_err());
        assert!(!run_git(&dir, &["ls-files", "-u"]).unwrap().is_empty());
        let conflict = inspect(&dir, Some(&base), &masker);
        assert_eq!(conflict.status, CheckStatus::Unavailable);
        assert!(conflict.candidate.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn untracked_files_never_get_a_verified_version_or_share_secret_paths() {
        let dir = repo();
        let base = head_commit(&dir);
        let masker = SecretMasker::new();
        let before = inspect(&dir, base.as_deref(), &masker);
        std::fs::write(dir.join("draft.md"), "Untracked draft\n").unwrap();
        std::fs::write(dir.join(".env.production"), "PRIVATE").unwrap();
        let check = inspect(&dir, base.as_deref(), &masker);
        assert_eq!(check.status, CheckStatus::Incomplete);
        assert_eq!(check.changed_files, ["draft.md"]);
        assert!(check.files_omitted && check.candidate.is_none());
        assert_eq!(
            freshness(Some(dir.clone()), Some(&before)).await,
            Freshness::Stale
        );
        assert_eq!(
            freshness(Some(dir.clone()), Some(&check)).await,
            Freshness::Unavailable
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
