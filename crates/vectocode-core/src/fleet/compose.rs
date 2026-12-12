//! Integrate only material from reviewed paths, into a new disposable checkout.
//! Original project, worker indexes, branches and untracked files stay intact.
use super::*;
use crate::vault::SecretMasker;

const UNSAFE: &str = "The worker result changed, contains an unsupported file or is outside its assigned path. Inspect its working copy.";
const STOPPED: &str = "The combined copy was left in place. Inspect it before continuing.";

fn selected_files(
    a: &Assignment,
    cwd: &Path,
    base: &str,
    denied: &[String],
) -> Result<(String, Vec<String>), String> {
    let blocked = denied_paths(denied, false)?;
    let stamp = evidence::review_fingerprint(cwd).ok_or(UNSAFE)?;
    let tree = git::candidate_tree(cwd).map_err(|_| UNSAFE)?;
    let names = run_git(
        cwd,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "-z",
            base,
            &tree,
            "--",
            ".",
        ],
    )
    .map_err(|_| UNSAFE)?;
    let staged = run_git(
        cwd,
        &[
            "diff",
            "--cached",
            "--name-only",
            "--no-renames",
            "--no-ext-diff",
            "-z",
            base,
            "--",
            ".",
        ],
    )
    .map_err(|_| UNSAFE)?;
    if a.worker.read_only
        && (!names.is_empty()
            || !staged.is_empty()
            || evidence::head_commit(cwd).as_deref() != Some(base))
    {
        return Err(
            "A read-only assignment changed its copy. Its result was withheld from integration."
                .into(),
        );
    }
    let mut paths = vec![];
    let count = names.split_terminator('\0').count();
    if count > 4096 || staged.split_terminator('\0').count() > 4096 {
        return Err(UNSAFE.into());
    }
    for name in names
        .split_terminator('\0')
        .chain(staged.split_terminator('\0'))
    {
        if blocked.is_match(name)
            || name.contains('\u{fffd}')
            || name.chars().any(char::is_control)
            || git::is_forbidden_secret_path(name)
            || !(a.worker.folder == "."
                || name == a.worker.folder
                || name.starts_with(&format!("{}/", a.worker.folder)))
        {
            return Err(UNSAFE.into());
        }
        git::workspace_child(cwd, name).map_err(|_| UNSAFE)?;
        if paths.len() < count {
            paths.push(name.to_owned());
        }
    }
    if evidence::review_fingerprint(cwd).as_ref() != Some(&stamp) {
        return Err(UNSAFE.into());
    }
    Ok((tree, paths))
}

impl Dispatch {
    pub(crate) fn check_scope(&self, index: usize, cwd: &Path) -> Result<String, String> {
        selected_files(
            &self.plan.workers[index],
            cwd,
            &self.plan.base_commit,
            &self.plan.binding.denied,
        )
        .map(|(tree, _)| tree)
    }

    pub(crate) async fn combine(
        &self,
        trees: &HashMap<String, String>,
        masker: &SecretMasker,
    ) -> Result<String, String> {
        let p = &self.plan;
        if self.stopped()
            || binding(&self.db, &self.settings, &p.project_id, &p.thread_id)
                .map_err(|_| CHANGED)?
                != p.binding
        {
            return Err(
                "The approved source changed or the deadline expired. Worker copies are preserved."
                    .into(),
            );
        }
        let base = self.db.data_dir.join("worktrees").join(&p.project_id);
        let mut results = Vec::new();
        for a in &p.workers {
            let worker = git::resolve_worktree_path(&p.binding.root, Some(&a.worktree))
                .map_err(|_| UNSAFE)?;
            let (tree, paths) = selected_files(a, &worker, &p.base_commit, &p.binding.denied)?;
            if trees.get(&a.worktree) != Some(&tree) {
                return Err(UNSAFE.into());
            }
            results.push((tree, paths));
        }
        let (copy, _, _) = git::create_worktree(
            &p.binding.source,
            &base,
            &p.integration_worktree,
            Some(&p.base_commit),
            &[],
            &[],
            &[],
            &[],
            true,
            &[],
            masker,
            false,
        )
        .map_err(
            |_| "Cannot create an isolated integration checkout. Worker copies are preserved.",
        )?;
        let combined = PathBuf::from(copy.path);
        crate::verification::baseline(&self.db, &p.run_id, None, &combined);
        let mut expected = HashSet::new();
        let mut index_tree =
            run_git(&combined, &["rev-parse", "HEAD^{tree}"]).map_err(|_| STOPPED)?;
        let unchanged = |tree: &str| {
            !self.stopped()
                && evidence::head_commit(&combined).as_ref() == Some(&p.base_commit)
                && run_git(&combined, &["write-tree"]).is_ok_and(|current| current == tree)
                && run_git(&combined, &["diff", "--no-ext-diff", "--name-only"])
                    .is_ok_and(|s| s.is_empty())
                && run_git(&combined, &["ls-files", "--others", "-z"]).is_ok_and(|s| s.is_empty())
        };
        for (tree, paths) in &results {
            for batch in paths.chunks(100) {
                if !unchanged(&index_tree) {
                    return Err(STOPPED.into());
                }
                let mut args = vec![
                    "--literal-pathspecs",
                    "restore",
                    "--source",
                    tree.as_str(),
                    "--staged",
                    "--worktree",
                    "--",
                ];
                for name in batch {
                    git::workspace_child(&combined, name).map_err(|_| STOPPED)?;
                    if !expected.insert(name.as_str()) {
                        return Err(STOPPED.into());
                    }
                    args.push(name);
                }
                run_git(&combined, &args).map_err(|_| STOPPED)?;
                index_tree = run_git(&combined, &["write-tree"]).map_err(|_| STOPPED)?;
            }
        }
        let names = run_git(
            &combined,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "--no-ext-diff",
                "-z",
                &p.base_commit,
                "--",
                ".",
            ],
        )
        .map_err(|_| STOPPED)?;
        if names.split_terminator('\0').collect::<HashSet<_>>() != expected {
            return Err(STOPPED.into());
        }
        for (tree, paths) in &results {
            for batch in paths.chunks(100) {
                let mut check = vec![
                    "--literal-pathspecs",
                    "diff",
                    "--cached",
                    "--quiet",
                    "--no-ext-diff",
                    tree,
                    "--",
                ];
                check.extend(batch.iter().map(String::as_str));
                run_git(&combined, &check).map_err(|_| STOPPED)?;
            }
        }
        if !unchanged(&index_tree) {
            return Err(STOPPED.into());
        }
        crate::verification::evaluate(
            &self.db,
            &p.run_id,
            None,
            &p.integration_worktree,
            &combined,
            Some(&p.base_commit),
            masker,
        )
        .await;
        let checked = evidence::check_candidate(&combined, Some(&p.base_commit), masker).await;
        if checked.status != evidence::CheckStatus::Passed {
            return Err(checked.summary);
        }
        if !unchanged(&index_tree)
            || binding(&self.db, &self.settings, &p.project_id, &p.thread_id)
                .map_err(|_| CHANGED)?
                != p.binding
        {
            return Err(STOPPED.into());
        }
        Ok(format!(
            "Combined candidate saved in {}. Review the verification results before accepting it.",
            p.integration_worktree
        ))
    }

    pub(crate) fn save_integration(&self, ready: bool, reason: &str) {
        let _=self.db.with(|c|{
            c.execute("UPDATE fleet_runs SET details=json_set(details,'$.integrationStatus',?1,'$.integrationSummary',?2) WHERE run_id=?3",
                params![if ready{"ready"}else{"blocked"},reason,self.id()])?;
            Ok(())
        });
    }
}
