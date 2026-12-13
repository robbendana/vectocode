//! Workspace speech is a resolver, not a standing change of destination.
//! Spoken turns can prepare a plan. Only the current reviewed revision can
//! authorize it, and no project receives another project's prompt or history.
use super::*;
use crate::evidence;
use crate::orchestrator::{RunUserMessage, ThreadRunParams, spawn_voice_run};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Instant;

const TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Runner {
    id: String,
    provider: String,
    model: String,
    worktree: String,
    checkout: Option<String>,
    owner: Option<String>,
    workers: Vec<Worker>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Worker {
    name: String,
    worktree: String,
    provider: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Task {
    id: String,
    project_id: String,
    title: String,
    project: String,
    root: Option<PathBuf>,
    worktree: String,
    branch: String,
    gear: String,
    model: String,
    provider: String,
    effort: String,
    shield: String,
    runs: Vec<Runner>,
    last_run: Option<(String, String)>,
    decisions: usize,
    policy: String,
    checkout: Option<String>,
}

#[derive(Clone, Debug)]
struct Step {
    action: String,
    requested_gear: Option<String>,
    independent_review: bool,
    prompt: String,
    previous: Option<String>,
    agent: Option<String>,
    targets: Vec<Task>,
    status: String,
    run: Option<String>,
    steer: Option<String>,
    review: Option<String>,
}
#[derive(Clone)]
struct Plan {
    session: String,
    id: String,
    turn: String,
    time: Instant,
    phase: &'static str,
    summary: String,
    checked: bool,
    last_edit: Option<usize>,
    steps: Vec<Step>,
}

#[derive(Default)]
pub(super) struct Desk {
    briefing: Option<Plan>,
    current: Option<Plan>,
    last: Option<Plan>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceVoiceControl {
    pub session_id: String,
    pub plan_id: String,
    pub action: String,
    pub step: Option<String>,
    pub thread_id: Option<String>,
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

fn stale() -> VoiceError {
    VoiceError::Invalid(
        "This plan or its destination changed. Ask again to review the current tasks.".into(),
    )
}

fn invalid(message: impl Into<String>) -> VoiceError {
    VoiceError::Invalid(message.into())
}

fn tasks(db: &Db) -> VoiceResult<Vec<Task>> {
    Ok(db.with(|c| {
        let mut runs: HashMap<(String,String), Vec<Runner>> = HashMap::new();
        let mut live = c.prepare(
            "SELECT id, project_id, thread_id, provider, model, COALESCE(worktree_label, ''),
                    checkout_key, execution_owner, worker_events_json
             FROM runs WHERE status='running' ORDER BY started_at DESC, rowid DESC")?;
        let mut rows = live.query([])?;
        while let Some(r) = rows.next()? {
            let workers = serde_json::from_str::<Vec<Value>>(&r.get::<_,String>(8)?).unwrap_or_default();
            let mut active = Vec::new();
            let mut seen = HashSet::new();
            for worker in workers.iter().rev() {
                let Some(name) = worker["worker"].as_str() else { continue };
                if !seen.insert(name.to_lowercase()) || !matches!(worker["status"].as_str(), Some("queued"|"running"|"working")) {
                    continue;
                }
                active.push(Worker {
                    name: name.to_string(),
                    worktree: worker["worktree"].as_str().unwrap_or_default().to_string(),
                    provider: worker["provider"].as_str().unwrap_or_default().to_string(),
                });
            }
            runs.entry((r.get(1)?,r.get(2)?)).or_default().push(Runner {
                id:r.get(0)?, provider:r.get(3)?, model:r.get(4)?, worktree:r.get(5)?,
                checkout:r.get(6)?, owner:r.get(7)?, workers:active,
            });
        }
        let mut query = c.prepare(
            "SELECT t.id,t.project_id,t.title,COALESCE(p.name,'General'),p.path,
                    COALESCE(NULLIF(t.worktree_path,''),'main'),t.branch,t.mode,t.model,t.provider,
                    t.effort,t.shield_mode,r.id,r.status,
                    (SELECT count(*) FROM triage_items q WHERE q.thread_id=t.id AND q.project_id=t.project_id
                     AND q.status='Needs OK' AND q.decision IN ('','pending'))
             FROM threads t LEFT JOIN projects p ON p.id=t.project_id
             LEFT JOIN runs r ON r.id=(SELECT rr.id FROM runs rr WHERE rr.thread_id=t.id
                              AND rr.project_id=t.project_id ORDER BY rr.started_at DESC,rr.rowid DESC LIMIT 1)
             WHERE t.archived=0 AND (p.archived=0 OR (t.project_id='default' AND p.id IS NULL))
             ORDER BY t.updated_at DESC,t.id")?;
        let items = query.query_map([], |row| {
            let id:String=row.get(0)?;
            let project_id:String=row.get(1)?;
            let last: Option<String> = row.get(12)?;
            let status: Option<String> = row.get(13)?;
            Ok(Task {
                runs: runs.remove(&(project_id.clone(),id.clone())).unwrap_or_default(),
                id,project_id,title:row.get(2)?,project:row.get(3)?,
                root:row.get::<_,Option<String>>(4)?.map(PathBuf::from),
                worktree:row.get(5)?,branch:row.get(6)?,gear:row.get(7)?,model:row.get(8)?,
                provider:row.get(9)?,effort:row.get(10)?,shield:row.get(11)?,
                last_run:last.zip(status),decisions:row.get::<_,i64>(14)? as usize,policy:String::new(),checkout:None,
            })
        })?.collect::<Result<Vec<_>,_>>()?;
        Ok(items)
    })?)
}

fn matches_name(a: &str, b: &str) -> bool {
    let normalize = |s: &str| {
        normalize_voice_text(
            s.trim()
                .trim_matches(['"', '“', '”', '\''])
                .trim_start_matches('@'),
        )
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
    };
    normalize(a) == normalize(b)
}

impl Task {
    fn has_agent(&self, name: &str) -> bool {
        self.runs.iter().any(|r| {
            matches_name(&r.provider, name)
                || matches_name("coordinator", name)
                || r.workers.iter().any(|w| matches_name(&w.name, name))
        })
    }
    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.decisions > 0 {
            parts.push(format!("{} awaiting approval", self.decisions));
        }
        if let Some(run) = self.runs.first() {
            let agents = run
                .workers
                .iter()
                .map(|w| w.name.as_str())
                .collect::<Vec<_>>();
            parts.push(if self.runs.len() > 1 {
                format!("{} runs active", self.runs.len())
            } else if !agents.is_empty() {
                format!("Working · {}", agents.join(", "))
            } else {
                format!("Working · {}", run.provider)
            });
        } else if let Some((_, state)) = &self.last_run {
            parts.push(
                match state.as_str() {
                    "completed" => "Completed",
                    "canceled" => "Stopped",
                    "interrupted" => "Interrupted",
                    "error" | "failed" => "Failed",
                    _ => "Idle",
                }
                .into(),
            );
        } else if parts.is_empty() {
            parts.push("Idle".into());
        }
        parts.join(" · ")
    }
    fn capture(&mut self, db: &Db, settings: &SettingsStore) -> VoiceResult<()> {
        let dir = crate::git::execution_dir(
            &db.data_dir,
            Some(&self.project_id),
            self.root.as_deref(),
            Some(&self.worktree),
        )
        .map_err(|_| invalid("Open the destination’s working copy before directing work there."))?;
        self.checkout = Some(evidence::checkout_key(&dir).ok_or_else(stale)?);
        let resolved = settings.resolve(Some(&self.project_id), self.root.as_deref());
        self.policy = format!(
            "{:x}",
            Sha256::digest(resolved.effective.to_string().as_bytes())
        );
        for (name, current) in [
            ("shieldMode", &self.shield),
            ("model", &self.model),
            ("effort", &self.effort),
        ] {
            if resolved
                .provenance
                .get(name)
                .is_some_and(|layer| matches!(layer.as_str(), "cli" | "managed"))
                && resolved.effective[name]
                    .as_str()
                    .is_some_and(|p| p != current)
            {
                return Err(invalid(
                    "The task conflicts with a managed setting. Check its project settings.",
                ));
            }
        }
        Ok(())
    }
}

fn find_targets(all: &[Task], address: &str) -> (Vec<Task>, Option<String>) {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^(?:agent\s+(.+?)(?:\s+(?:on|in)\s+(?:task|chat)\s+(.+?))?|(?:task|chat|conversation)\s+(.+?)|project\s+(.+?))(?:\s+in\s+project\s+(.+?))?$"
    ).unwrap()
    });
    let Some(m) = ADDRESS.captures(address.trim()) else {
        return (vec![], None);
    };
    let agent = m.get(1).map(|v| v.as_str().to_string());
    let title = m.get(2).or(m.get(3)).map(|v| v.as_str());
    let project = m.get(5).or(m.get(4)).map(|v| v.as_str());
    let targets = all
        .iter()
        .filter(|t| {
            title.is_none_or(|s| matches_name(&t.title, s) || t.id == s)
                && project.is_none_or(|s| matches_name(&t.project, s) || t.project_id == s)
                && agent.as_deref().is_none_or(|a| t.has_agent(a))
        })
        .cloned()
        .collect();
    (targets, agent)
}

fn number(word: &str) -> Option<usize> {
    match word.to_ascii_lowercase().as_str() {
        "one" | "first" => Some(0),
        "two" | "second" => Some(1),
        "three" | "third" => Some(2),
        "four" | "fourth" => Some(3),
        _ => word.parse::<usize>().ok()?.checked_sub(1),
    }
}

fn risky(prompt: &str) -> bool {
    static RISK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(push|deploy|publish|share|send|email|upload|approve|reject|merge|delete|erase|reset|production|secret|password|token|payment|purchase|force|credentials|external|rm|uninstall|install|bypass|permission|shield|full auto)\b"
    ).unwrap()
    });
    RISK.is_match(prompt)
}

/// A mode applies only to this reviewed turn, never to a different open tab.
/// Bare "path to ..." is ordinary speech unless the speaker names a task.
fn mode_request(text: &str) -> Option<(&'static str, bool, &str)> {
    static MODE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
      r"(?is)^(?:(use|run)\s+)?(?:vecto[ -]?)?(spark|quick|director|conduct(?:or)?|orchestrator|fleet|hive|flow|path)(\s+with\s+independent\s+review)?([,:.]?\s+)(?:to\s+)?(.+)$"
    ).unwrap()
    });
    let m = MODE.captures(text)?;
    let body = m.get(5)?.as_str().trim();
    if body
        .trim_end_matches(['.', '!'])
        .eq_ignore_ascii_case("mode")
    {
        return None;
    }
    let gear = match m[2].to_ascii_lowercase().as_str() {
        "spark" | "quick" => "Quick",
        "director" | "conduct" | "conductor" | "orchestrator" => "Orchestrator",
        "path" | "flow" => "VectoFlow",
        "fleet" | "hive" => "VectoHive",
        _ => return None,
    };
    if m.get(1).is_none()
        && m[4].trim().is_empty()
        && m.get(3).is_none()
        && !["tell ", "ask ", "task ", "project ", "start ", "chat "]
            .iter()
            .any(|p| body.to_lowercase().starts_with(p))
    {
        return None;
    }
    Some((gear, m.get(3).is_some(), body))
}

fn clause(text: &str, all: &[Task]) -> VoiceResult<Step> {
    static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?is)^(tell|ask|direct|steer|start|stop|cancel|resume|continue|open|show|status of|status for|check on|switch to|go to)\s+((?:agent|task|chat|conversation|project)\s+.+?)(?:\s+to\s+(.+))?$"
    ).unwrap()
    });
    let Some(parts) = COMMAND.captures(text.trim_matches([',', ' ', ';', '.'])) else {
        return Err(invalid(
            "Name one task or project per step. For example, “Tell task Checkout in project Store to check retries.”",
        ));
    };
    let verb = parts[1].to_ascii_lowercase();
    let address = parts[2].trim();
    let prompt = parts.get(3).map(|v| v.as_str().trim()).unwrap_or("");
    let (targets, agent) = find_targets(all, address);
    if targets.is_empty() {
        return Err(invalid(
            "No accessible match. Check the exact task, project or active agent name.",
        ));
    }
    let action = match verb.as_str() {
        "stop" | "cancel" => "stop",
        "open" | "show" | "switch to" | "go to" => "open",
        "status of" | "status for" | "check on" => "status",
        "resume" | "continue" => "resume",
        "steer" => "steer",
        "start" => "start",
        _ => "direct",
    };
    if (matches!(action, "status" | "open" | "stop") && !prompt.is_empty())
        || (matches!(action, "direct" | "start" | "steer") && prompt.is_empty())
        || prompt.contains("***")
        || prompt.len() > 5000
    {
        return Err(invalid(
            "Use a clear instruction without secrets. A stop or status check needs just the task name.",
        ));
    }
    Ok(Step {
        action: action.into(),
        requested_gear: None,
        independent_review: false,
        prompt: prompt.into(),
        previous: None,
        agent,
        targets,
        status: String::new(),
        run: None,
        steer: None,
        review: None,
    })
}

fn parse_steps(text: &str, all: &[Task]) -> VoiceResult<Vec<Step>> {
    static JOIN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)(?:\s+(?:and(?: then)?|then|also)\s+|[;,]\s*)(?:please\s+)?((?:tell|ask|direct|steer|start|resume|continue|stop|cancel|open|show|status of|status for)\s+(?:task|agent|chat|project|conversation)\s+)"
    ).unwrap()
    });
    let mut start = 0;
    let mut steps = Vec::new();
    for caps in JOIN.captures_iter(text) {
        steps.push(clause(&text[start..caps.get(0).unwrap().start()], all)?);
        start = caps.get(1).unwrap().start();
        if steps.len() >= 4 {
            return Err(invalid("Review up to four tasks at a time."));
        }
    }
    steps.push(clause(&text[start..], all)?);
    if steps.len() > 1
        && steps
            .iter()
            .any(|s| matches!(s.action.as_str(), "open" | "status"))
    {
        return Err(invalid(
            "Ask for a briefing separately from a list of instructions.",
        ));
    }
    Ok(steps)
}

impl Step {
    fn target(&self) -> VoiceResult<&Task> {
        match self.targets.as_slice() {
            [one] => Ok(one),
            _ => Err(stale()),
        }
    }
    fn view(&self, n: usize, mask: &SecretMasker) -> Value {
        let mut row = json!({"id":(n+1).to_string(),"action":self.action,"projectId":"","threadId":"",
            "title":"Choose a task","project":"","worktree":"","provider":"","model":"","shieldMode":"",
            "prompt":mask.mask(&self.prompt),"status":mask.mask(&self.status)});
        if let Some(review) = &self.review {
            row["reviewId"] = json!(review);
        }
        if let Some(previous) = &self.previous {
            row["previousPrompt"] = json!(mask.mask(previous));
        }
        if let Some(agent) = &self.agent {
            row["agent"] = json!(mask.mask(agent));
        }
        if let Ok(task) = self.target() {
            let run = task.runs.first();
            let model = run
                .map(|r| &r.model)
                .filter(|model| !model.is_empty())
                .unwrap_or(&task.model);
            let provider = run.map(|r| &r.provider).unwrap_or(&task.provider);
            row["title"] = json!(mask.mask(&task.title));
            row["threadId"] = json!(task.id);
            row["projectId"] = json!(task.project_id);
            row["project"] = json!(mask.mask(&task.project));
            row["provider"] = json!(mask.mask(provider));
            row["model"] = json!(mask.mask(model));
            row["gear"] = json!(self.requested_gear.as_deref().unwrap_or(&task.gear));
            row["independentReview"] = json!(self.independent_review);
            row["shieldMode"] = json!(mask.mask(&task.shield));
            row["worktree"] = json!(mask.mask(&task.worktree));
            if let Some(id) = self.run.as_ref().or_else(|| run.map(|r| &r.id)) {
                row["runId"] = json!(id);
            }
        } else {
            row["choices"] = json!(
                self.targets
                    .iter()
                    .map(|task| json!({
                        "project":mask.mask(&task.project),"title":mask.mask(&task.title),
                        "threadId":task.id,"worktree":mask.mask(&task.worktree)
                    }))
                    .collect::<Vec<_>>()
            );
        }
        row
    }
    fn prepare(
        &mut self,
        engine: &VoiceEngine,
        db: &Db,
        settings: &SettingsStore,
    ) -> VoiceResult<()> {
        let [task] = self.targets.as_mut_slice() else {
            self.status = "Choose a task".into();
            return Ok(());
        };
        if matches!(self.action.as_str(), "status" | "open") {
            self.status = task.describe();
            return Ok(());
        }
        task.capture(db, settings)?;
        if task.runs.len() > 1 {
            return Err(invalid(
                "Multiple runs share that task. Open it and select a single run.",
            ));
        }
        if let Some(run) = task.runs.first() {
            if !engine
                .run_registry
                .owns_active(&run.id, run.owner.as_deref())
            {
                return Err(invalid(
                    "That run belongs to another process or has ended. Refresh the task.",
                ));
            }
            if run.provider != "multi"
                && (run.worktree != task.worktree || run.checkout != task.checkout)
            {
                return Err(invalid(
                    "The run is attached to a different checkout. Open its original working copy.",
                ));
            }
        }
        if let Some(mode) = self.requested_gear.as_deref() {
            if !task.runs.is_empty()
                || !matches!(self.action.as_str(), "direct" | "start" | "fleet")
            {
                return Err(invalid(
                    "Choose an idle task for a new mode. A running task keeps its original mode.",
                ));
            }
            if mode == "VectoHive" {
                if task.project_id == "default" || task.root.is_none() {
                    return Err(invalid(
                        "Open a project before requesting team assignments.",
                    ));
                }
                if task.shield == "Plan" {
                    return Err(invalid("Plan only does not allow a team launch."));
                }
                self.action = "fleet".into();
                self.status = "Open Fleet review".into();
                return Ok(());
            }
        }
        if self.action == "direct" {
            self.action = if task.runs.is_empty() {
                "start"
            } else {
                "steer"
            }
            .into();
        }
        match self.action.as_str() {
            "steer" | "stop" if task.runs.is_empty() => {
                return Err(invalid(
                    "That task is idle. Say “tell task” to prepare new work.",
                ));
            }
            "start" | "resume" if !task.runs.is_empty() => {
                return Err(invalid(
                    "That task is already running. Ask for an update or steer it.",
                ));
            }
            "stop" if self.agent.is_some() && task.runs[0].provider == "multi" => {
                return Err(invalid(
                    "A team shares a run. Stop the whole task explicitly, or choose another action.",
                ));
            }
            "resume" => {
                let Some((_, status)) = &task.last_run else {
                    return Err(invalid("There is no previous run to continue."));
                };
                if status == "interrupted" {
                    return Err(invalid(
                        "Open the interrupted task and verify its previous process stopped before resuming.",
                    ));
                }
                if self.prompt.is_empty() {
                    self.prompt="Continue the previous task in this conversation. Check its saved progress and current working copy before doing more work.".into();
                }
            }
            _ => {}
        }
        if matches!(self.action.as_str(), "start" | "resume")
            && self.requested_gear.as_deref().unwrap_or(&task.gear) == "VectoHive"
        {
            return Err(invalid(
                "This task needs a team assignment. Open Team to choose workers and review their cost.",
            ));
        }
        self.status = match self.action.as_str() {
            "stop" => "Stop this run",
            _ if risky(&self.prompt) || task.shield == "Guarded" => "Request review only",
            "steer" => "Queue for the next step",
            "resume" => "Continue in a new turn · may use quota",
            _ => "Start a run · may use quota",
        }
        .into();
        Ok(())
    }
}

impl Plan {
    fn new(sid: &str, turn: &str, steps: Vec<Step>) -> Self {
        Self {
            session: sid.into(),
            id: new_id(),
            turn: turn.into(),
            time: Instant::now(),
            phase: "review",
            summary: String::new(),
            checked: false,
            last_edit: None,
            steps,
        }
    }
    fn view(&self, masker: &SecretMasker) -> Value {
        json!({"sessionId":self.session,"planId":self.id,"phase":self.phase,
            "summary":masker.mask(&self.summary),"isChecked":self.checked,
            "steps":self.steps.iter().enumerate().map(|(n,s)|s.view(n,masker)).collect::<Vec<_>>()})
    }
    fn revise(&mut self) {
        self.id = new_id();
        self.checked = false;
        self.time = Instant::now();
    }
    fn review(&mut self) -> VoiceResult<()> {
        self.revise();
        if self.steps.iter().any(|s| s.targets.len() != 1) {
            self.phase = "choose";
            self.summary =
                "More than one task matched. Choose the exact project and task before continuing."
                    .into();
            return Ok(());
        }
        let mut tasks = HashSet::new();
        let mut checkouts = HashSet::new();
        for step in &self.steps {
            let task = step.target()?;
            if !tasks.insert(&task.id) {
                return Err(invalid(
                    "Two steps name the same task. Combine their instructions before continuing.",
                ));
            }
            if matches!(step.action.as_str(), "start" | "resume")
                && !checkouts.insert(task.checkout.clone())
            {
                return Err(invalid(
                    "These tasks share a working copy. Use separate copies or start them individually.",
                ));
            }
        }
        if self.steps.len() == 1 && matches!(self.steps[0].action.as_str(), "status" | "open") {
            self.phase = "briefing";
            let target = self.steps[0].target()?;
            self.summary = format!(
                "{} in {}. {}.",
                target.title, target.project, self.steps[0].status
            );
        } else {
            self.phase = "review";
            let tasks = self
                .steps
                .iter()
                .map(|s| format!("{} in {}", s.targets[0].title, s.targets[0].project))
                .collect::<Vec<_>>()
                .join(", ");
            self.summary =
                format!("Review {tasks}. Nothing has started. You can change a numbered step.");
        }
        Ok(())
    }
    fn valid(&self, sid: &str) -> VoiceResult<()> {
        if self.session != sid || self.time.elapsed() > TTL {
            return Err(stale());
        }
        Ok(())
    }
    fn choose(
        &mut self,
        idx: usize,
        tid: &str,
        engine: &VoiceEngine,
        db: &Db,
        settings: &SettingsStore,
    ) -> VoiceResult<()> {
        if self.phase != "choose" {
            return Err(stale());
        }
        let row = self.steps.get_mut(idx).ok_or_else(stale)?;
        if row.targets.len() < 2 {
            return Err(stale());
        }
        let selected = row
            .targets
            .iter()
            .find(|t| t.id == tid)
            .ok_or_else(stale)?
            .clone();
        let latest = tasks(db)?
            .into_iter()
            .find(|t| t.id == selected.id)
            .ok_or_else(stale)?;
        if latest != selected {
            return Err(stale());
        }
        row.targets = vec![latest];
        row.prepare(engine, db, settings)?;
        self.review()
    }
    fn validate(&self, engine: &VoiceEngine, db: &Db, settings: &SettingsStore) -> VoiceResult<()> {
        if self.phase != "review" {
            return Err(stale());
        }
        let live = tasks(db)?;
        for row in &self.steps {
            let original = row.target()?;
            let mut task = live
                .iter()
                .find(|t| t.id == original.id)
                .ok_or_else(stale)?
                .clone();
            task.capture(db, settings)?;
            if task != *original {
                return Err(stale());
            }
            if let Some(run) = task.runs.first()
                && !engine
                    .run_registry
                    .owns_active(&run.id, run.owner.as_deref())
            {
                return Err(stale());
            }
            if matches!(row.action.as_str(), "start" | "resume")
                && live.iter().any(|t| {
                    t.project_id == task.project_id
                        && t.worktree == task.worktree
                        && !t.runs.is_empty()
                })
            {
                return Err(invalid(
                    "Another task is using this working copy. Wait or choose a separate copy.",
                ));
            }
        }
        Ok(())
    }
    fn summarize(&mut self) {
        let mut parts = Vec::new();
        for step in &self.steps {
            if let Ok(t) = step.target() {
                parts.push(format!("{} in {}. {}", t.title, t.project, step.status));
            }
        }
        self.summary = format!("{}.", parts.join(". "));
    }
    fn refresh_result(&mut self, db: &Db) -> VoiceResult<()> {
        let current = tasks(db)?;
        for step in &mut self.steps {
            let task = step.target()?;
            let Some(now) = current.iter().find(|t| {
                t.id == task.id && t.project_id == task.project_id && t.worktree == task.worktree
            }) else {
                step.status = "Task unavailable".into();
                continue;
            };
            step.status=db.with(|c| {
                if let Some(id)=&step.review {
                    return Ok(c.query_row("SELECT decision FROM triage_items WHERE id=?1 AND project_id=?2 AND thread_id=?3",
                        params![id,task.project_id,task.id], |r| r.get::<_,String>(0)).optional()?
                        .map(|d| if d=="pending" || d.is_empty(){ "Awaiting approval".into() }else{ format!("Review {d}") }).unwrap_or_else(||"Review unavailable".into()));
                }
                if let Some(id)=&step.steer {
                    return Ok(match c.query_row("SELECT delivered FROM steering_queue WHERE id=?1 AND thread_id=?2",
                        params![id,task.id], |r| r.get::<_,bool>(0)).optional()? {
                        Some(true)=>"Delivered to a completed step",
                        Some(false)=>"Queued for the next step",
                        None=>"Update unavailable",
                    }.into());
                }
                if let Some(run)=&step.run {
                    let status=c.query_row("SELECT status FROM runs WHERE id=?1 AND project_id=?2 AND thread_id=?3",
                        params![run,task.project_id,task.id], |r| r.get::<_,String>(0)).optional()?;
                    let mut detail=match status.as_deref() {
                        Some("completed")=>"Completed",Some("running")=>"Working",Some("canceled")=>"Stopped",
                        Some("interrupted")=>"Interrupted",Some("error")=>"Failed",_=>"Run unavailable",
                    }.to_string();
                    if now.decisions>0 { detail.push_str(&format!(" · {} awaiting approval",now.decisions)); }
                    return Ok(detail);
                }
                Ok(step.status.clone())
            })?;
        }
        self.summarize();
        Ok(())
    }
}

fn briefing(sid: &str, turn: &str, all: &[Task]) -> Plan {
    let mut important: Vec<_> = all
        .iter()
        .filter(|t| {
            t.decisions > 0
                || !t.runs.is_empty()
                || matches!(
                    t.last_run.as_ref().map(|(_, s)| s.as_str()),
                    Some("error" | "interrupted" | "failed")
                )
        })
        .collect();
    important.sort_by_key(|t| (t.decisions == 0, t.runs.is_empty()));
    let names = important
        .iter()
        .take(3)
        .map(|t| format!("{} in {}. {}", t.title, t.project, t.describe()))
        .collect::<Vec<_>>()
        .join(". ");
    let steps = important
        .into_iter()
        .take(20)
        .map(|task| Step {
            action: "status".into(),
            requested_gear: None,
            independent_review: false,
            prompt: String::new(),
            previous: None,
            agent: None,
            targets: vec![task.clone()],
            status: task.describe(),
            run: None,
            steer: None,
            review: None,
        })
        .collect();
    let mut plan = Plan::new(sid, turn, steps);
    plan.phase = "briefing";
    plan.summary = format!(
        "{} projects with tasks. {} awaiting approval, {} running. {}",
        all.iter()
            .map(|t| &t.project_id)
            .collect::<HashSet<_>>()
            .len(),
        all.iter().map(|t| t.decisions).sum::<usize>(),
        all.iter().map(|t| t.runs.len()).sum::<usize>(),
        names
    );
    plan
}

fn apply_step(
    step: &mut Step,
    engine: &VoiceEngine,
    db: &Db,
    settings: &SettingsStore,
    vault: &SecretVault,
    sid: &str,
    turn: &str,
) -> VoiceResult<()> {
    let task = step.target()?.clone();
    let mut fresh = tasks(db)?
        .into_iter()
        .find(|t| t.id == task.id)
        .ok_or_else(stale)?;
    fresh.capture(db, settings)?;
    if fresh != task {
        return Err(stale());
    }
    if step.action == "fleet" {
        // This receipt opens a separate capability-checked Fleet preview. It
        // neither reserves workers nor authorizes a provider invocation.
        step.status = "Review team assignments".into();
    } else if step.action == "stop" {
        let run = task.runs.first().ok_or_else(stale)?;
        cancel_thread_run(
            db,
            &engine.run_registry,
            &engine.run_events,
            &task.id,
            &run.id,
        )
        .map_err(|e| invalid(e.to_string()))?;
        step.run = Some(run.id.clone());
        step.status = "Stopped".into();
    } else if risky(&step.prompt) || task.shield == "Guarded" {
        let review = create_triage_item(
            db,
            &task.project_id,
            &task.id,
            "voice-coordinator",
            &task.provider,
            &task.worktree,
            "Workspace voice request",
            &step.prompt,
            "Needs OK",
        )?;
        step.review = Some(review.id.clone());
        let _ = engine
            .run_events
            .send(json!({"type":"triage.updated","projectId":task.project_id}));
        step.status = "Awaiting approval".into();
    } else if step.action == "steer" {
        let run = task.runs.first().ok_or_else(stale)?;
        if !engine
            .run_registry
            .owns_active(&run.id, run.owner.as_deref())
        {
            return Err(stale());
        }
        let id = format!("steer_{}", new_id());
        let who = step
            .agent
            .as_deref()
            .unwrap_or("coordinator")
            .trim_start_matches('@');
        let target = format!("@{who}");
        let message = if step.agent.is_some() {
            format!("For {target}: {}", step.prompt)
        } else {
            step.prompt.clone()
        };
        let inserted=db.with(|c|Ok(c.execute(
            "INSERT INTO steering_queue(id,thread_id,content,target,delivered,created_at,worktree_label,checkout_key)
             SELECT ?1,t.id,?2,?3,0,?4,?5,?6 FROM threads t JOIN runs r ON r.thread_id=t.id AND r.project_id=t.project_id
             WHERE t.id=?7 AND t.project_id=?8 AND t.archived=0 AND r.id=?9 AND r.status='running'
             AND COALESCE(NULLIF(t.worktree_path,''),'main')=?5 AND r.execution_owner IS ?10
             AND (t.project_id='default' OR EXISTS(SELECT 1 FROM projects p WHERE p.id=t.project_id AND p.archived=0))
             AND t.model=?11 AND t.shield_mode=?12 AND t.mode=?13",
            params![id,message,target,now_ms(),task.worktree,task.checkout,task.id,task.project_id,run.id,
                run.owner,task.model,task.shield,task.gear])?))?;
        if inserted != 1 {
            return Err(stale());
        }
        step.steer = Some(id.clone());
        step.status = if step.agent.is_some() {
            format!("Queued for {target} through this task")
        } else {
            "Queued for the next step".into()
        };
        let _ = engine
            .run_events
            .send(json!({"type":"thread.steered","threadId":task.id,"steerId":id}));
    } else {
        let budget = crate::adapters::model_budget_for(&task.provider, &task.model).tokens;
        let run = spawn_voice_run(
            ThreadRunParams {
                director: None,
                db: db.clone(),
                settings: settings.clone(),
                vault: vault.clone(),
                registry: engine.run_registry.clone(),
                events_tx: engine.run_events.clone(),
                project_id: task.project_id.clone(),
                project_root: task.root.clone(),
                thread_id: task.id.clone(),
                worktree: task.worktree.clone(),
                gear: step
                    .requested_gear
                    .clone()
                    .unwrap_or_else(|| task.gear.clone()),
                provider: task.provider.clone(),
                model: task.model.clone(),
                effort: task.effort.clone(),
                shield_mode: task.shield.clone(),
                prompt: step.prompt.clone(),
                token_budget: budget,
                simulate_tokens: 0,
                user_message: Some(RunUserMessage {
                    id: format!("msg_{}", new_id()),
                    content: step.prompt.clone(),
                    metadata: json!({"voiceSessionId":sid,"voiceTurnId":turn,"mentions":[]}),
                }),
                handoff: None,
                routing: None,
            },
            task.checkout.as_deref().ok_or_else(stale)?,
            &task.gear,
            step.requested_gear.as_deref() == Some("VectoFlow"),
        )
        .map_err(|err| invalid(err.to_string()))?;
        step.run = Some(run["id"].as_str().ok_or_else(stale)?.to_string());
        step.status = "Started".into();
        if step.independent_review
            && crate::verification::request_review(
                db,
                step.run.as_deref().unwrap_or_default(),
                None,
            )
            .is_err()
        {
            step.status = "Started · independent review request could not be saved".into();
        }
    }
    let _ = engine
        .run_events
        .send(json!({"type":"thread.updated","threadId":task.id}));
    Ok(())
}

fn command_text(text: &str) -> &str {
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:please\s+)?(?:workspace[,:]?\s+)?").unwrap());
    let clean = text.trim().trim_end_matches(['.', '!', '?']).trim();
    &clean[PREFIX.find(clean).unwrap().end()..]
}

pub(super) fn recognized(text: &str) -> bool {
    static WORKSPACE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)^(?:(?:tell|ask|direct|steer|start|stop|cancel|resume|continue|open|show|status of|status for|check on|switch to|go to)\s+",
        r"(?:agent|task|chat|conversation|project)\b|(?:change|correct|replace|edit|choose|pick)\s+step\b|",
        r"(?:what(?:['’]s| is) blocked(?:,? and what(?:['’]s| is) running)?(?: across (?:all |my )?(?:projects|the workspace))?|what needs my attention|",
        r"undo (?:that |the |my )?edit|read (?:my plan|progress|results)|show the workspace plan|go back to my chat|",
        r"briefing|brief me|give me a workspace briefing|show my plan|progress on my plan|check my plan|",
        r"return home|return to (?:my )?(?:original|home) chat|go home|cancel (?:my |the )?plan|",
        r"apply (?:my |the )?plan|confirm (?:my |the )?plan)$)"
    )).unwrap()
    });
    WORKSPACE.is_match(command_text(text))
        || mode_request(command_text(text)).is_some()
        || text.to_lowercase().starts_with("workspace ")
}

fn plan_action(plan: &Plan, mask: &SecretMasker) -> Value {
    json!({"type":"voice_workspace","workspace":plan.view(mask)})
}

impl VoiceEngine {
    fn workspace_session(&self, db: &Db, sid: &str) -> VoiceResult<()> {
        let exists=db.with(|c|Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM voice_sessions s WHERE s.id=?1 AND s.ended_at IS NULL
                AND (COALESCE(NULLIF(s.project_id,''),'default')='default'
                    OR EXISTS(SELECT 1 FROM projects WHERE id=s.project_id AND archived=0))
                AND (COALESCE(s.thread_id,'')='' OR EXISTS(SELECT 1 FROM threads t WHERE t.id=s.thread_id
                    AND t.project_id=COALESCE(NULLIF(s.project_id,''),'default') AND t.archived=0)))",
            [sid],|r|r.get::<_,bool>(0))?))?;
        if exists { Ok(()) } else { Err(stale()) }
    }

    /// Return only the minimum data needed to coordinate work. Never export
    /// code, paths, messages, approvals, tool arguments or instructions.
    pub fn coordinator_status(
        &self,
        db: &Db,
        sid: &str,
        vault: &SecretVault,
        args: &Value,
    ) -> VoiceResult<Value> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.active || state.note_request.is_some() || state.session_id.as_deref() != Some(sid)
        {
            return Err(stale());
        }
        self.workspace_session(db, sid)?;
        let home = session_request(db, sid, "")?.ok_or_else(stale)?;
        let mask = vault.masker();
        let label = |s: &str| mask.mask(s).chars().take(100).collect::<String>();
        let filter = args["projectId"].as_str().filter(|s| !s.is_empty());
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let mut entries = db
            .with(|c| {
                let mut q =
                    c.prepare("SELECT id,name FROM projects WHERE archived=0 ORDER BY name,id")?;
                let rows =
                    q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })?
            .into_iter()
            .filter(|(id, _)| filter.is_none_or(|f| f == id))
            .map(|(id, name)| json!({"projectId":id,"project":label(&name)}))
            .collect::<Vec<_>>();
        for t in tasks(db)?
            .into_iter()
            .filter(|t| filter.is_none_or(|f| f == t.project_id))
        {
            let mut status = t.describe();
            if t.runs
                .iter()
                .any(|r| !self.run_registry.owns_active(&r.id, r.owner.as_deref()))
            {
                status = "Run recorded but activity cannot be verified".into();
            }
            let (model, provider) = t
                .runs
                .first()
                .map(|r| (&r.model, &r.provider))
                .unwrap_or((&t.model, &t.provider));
            entries.push(json!({"projectId":t.project_id,"project":label(&t.project),"threadId":t.id,"thread":label(&t.title),
              "mode":match t.gear.as_str(){"VectoHive"=>"VectoFleet","Quick"=>"VectoSpark",_=>"VectoDirector"},"status":label(&status),"approvals":t.decisions,"model":label(model),"provider":label(provider)}));
        }
        let desk = self.workspace.lock().unwrap_or_else(|e| e.into_inner());
        let pending = desk.current.as_ref().is_some_and(|p| p.valid(sid).is_ok());
        let next = offset.saturating_add(40);
        Ok(
            json!({"homeProjectId":home.project_id,"homeThreadId":home.thread_id,"pendingReview":pending,
         "checkedAt":now_ms(),"nextOffset":(next<entries.len()).then_some(next),"entries":entries.into_iter().skip(offset).take(40).collect::<Vec<_>>()}),
        )
    }

    /// Model proposals and spoken commands share the same reviewed revision,
    /// task ownership checks and approval path. No provider tool can apply it.
    pub fn coordinator_plan(
        &self,
        db: &Db,
        settings: &SettingsStore,
        vault: &SecretVault,
        sid: &str,
        args: &Value,
    ) -> VoiceResult<Value> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Assignment {
            thread_id: String,
            instruction: String,
            action: Option<String>,
            mode: Option<String>,
            independent_review: Option<bool>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Batch {
            steps: Vec<Assignment>,
        }
        let batch: Batch =
            serde_json::from_value(args.clone()).map_err(|_| invalid("Invalid assignments."))?;
        if !(1..=8).contains(&batch.steps.len()) {
            return Err(invalid("Choose one to eight tasks."));
        }
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.active || state.session_id.as_deref() != Some(sid) || state.note_request.is_some()
        {
            return Err(stale());
        }
        self.workspace_session(db, sid)?;
        let mut desk = self.workspace.lock().unwrap_or_else(|e| e.into_inner());
        let all = tasks(db)?;
        let mask = vault.masker();
        let mut steps = Vec::new();
        for a in batch.steps {
            let target = all.iter().find(|t| t.id == a.thread_id).ok_or_else(stale)?;
            let action = a.action.unwrap_or_else(|| "direct".into());
            let prompt = a.instruction.trim();
            if !matches!(action.as_str(), "direct" | "resume" | "stop")
                || prompt.is_empty()
                || prompt.len() > 4000
                || mask.mask(prompt) != prompt
                || prompt.chars().any(|c| c.is_control() && c != '\n')
            {
                return Err(invalid(
                    "Choose a supported action and a short instruction without secrets.",
                ));
            }
            let requested_gear = match a.mode.as_deref() {
                Some("VectoFleet") => Some("VectoHive".into()),
                Some("VectoSpark") => Some("Quick".into()),
                Some("VectoDirector" | "VectoConduct") => Some("Orchestrator".into()),
                None if action == "direct"
                    && target.runs.is_empty()
                    && target.gear == "VectoHive" =>
                {
                    Some("VectoHive".into())
                }
                None => None,
                _ => return Err(invalid("Unknown mode.")),
            };
            let mut step = Step {
                action,
                requested_gear,
                independent_review: a.independent_review.unwrap_or(false),
                prompt: prompt.into(),
                previous: None,
                agent: None,
                targets: vec![target.clone()],
                status: String::new(),
                run: None,
                steer: None,
                review: None,
            };
            step.prepare(self, db, settings)?;
            steps.push(step);
        }
        let mut plan = Plan::new(sid, &new_id(), steps);
        plan.review()?;
        let result = plan_action(&plan, &mask);
        desk.current = Some(plan);
        Ok(result)
    }

    pub(super) fn workspace_turn(
        &self,
        db: &Db,
        settings: &SettingsStore,
        vault: &SecretVault,
        sid: &str,
        turn: &str,
        text: &str,
    ) -> VoiceResult<(String, Value)> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.active || state.session_id.as_deref() != Some(sid) {
            return Err(stale());
        }
        self.workspace_session(db, sid)?;
        let mut desk = self.workspace.lock().unwrap_or_else(|e| e.into_inner());
        let command = command_text(text);
        let mut lower = command.to_lowercase();
        if matches!(lower.as_str(), "show the workspace plan" | "read my plan") {
            lower = "show my plan".into();
        }
        if matches!(lower.as_str(), "read results" | "read progress") {
            lower = "progress on my plan".into();
        }
        if lower == "go back to my chat" {
            lower = "go home".into();
        }
        let mask = vault.masker();
        if lower.starts_with("return ") || lower == "go home" {
            return Ok((
                "Returning to your original chat.".into(),
                json!({"type":"voice_home","sessionId":sid}),
            ));
        }
        if matches!(
            lower.as_str(),
            "what needs my attention" | "briefing" | "brief me" | "give me a workspace briefing"
        ) || lower.contains("blocked") && lower.starts_with("what")
        {
            let plan = briefing(sid, turn, &tasks(db)?);
            let result = (mask.mask(&plan.summary), plan_action(&plan, &mask));
            desk.briefing = Some(plan);
            return Ok(result);
        }
        if matches!(
            lower.as_str(),
            "progress on my plan" | "check my plan" | "show my plan"
        ) {
            let mut plan = if lower == "show my plan" {
                desk.current.clone().or_else(|| desk.last.clone())
            } else {
                desk.last.clone().or_else(|| desk.current.clone())
            }
            .ok_or_else(|| invalid("There is no plan in this call yet."))?;
            if plan.session != sid {
                return Err(stale());
            }
            if plan.phase == "result" {
                plan.refresh_result(db)?;
            } else {
                plan.valid(sid)?;
            }
            if command.eq_ignore_ascii_case("read my plan") {
                plan.summary = plan
                    .steps
                    .iter()
                    .enumerate()
                    .map(|(idx, s)| {
                        let name = s
                            .targets
                            .first()
                            .map(|t| t.title.as_str())
                            .unwrap_or("unselected");
                        format!("Step {}. {}. {}. {}", idx + 1, name, s.action, s.prompt)
                    })
                    .collect::<Vec<_>>()
                    .join(". ");
            }
            return Ok((mask.mask(&plan.summary), plan_action(&plan, &mask)));
        }
        if lower.starts_with("apply ") || lower.starts_with("confirm ") {
            let mut plan = desk.current.clone().ok_or_else(stale)?;
            plan.valid(sid)?;
            plan.summary = "Check each destination and choose Apply on screen.".into();
            return Ok((plan.summary.clone(), plan_action(&plan, &mask)));
        }
        let edit = Regex::new(
            r"(?is)^(?:change|correct|replace|edit)\s+step\s+(\w+)(?:\s+(?:to|with)\s+|[.,:]\s*)(.+)$",
        )
        .unwrap();
        let pick = Regex::new(r"(?is)^(?:choose|pick)\s+step\s+(\w+)\s+(?:option|choice)\s+(\w+)$")
            .unwrap();
        let plan = if matches!(
            lower.as_str(),
            "cancel plan" | "cancel my plan" | "cancel the plan"
        ) {
            let mut plan = desk.current.take().ok_or_else(stale)?;
            plan.phase = "canceled";
            plan.summary = "Draft discarded. Existing work is still running.".into();
            plan.steps.clear();
            plan
        } else if lower.starts_with("undo ") {
            let mut plan = desk.current.clone().ok_or_else(stale)?;
            plan.valid(sid)?;
            let idx = plan
                .last_edit
                .take()
                .ok_or_else(|| invalid("There is no edit to undo."))?;
            let row = plan.steps.get_mut(idx).ok_or_else(stale)?;
            row.prompt = row.previous.take().ok_or_else(stale)?;
            row.prepare(self, db, settings)?;
            plan.review()?;
            plan.summary = format!("Restored step {}. Review the plan again.", idx + 1);
            plan
        } else if let Some(parts) = edit.captures(command) {
            let mut plan = desk.current.clone().ok_or_else(stale)?;
            plan.valid(sid)?;
            let idx = number(&parts[1]).ok_or_else(stale)?;
            let row = plan.steps.get_mut(idx).ok_or_else(stale)?;
            if !matches!(
                row.action.as_str(),
                "start" | "resume" | "steer" | "direct" | "fleet"
            ) {
                return Err(invalid(
                    "Only an instruction can be corrected. Name a new destination to change this step.",
                ));
            }
            let prompt = parts[2].trim();
            if prompt.is_empty()
                || prompt.contains("***")
                || prompt.len() > 5000
                || recognized(prompt)
            {
                return Err(invalid(
                    "Give the replacement instruction only, without secrets or another destination.",
                ));
            }
            row.previous = Some(std::mem::replace(&mut row.prompt, prompt.into()));
            row.prepare(self, db, settings)?;
            plan.review()?;
            plan.last_edit = Some(idx);
            plan.summary = format!("Changed step {} only. Review the updated plan.", idx + 1);
            plan
        } else if let Some(parts) = pick.captures(command) {
            let mut plan = desk.current.clone().ok_or_else(stale)?;
            plan.valid(sid)?;
            let idx = number(&parts[1]).ok_or_else(stale)?;
            let selected = number(&parts[2]).ok_or_else(stale)?;
            let id = plan
                .steps
                .get(idx)
                .and_then(|s| s.targets.get(selected))
                .ok_or_else(stale)?
                .id
                .clone();
            plan.choose(idx, &id, self, db, settings)?;
            plan
        } else {
            let all = tasks(db)?;
            let mut steps = if let Some((mode, independent_review, body)) = mode_request(command) {
                static NAMED: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r"(?i)^(?:tell|ask|start|direct|steer|stop|resume)\s+(?:task|chat|agent|project|conversation)\b").unwrap()
                });
                static TARGET: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r"(?i)^(?:task|chat|agent|project|conversation)\b").unwrap()
                });
                let mut steps = if NAMED.is_match(body) {
                    parse_steps(body, &all)?
                } else if TARGET.is_match(body) {
                    parse_steps(&format!("Tell {body}"), &all)?
                } else {
                    let home=db.with(|c|Ok(c.query_row("SELECT thread_id FROM voice_sessions WHERE id=?1 AND ended_at IS NULL",[sid],|r|r.get::<_,Option<String>>(0))?))?
                        .ok_or_else(||invalid("Name an existing task or start from an open conversation."))?;
                    let home = all.iter().find(|task| task.id == home).ok_or_else(stale)?;
                    // A different task may have a title identical to this ID.
                    // Resolve the implicit destination from the call owner only.
                    parse_steps(
                        &format!("Tell task {} to {body}", home.id),
                        std::slice::from_ref(home),
                    )?
                };
                if steps.len() != 1 {
                    return Err(invalid(
                        "When selecting a mode, review one task at a time. Use Fleet for independent assignments.",
                    ));
                }
                let step = &mut steps[0];
                step.requested_gear = Some(mode.into());
                step.independent_review = independent_review;
                steps
            } else {
                parse_steps(command, &all)?
            };
            for row in &mut steps {
                row.prepare(self, db, settings)?;
            }
            let mut plan = Plan::new(sid, turn, steps);
            plan.review()?;
            plan
        };
        let result = (mask.mask(&plan.summary), plan_action(&plan, &mask));
        if matches!(plan.phase, "review" | "choose") {
            desk.current = Some(plan);
        } else if plan.phase == "briefing" {
            desk.briefing = Some(plan);
        }
        Ok(result)
    }

    pub fn control_workspace(
        &self,
        db: &Db,
        settings: &SettingsStore,
        vault: &SecretVault,
        request: WorkspaceVoiceControl,
    ) -> VoiceResult<Value> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let sid = &request.session_id;
        if !state.active || state.session_id.as_ref() != Some(sid) {
            return Err(stale());
        }
        self.workspace_session(db, sid)?;
        let mut desk = self.workspace.lock().unwrap_or_else(|e| e.into_inner());
        let mut plan = [&desk.current, &desk.last, &desk.briefing]
            .into_iter()
            .flatten()
            .find(|p| p.id == request.plan_id && p.session == *sid)
            .cloned()
            .ok_or_else(stale)?;
        let mask = vault.masker();
        if matches!(plan.phase, "choose" | "review") && request.action != "cancel" {
            plan.valid(sid)?;
        }
        match request.action.as_str() {
            "choose" if plan.phase == "choose" => {
                let idx = request.step.as_deref().and_then(number).ok_or_else(stale)?;
                plan.choose(
                    idx,
                    request.thread_id.as_deref().ok_or_else(stale)?,
                    self,
                    db,
                    settings,
                )?;
                if plan.phase == "briefing" {
                    desk.current = None;
                    desk.briefing = Some(plan.clone());
                } else {
                    desk.current = Some(plan.clone());
                }
            }
            "refresh" if plan.phase == "review" => {
                plan.validate(self, db, settings)?;
                plan.id = new_id();
                plan.checked = true;
                plan.summary = "Destinations checked. Apply only the steps you reviewed.".into();
                desk.current = Some(plan.clone());
            }
            "refresh" if plan.phase == "briefing" => {
                plan = briefing(sid, &plan.turn, &tasks(db)?);
                desk.briefing = Some(plan.clone());
            }
            "refresh" | "progress" if plan.phase == "result" => {
                let before = plan.summary.clone();
                plan.refresh_result(db)?;
                desk.last = Some(plan.clone());
                // A quiet poll never adds duplicate speech or chat events.
                if request.action == "progress"
                    && (plan.summary == before
                        || plan.steps.iter().any(|s| s.status.starts_with("Working")))
                {
                    return Ok(json!({"workspace":plan.view(&mask)}));
                }
            }
            "cancel" if matches!(plan.phase, "choose" | "review") => {
                desk.current = None;
                plan.phase = "canceled";
                plan.summary = "Draft discarded. Existing work is unchanged.".into();
                plan.steps.clear();
            }
            "apply" if plan.phase == "review" && plan.checked => {
                // A revision is single-use, including partial or failed starts.
                desk.current = None;
                plan.validate(self, db, settings)?;
                let mut failed = false;
                for step in &mut plan.steps {
                    if failed {
                        step.status = "Skipped after an earlier error".into();
                        continue;
                    }
                    if let Err(e) = apply_step(step, self, db, settings, vault, sid, &plan.turn) {
                        step.status = mask.mask(&format!("Could not start. {e}"));
                        failed = true;
                    }
                }
                plan.phase = "result";
                plan.id = new_id();
                plan.checked = false;
                plan.summarize();
                desk.last = Some(plan.clone());
            }
            _ => return Err(stale()),
        }
        let summary = mask.mask(&plan.summary);
        let view = plan.view(&mask);
        drop(desk);
        drop(state);
        let (turn_id, created_at) = self
            .record_realtime_turn(db, vault, "assistant", &summary, sid)
            .ok_or_else(stale)?;
        self.emit(
            json!({"type":"voice.reply","action":"workspace_receipt","sessionId":sid,
            "text":summary,"turnId":turn_id,"createdAt":created_at}),
        );
        self.emit(
            json!({"type":"voice.tts_audio","mode":"browser","workspace":true,"sessionId":sid,"text":summary}),
        );
        Ok(json!({"workspace":view,"replyTurnId":turn_id,"replyCreatedAt":created_at}))
    }
}

/// Only explicit workspace commands in a final provider transcript enter the
/// dispatcher. Ordinary realtime conversation stays with its voice provider.
pub fn realtime_request(
    db: &Db,
    sid: &str,
    transcript: &str,
) -> VoiceResult<Option<VoiceDispatchRequest>> {
    if sid.is_empty()
        || !(recognized(transcript)
            || super::wireframe::recognized(transcript)
            || super::detect_gear_switch(&normalize_voice_text(transcript)).is_some())
    {
        return Ok(None);
    }
    session_request(db, sid, transcript)
}

/// Capture the exact originating settings before local transcription begins.
/// Dispatch validates them again after recording and before any task action.
pub fn session_request(
    db: &Db,
    sid: &str,
    transcript: &str,
) -> VoiceResult<Option<VoiceDispatchRequest>> {
    db.with(|c|Ok(c.query_row(
        "SELECT COALESCE(NULLIF(s.project_id,''),'default'),NULLIF(s.thread_id,''),t.mode,
         COALESCE(NULLIF(t.worktree_path,''),'main'),COALESCE(t.model,''),COALESCE(t.effort,''),COALESCE(t.shield_mode,'')
         FROM voice_sessions s LEFT JOIN threads t ON t.id=s.thread_id
         WHERE s.id=?1 AND s.ended_at IS NULL
         AND (COALESCE(s.thread_id,'')='' OR (t.archived=0 AND t.project_id=COALESCE(NULLIF(s.project_id,''),'default')))", [sid],|r|Ok(VoiceDispatchRequest{
            project_id:r.get(0)?,thread_id:r.get(1)?,gear:r.get(2)?,review_token:None,triage_item_id:None,
            transcript:transcript.into(),require_confirm_on_external:true,
            target:Some(VoiceTurnTarget{session_id:sid.into(),worktree:r.get(3)?,model:r.get(4)?,effort:r.get(5)?,shield_mode:r.get(6)?}),
        })).optional()?)).map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture {
        engine: VoiceEngine,
        db: Db,
        settings: SettingsStore,
        vault: SecretVault,
        session: String,
        dir: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("vc-workspace-{}", new_id()));
            let db = Db::open_in_dir(&dir).unwrap();
            let settings = SettingsStore::new(dir.clone(), json!({}));
            let vault = SecretVault::new(dir.clone(), true);
            vault
                .set_secret("VOICE_FIXTURE", "redact-workspace-44", Some("global"), None)
                .unwrap();
            db.with(|c|{
                for (id,project,title) in [("a","Home","Main"),("b","Store","Checkout"),("c","Docs","Guide"),("d","Cloud","API"),("e","Tests","Guide")] {
                    let path=dir.join(id);
                    std::fs::create_dir_all(&path).unwrap();
                    c.execute("INSERT INTO projects(id,name,path,created_at,updated_at)VALUES(?1,?2,?3,1,1)",
                        params![id,project,path.to_str()])?;
                    c.execute("INSERT INTO threads(id,project_id,title,mode,worktree_path,provider,model,created_at,updated_at)
                        VALUES(?1,?1,?2,'Quick','main','codex','codex:mock',1,1)",params![id,title])?;
                }
                Ok(())
            }).unwrap();
            let _mode = crate::adapters::override_test_adapter_mode(true);
            let engine = VoiceEngine::new();
            let session = engine
                .start_session(
                    &db,
                    &vault,
                    Some("a"),
                    Some("a"),
                    Some("local_whisper_piper"),
                )
                .unwrap()
                .state
                .session_id
                .unwrap();
            Self {
                engine,
                db,
                settings,
                vault,
                session,
                dir,
            }
        }
        async fn ask(&self, text: &str) -> Value {
            let req = realtime_request(&self.db, &self.session, text)
                .unwrap()
                .expect(text);
            let r = self
                .engine
                .dispatch_intent(&self.db, &self.settings, &self.vault, req)
                .await
                .unwrap();
            json!(r)
        }
        async fn plan(&self, text: &str) -> Value {
            let r = self.ask(text).await;
            assert_eq!(r["action"], "workspace", "{r}");
            r["clientAction"]["workspace"].clone()
        }
        fn control(&self, plan: &Value, action: &str) -> VoiceResult<Value> {
            self.engine
                .control_workspace(
                    &self.db,
                    &self.settings,
                    &self.vault,
                    WorkspaceVoiceControl {
                        session_id: self.session.clone(),
                        plan_id: plan["planId"].as_str().unwrap().into(),
                        action: action.into(),
                        step: Some("1".into()),
                        thread_id: Some("c".into()),
                    },
                )
                .map(|v| v["workspace"].clone())
        }
        fn apply(&self, plan: &Value) -> Value {
            let checked = self.control(plan, "refresh").unwrap();
            assert_eq!(checked["isChecked"], true);
            self.control(&checked, "apply").unwrap()
        }
        fn count(&self, table: &str) -> i64 {
            self.db
                .with(|c| {
                    Ok(c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?)
                })
                .unwrap()
        }
        fn cleanup(self) {
            drop(self.db);
            let _ = std::fs::remove_dir_all(self.dir);
        }
    }

    #[tokio::test]
    async fn workspace_modes_review_before_dispatch_and_keep_the_home_and_destination_settings() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        assert!(!recognized("path to an ordinary file"));
        for (request, gear) in [
            ("Use VectoSpark to explain the build", "Quick"),
            ("Use Quick to review the build", "Quick"),
            ("VectoDirector, review the app", "Orchestrator"),
            ("Use Vecto Director to review the layout", "Orchestrator"),
            ("Use Orchestrator to inspect the app", "Orchestrator"),
            ("Use Flow to plan the change", "VectoFlow"),
            ("Use Fleet to divide the work", "VectoHive"),
            ("VectoHive, separate the tasks", "VectoHive"),
        ] {
            assert_eq!(mode_request(request).unwrap().0, gear);
        }
        assert_eq!(detect_gear_switch("switch to vectospark"), Some("Quick"));
        assert_eq!(
            detect_gear_switch("use director mode"),
            Some("Orchestrator")
        );
        assert_eq!(
            detect_gear_switch("switch to vectofleet"),
            Some("VectoHive")
        );
        assert_eq!(
            detect_gear_switch("cambiar a vecto director"),
            Some("Orchestrator")
        );
        assert_eq!(
            detect_gear_switch("use conductor mode"),
            Some("Orchestrator")
        );
        assert_eq!(detect_gear_switch("do not switch to director"), None);
        assert_eq!(detect_gear_switch("do not switch to hive"), None);
        f.db.with(|c| {
            c.execute("UPDATE threads SET title='a' WHERE id='d'", [])?;
            Ok(())
        })
        .unwrap();
        let home = f.plan("Spark, explain the current build").await;
        assert_eq!(home["steps"][0]["gear"], "Quick");
        assert_eq!(home["steps"][0]["threadId"], "a");
        let path = f
            .plan("Path, tell task Checkout to add a retry check")
            .await;
        assert_eq!(path["steps"][0]["gear"], "VectoFlow");
        let fleet=f.plan("Fleet with independent review, tell task Checkout in project Store to split the fixes").await;
        let step = &fleet["steps"][0];
        assert_eq!(step["action"], "fleet");
        assert_eq!(step["gear"], "VectoHive");
        assert_eq!(step["independentReview"], true);
        assert_eq!(step["status"], "Open Fleet review");
        let revised = f.plan("Change step one to inspect the UI").await;
        let open = f.apply(&revised);
        assert_eq!(open["steps"][0]["status"], "Review team assignments");
        assert_eq!(f.count("runs"), 0);
        let director = f
            .plan("Director with independent review, tell task Checkout to check retries")
            .await;
        assert_eq!(director["steps"][0]["gear"], "Orchestrator");
        assert!(f.control(&director, "apply").is_err());
        let receipt = f.apply(&director);
        let id = receipt["steps"][0]["runId"].as_str().unwrap();
        let (gear,saved)=f.db.with(|c|Ok(c.query_row("SELECT r.gear,t.mode FROM runs r JOIN threads t ON t.id=r.thread_id WHERE r.id=?1 AND t.id='b'",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?)).unwrap();
        assert_eq!(gear, "Orchestrator");
        assert_eq!(saved, "Quick");
        assert_eq!(f.count("runs"), 1);
        for _ in 0..150 {
            if f.engine.run_registry.running_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let reports = crate::verification::reports(&f.db, id).unwrap();
        assert_eq!(reports["reports"][0]["review"]["status"], "pending");
        assert_eq!(reports["reports"][0]["checks"].as_array().unwrap().len(), 5);
        f.cleanup();
    }

    #[tokio::test]
    async fn workspace_call_directs_tasks_corrects_one_and_tracks_real_results() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let initial=f.ask("Tell task Checkout in project Store to check retries, and tell task Guide in project Docs to check links and tell task API to publish release").await;
        let plan = &initial["clientAction"]["workspace"];
        assert_eq!(plan["phase"], "review", "{initial}");
        assert_eq!(plan["steps"].as_array().unwrap().len(), 3);
        assert_eq!(f.count("runs"), 0);
        assert!(f.control(plan, "apply").is_err());
        let checked = f.control(plan, "refresh").unwrap();
        let earlier = f.plan("Change step two. Just rerun the failed test.").await;
        assert_eq!(earlier["steps"][1]["prompt"], "Just rerun the failed test");
        let restored = f.plan("Undo that edit").await;
        assert_eq!(restored["steps"][1]["prompt"], "check links");
        let edit = f.plan("Change step two to verify local anchors").await;
        assert_eq!(edit["steps"][0], plan["steps"][0]);
        assert_eq!(edit["steps"][2], plan["steps"][2]);
        assert_eq!(edit["steps"][1]["prompt"], "verify local anchors");
        assert_eq!(edit["steps"][1]["previousPrompt"], "check links");
        assert!(!edit["isChecked"].as_bool().unwrap());
        assert!(f.control(&checked, "apply").is_err());
        f.plan("Apply the plan").await;
        assert_eq!(f.count("runs"), 0);
        let approved = f.control(&edit, "refresh").unwrap();
        let result = f.control(&approved, "apply").unwrap();
        assert!(f.control(&approved, "apply").is_err());
        assert_eq!(f.count("runs"), 2, "{result}");
        assert_eq!(f.count("triage_items"), 1);
        assert_eq!(result["steps"][2]["status"], "Awaiting approval");
        f.db.with(|c| {
            for (tid, prompt) in [("b", "check retries"), ("c", "verify local anchors")] {
                let row: (String, String, String) = c.query_row(
                    "SELECT r.project_id,m.content,m.metadata_json FROM runs r
                    JOIN messages m ON r.request_message_id=m.id WHERE r.thread_id=?1",
                    [tid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
                assert_eq!((row.0.as_str(), row.1.as_str()), (tid, prompt));
                assert!(row.2.contains(&f.session));
            }
            Ok(())
        })
        .unwrap();
        let mut progress = f.plan("progress on my plan").await;
        for _ in 0..100 {
            if progress["steps"][0]["status"] == "Completed"
                && progress["steps"][1]["status"] == "Completed"
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            progress = f.control(&result, "refresh").unwrap();
        }
        assert_eq!(progress["steps"][0]["status"], "Completed", "{progress}");
        assert_eq!(progress["steps"][1]["status"], "Completed", "{progress}");
        let final_view = f.control(&result, "progress").unwrap();
        assert_eq!(final_view["steps"][2]["status"], "Awaiting approval");
        assert!(final_view["steps"][2]["reviewId"].is_string());
        let events = f.count("voice_events");
        f.control(&result, "progress").unwrap();
        assert_eq!(events, f.count("voice_events"));
        let blockers = f
            .plan("What’s blocked, and what’s running across my projects?")
            .await;
        assert_eq!(blockers["steps"][0]["threadId"], "d");
        assert!(blockers["summary"].as_str().unwrap().contains("5 projects"));
        let home = f.ask("return home").await;
        assert_eq!(home["clientAction"]["type"], "voice_home");
        let status = f.engine.stop_session(&f.db, &f.vault, None).unwrap();
        let turns = status.transcript_card.unwrap().turns;
        assert_eq!(turns[0].turn_id.as_deref(), initial["userTurnId"].as_str());
        assert_eq!(turns[1].turn_id.as_deref(), initial["replyTurnId"].as_str());
        assert!(turns.iter().all(|t| t.turn_id.is_some()));
        assert_eq!(
            f.db.with(|c| Ok(c.query_row(
                "SELECT thread_id FROM messages WHERE kind='voice_transcript'",
                [],
                |r| r.get::<_, String>(0)
            )?))
            .unwrap(),
            "a"
        );
        f.cleanup();
    }
    #[tokio::test]
    async fn workspace_choices_expiry_permissions_and_ownership_fail_closed() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        assert!(
            realtime_request(&f.db, &f.session, "Just thinking aloud")
                .unwrap()
                .is_none()
        );
        assert_eq!(
            f.ask("Tell task Unknown to change code").await["action"],
            "workspace_unavailable"
        );
        let ask = f.plan("Tell task Guide to check examples").await;
        assert_eq!(ask["phase"], "choose");
        assert_eq!(ask["steps"][0]["choices"].as_array().unwrap().len(), 2);
        assert!(f.control(&ask, "apply").is_err());
        let resolved = f.control(&ask, "choose").unwrap();
        assert_eq!(resolved["steps"][0]["threadId"], "c");
        let canceled = f.control(&resolved, "cancel").unwrap();
        assert_eq!(canceled["phase"], "canceled");
        assert!(f.control(&resolved, "refresh").is_err());
        let safe = f
            .ask("Tell task Checkout to copy redact-workspace-44")
            .await;
        assert_eq!(safe["action"], "workspace_unavailable");
        assert!(!safe.to_string().contains("redact-workspace-44"));
        let draft = f
            .plan("Tell task Checkout to check prices and tell task API to check docs")
            .await;
        let checked = f.control(&draft, "refresh").unwrap();
        f.db.with(|c| {
            c.execute(
                "UPDATE threads SET shield_mode='Full Auto' WHERE id='d'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(f.control(&checked, "apply").is_err());
        assert_eq!(f.count("runs"), 0);
        let expiring = f.plan("Tell task Checkout to check prices").await;
        f.engine
            .workspace
            .lock()
            .unwrap()
            .current
            .as_mut()
            .unwrap()
            .time -= TTL + Duration::from_secs(1);
        assert!(f.control(&expiring, "refresh").is_err());
        f.db.with(|c| {
            c.execute("UPDATE projects SET archived=1 WHERE id='c'", [])?;
            Ok(())
        })
        .unwrap();
        let match_one = f.plan("Open task Guide").await;
        assert_eq!(match_one["steps"][0]["threadId"], "e");
        let stale = f.plan("Tell task Checkout to check prices").await;
        f.engine.stop_session(&f.db, &f.vault, None).unwrap();
        assert!(f.control(&stale, "refresh").is_err());
        assert_eq!(f.count("runs"), 0);
        f.cleanup();
    }
    #[tokio::test]
    async fn workspace_active_agent_steer_stop_and_continue_use_exact_run() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let key = evidence::checkout_key(&f.dir.join("b")).unwrap();
        f.db.with(|c| {
            c.execute("INSERT INTO runs(id,project_id,thread_id,provider,model,started_at,worktree_label,checkout_key,worker_events_json)
             VALUES('run-test','b','b','codex','codex:mock',1,'main',?1,?2)",params![key,json!([{"worker":"Builder","status":"running","provider":"codex","worktree":"main"}]).to_string()])?;
            Ok(())
        }).unwrap();
        assert_eq!(
            f.ask("stop task Checkout").await["action"],
            "workspace_unavailable"
        );
        let signal = f.engine.run_registry.register("run-test");
        let agent = f.plan("Status of agent Builder on task Checkout").await;
        assert_eq!(agent["steps"][0]["runId"], "run-test");
        let draft = f
            .plan("Steer agent Builder on task Checkout to keep the API")
            .await;
        assert_eq!(draft["steps"][0]["action"], "steer");
        let receipt = f.apply(&draft);
        assert_eq!(f.count("steering_queue"), 1);
        assert_eq!(receipt["steps"][0]["runId"], "run-test");
        assert!(crate::commands::list_queued_steers(&f.db, "a").is_empty());
        assert!(
            crate::commands::list_queued_steers(&f.db, "b")[0]
                .content
                .contains("Builder")
        );
        let stopped = f.apply(&f.plan("Stop task Checkout").await);
        assert_eq!(stopped["steps"][0]["status"], "Stopped");
        assert!(*signal.borrow());
        let resumed = f.apply(&f.plan("Resume task Checkout").await);
        assert_eq!(resumed["steps"][0]["status"], "Started");
        assert_eq!(f.count("runs"), 2);
        for _ in 0..100 {
            if f.engine.run_registry.running_count() == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let delivered = f.control(&resumed, "refresh").unwrap();
        assert_eq!(delivered["steps"][0]["status"], "Completed", "{delivered}");
        assert!(crate::commands::list_queued_steers(&f.db, "b").is_empty());
        f.cleanup();
    }
    #[tokio::test]
    async fn workspace_briefing_and_batch_boundaries_cover_every_project() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        f.db.with(|c| {
            for i in 1..=24 {
                let id=format!("p{i}");
                c.execute("INSERT INTO projects(id,name,path,created_at,updated_at)VALUES(?1,?1,'',1,1)",[&id])?;
                c.execute("INSERT INTO threads(id,project_id,title,created_at,updated_at)VALUES(?1,?1,?1,1,1)",[&id])?;
                c.execute("INSERT INTO triage_items(id,project_id,thread_id,worker,title,status,created_at,updated_at)
                  VALUES(?1,?1,?1,'agent','review','Needs OK',1,1)",[&id])?;
            }
            Ok(())
        }).unwrap();
        let summary = f.plan("Workspace briefing").await;
        assert_eq!(summary["steps"].as_array().unwrap().len(), 20);
        let spoken = summary["summary"].as_str().unwrap();
        assert!(
            spoken.contains("29 projects") && spoken.contains("24 awaiting approval"),
            "{spoken}"
        );
        assert_eq!(spoken.matches(" in p").count(), 3);
        let direct = f.plan("Status of task p24").await;
        assert_eq!(direct["steps"][0]["projectId"], "p24");
        let four = "Tell task Main to check files and tell task Checkout to check code and tell task API to check tests and tell task Guide in project Docs to check docs";
        assert_eq!(f.plan(four).await["steps"].as_array().unwrap().len(), 4);
        assert_eq!(
            f.ask(&format!(
                "{four} and tell task Guide in project Tests to check docs"
            ))
            .await["action"],
            "workspace_unavailable"
        );
        assert_eq!(f.count("runs"), 0);
        f.cleanup();
    }
}
