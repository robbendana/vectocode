//! Local workbench actions. Only the desktop can approve a new goal run.
//! Looking up a command or previewing its cost can never launch a model.
use super::*;
const EMPTY: &str =
    "No goal in this chat. Try /goal Fix the signup form or /goal 5h Fix it and test phone widths.";

pub(super) fn execute(
    ctx: &CommandContext<'_>,
    name: &str,
    args: &str,
    project: &str,
    thread: Option<&str>,
    wt: &str,
) -> Result<CommandExecutionResult, String> {
    let result = |kind: &str, message: String, data: Value, ui_action: Option<Value>| {
        Ok(CommandExecutionResult {
            ok: true,
            command: name.into(),
            kind: kind.into(),
            message,
            data,
            ui_action,
        })
    };
    if name != "/goal" && !args.is_empty() {
        return Err(format!("Run {name} on its own."));
    }
    match name {
        "/pulse" => {
            let rows=ctx.db.with(|c|{
                let mut st=c.prepare("SELECT COALESCE(p.name,'General'), t.title,t.id,
                    (SELECT COUNT(*) FROM runs r WHERE r.thread_id=t.id AND r.status='running'),
                    (SELECT COUNT(*) FROM triage_items a WHERE a.thread_id=t.id AND a.decision='pending' AND a.status='Needs OK')
                    FROM threads t LEFT JOIN projects p ON p.id=t.project_id
                    WHERE t.archived=0 AND (t.project_id='default' OR p.archived=0) AND
                    (EXISTS(SELECT 1 FROM runs r WHERE r.thread_id=t.id AND r.status='running') OR
                     EXISTS(SELECT 1 FROM triage_items a WHERE a.thread_id=t.id AND a.decision='pending' AND a.status='Needs OK'))
                    ORDER BY t.updated_at DESC,t.id")?;
                let rows=st.query_map([],|r|Ok(format!("{} / {} · {} running · {} waiting for approval",
                    r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,i64>(3)?,r.get::<_,i64>(4)?)))?;
                Ok(rows.collect::<Result<Vec<_>,_>>()?)
            }).map_err(|e|e.to_string())?;
            return result(
                "workspace_pulse",
                if rows.is_empty() {
                    "No active runs or pending decisions across open chats.".into()
                } else {
                    ctx.vault.masker().mask(&rows.join("\n"))
                },
                json!({"chats":rows.len()}),
                None,
            );
        }
        "/security" | "/code-review" => {
            if ctx.project_root.is_none() {
                return Err("Choose the project you want to check.".into());
            }
            let kind = if name == "/security" {
                "security"
            } else {
                "review"
            };
            return result(
                "start_local_check",
                "Opening local checks for this project.".into(),
                json!({"kind":kind}),
                None,
            );
        }
        "/checks" => {
            let id=ctx.db.with(|c|Ok(c.query_row("SELECT id FROM runs WHERE thread_id=?1 AND project_id=?2
                AND COALESCE(NULLIF(worktree_label,''),'main')=?3 ORDER BY started_at DESC,rowid DESC LIMIT 1",
                params![thread,project,wt],|r|r.get::<_,String>(0)).optional()?)).map_err(|e|e.to_string())?;
            return result(
                "run_checks",
                if id.is_some() {
                    "Opening the latest checks in this chat.".into()
                } else {
                    "No run in this chat and working copy yet.".into()
                },
                json!({"id":id}),
                None,
            );
        }
        _ => {}
    }
    let Some(tid) = thread else {
        if args.is_empty() {
            return result("goal_status", EMPTY.into(), json!({}), None);
        }
        return Err("Open a chat first.".into());
    };
    let prior=ctx.db.with(|c|Ok(c.query_row(
        "SELECT g.objective,g.hours,g.run_id,r.status,g.progress,g.outcome FROM work_goals g JOIN runs r ON r.id=g.run_id
         WHERE g.thread_id=?1 AND g.project_id=?2 AND g.wt=?3 AND g.visible=1 ORDER BY g.rowid DESC LIMIT 1",
        params![tid,project,wt],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?))
    ).optional()?)).map_err(|e|e.to_string())?;
    if args.is_empty() || args == "status" {
        let Some((goal, hours, id, status, progress, outcome)) = prior else {
            return result("goal_status", EMPTY.into(), json!({}), None);
        };
        let state = match status.as_str() {
            "completed" if !outcome.is_empty() => outcome.as_str(),
            "completed" => "Turn finished. Review the result against your goal.",
            "canceled" => "Paused. Use /goal resume when ready.",
            other => other,
        };
        return result(
            "goal_status",
            format!("{goal}\n{state}\n{progress}").trim().to_owned(),
            json!({"runId":id,"status":status,"hours":hours,"outcome":outcome}),
            None,
        );
    }
    if args == "pause" || args == "clear" {
        let (_, _, id, status, _, _) = prior.ok_or(EMPTY)?;
        if args == "pause" {
            if status != "running" {
                return Err("This goal is already stopped.".into());
            }
            return result(
                "pause_goal",
                "Pausing this goal.".into(),
                json!({"runId":id}),
                None,
            );
        }
        if status == "running" {
            return Err("Pause the goal before clearing it.".into());
        }
        ctx.db.with(|c|Ok(c.execute("UPDATE work_goals SET visible=0 WHERE project_id=?1 AND thread_id=?2 AND wt=?3 AND rowid <= (SELECT rowid FROM work_goals WHERE run_id=?4)",params![project,tid,wt,id])?)).map_err(|e|e.to_string())?;
        return result(
            "goal_cleared",
            "Goal cleared. The chat and its results are still here.".into(),
            json!({}),
            None,
        );
    }
    if prior.as_ref().is_some_and(|v| v.3 == "running") {
        return Err("Pause the active goal first with /goal pause.".into());
    }
    let (hours, objective) = if args == "edit" || args == "resume" {
        let (goal, hours, ..) = prior.ok_or(EMPTY)?;
        if args == "edit" {
            let prefix = if hours > 0 {
                format!("{hours}h ")
            } else {
                String::new()
            };
            return result(
                "goal_draft",
                "Edit the outcome and send it when ready.".into(),
                json!({"draft":format!("/goal {prefix}{goal}")}),
                None,
            );
        }
        (hours, goal)
    } else {
        let (hours, goal) = parse(args.strip_prefix("edit ").unwrap_or(args))?;
        (hours, ctx.vault.masker().mask(goal))
    };
    if objective.trim().is_empty() || objective.len() > 12000 {
        return Err("Give this goal a clear outcome of up to 12,000 bytes.".into());
    }
    let (model,provider,gear,shield,effort)=ctx.db.with(|c|Ok(c.query_row(
        "SELECT model,provider,mode,shield_mode,effort FROM threads WHERE id=?1 AND project_id=?2 AND archived=0",
        params![tid,project],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?))
    )?)).map_err(|e|e.to_string())?;
    let mut checks = vec![];
    let mut proof = String::new();
    let editable = ctx.project_root.is_some()
        && matches!(gear.as_str(), "Orchestrator" | "Quick" | "VectoHive")
        && matches!(shield.as_str(), "Balanced" | "Full Auto")
        && crate::adapters::can_request_plan(&provider);
    if editable {
        let cwd =
            crate::git::execution_dir(&ctx.db.data_dir, Some(project), ctx.project_root, Some(wt))
                .map_err(|e| e.to_string())?;
        match crate::verification::goal_checks(&cwd) {
            Ok(found) => (checks, proof) = found,
            Err(reason) if hours > 0 => return Err(reason),
            Err(_) => {}
        }
    } else if hours > 0 {
        return Err("Timed goals need a project, an editing permission and a connected CLI with read-only planning.".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    ctx.db.with(|c|{
        let tx=c.unchecked_transaction()?;
        tx.execute("DELETE FROM work_goals WHERE run_id IS NULL AND (expires<?1 OR thread_id=?2)",params![now,tid])?;
        tx.execute("INSERT INTO work_goals(id,project_id,thread_id,wt,objective,hours,model,provider,gear,shield,effort,proof,expires)
           VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
           params![id,project,tid,wt,objective,hours,model,provider,gear,shield,effort,proof,now+600000])?;
        tx.commit()?; Ok(())
    }).map_err(|e|e.to_string())?;
    result(
        "goal_ready",
        "Goal ready for the selected chat.".into(),
        json!({"objective":objective,"hours":hours,"checks":checks,"goalId":id,"model":model,"gear":gear,"provider":provider,"shield":shield}),
        None,
    )
}

fn parse(text: &str) -> Result<(i64, &str), String> {
    let text = text.trim();
    let (first, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    if let Some(digits) = first.strip_suffix(['h', 'H'])
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        let hours = digits
            .parse::<i64>()
            .ok()
            .filter(|h| (1..=24).contains(h))
            .ok_or("Choose between 1h and 24h.")?;
        if rest.trim().is_empty() {
            return Err("Add an outcome after the time limit.".into());
        }
        return Ok((hours, rest.trim()));
    }
    Ok((0, text))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duration_is_explicit_and_bounded() {
        for h in [1, 5, 10, 15, 20, 24] {
            assert_eq!(
                parse(&format!("{h}h Test mobile signup")).unwrap(),
                (h, "Test mobile signup")
            );
        }
        for s in ["0h run", "25h run", "5h", "99999999999999999999h run"] {
            assert!(parse(s).is_err());
        }
        assert_eq!(
            parse("Finish the footer").unwrap(),
            (0, "Finish the footer")
        );
    }
}
