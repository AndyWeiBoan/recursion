//! Workflows: a way of working, kept to run again. Steps of tasks (a step's tasks alongside),
//! each saying who does it (anyone free, a member; roles later), its tie to the step before, and
//! how to tell it is done. Not a plan: running one makes a plan in a chat (a run, plans.rs), which
//! then runs by itself (agents/auto.rs).
//!
//! A project's live in its folder, `.recursion/workflows/<id>.json` (whether they go into git is
//! the human's call); ones for every project in `~/.recursion/workflows/`. The human's saves are
//! versions; an agent's (`workflow_write`) are a draft the human publishes, and a draft never runs.
//! `{卡片}` in a task's text is the title of the card a run is for.

/// Workflow (and Debate) are hidden while agents messaging each other takes their place: the
/// agents aren't offered the `workflow_*` tools (a call still works, for what was made with them).
pub const SHOWN: bool = false;

use crate::workspace::{Assign, Rel};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One task of a workflow, as it will be in each run.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Spec {
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub goal: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub how: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub refs: String,
    /// Knowledge items (ids) for whoever does it: this step's data sources, whichever role runs it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub knowledge: Vec<String>,
    /// Files it makes, in its run's folder (`report.md`, `data/out.csv`): checked to be there when
    /// it's said to be done, and given to the steps after it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outputs: Vec<String>,
    /// How sending the run back was kept before branches (read once, then a branch: `migrate`).
    #[serde(default, skip_serializing)]
    pub back_to: Option<usize>,
    #[serde(default, skip_serializing)]
    pub back_max: Option<u32>,
    /// Done by Recursion itself, no agent woken: a command or Starlark. What it prints is its result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<Script>,
    /// A script's: what it printed is kept as this run variable (`{issue}` in the steps after).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub var: String,
    /// A script's: what it printed is written to this file too (a name: in its run's folder; `./x`
    /// the project's), one of its outputs.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// Where the run goes from here when something holds (the first that does); else on to the
    /// next step, and a failure waits for the human.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub branches: Vec<Branch>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detach: bool,
    #[serde(default)]
    pub assign: Assign,
    #[serde(default)]
    pub rel: Rel,
    /// The step (0 the first) `rel` is about: the same one as, or not, whoever did it. None: the
    /// step before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rel_to: Option<usize>,
    /// How to tell it is done, checked when its agent says it is (see agents/checks.rs).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<u32>,
    /// Done, it waits for the human to pass it before the run goes on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gate: bool,
    /// Its own time limit in minutes (else the workflow's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_m: Option<u32>,
}

/// A check of a task done: a command that must succeed (in the project's folder), or a file that must be there.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    Cmd { cmd: String, #[serde(default)] timeout_s: Option<u64> },
    File { path: String },
    /// A rule in Starlark on what it made (tools/recursion-rules): True passes.
    Rule { code: String },
    /// A criterion in words, judged by a small model apart from its agent.
    Prompt { text: String },
}

/// A script step's: a command run in the project's folder (whatever the machine has: python3,
/// node, gh…; the human allows it when saving the workflow), or Starlark (tools/recursion-rules:
/// nothing to install, no network, no files written).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Script {
    Cmd { cmd: String },
    Star { code: String },
    /// A poll of these members (ids) on the options in `file` (in its run's folder, one a line):
    /// done when every one of them has voted, the result its output. Made by a debate's run.
    Vote { question: String, voters: Vec<String>, file: String },
}

/// A way out of a step: when `when` holds, the run goes `to`. Going back to an earlier step does
/// those steps again, at most `max` times (BACK_MAX if not said), then the human decides.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Branch {
    pub when: Cond,
    pub to: Goto,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
}

/// What a branch waits for. A script's success is looked at first: what it printed only once it
/// succeeded (a `gh` that couldn't reach GitHub prints nothing too).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Cond {
    /// It failed: a script's exit status, an agent's task_fail.
    Failed,
    /// A script succeeded and printed nothing.
    Empty,
    /// A script succeeded and printed this.
    Contains { text: String },
    /// Its agent finished it with this outcome (task_done's `outcome`).
    Outcome { name: String },
    /// Its agent finished it, and this Starlark comes to True on what it made (tools/recursion-rules):
    /// Recursion judges, not the agent. A step's branches are its agent's outcomes or rules, not both.
    Rule { code: String },
    /// It finished and nothing else held (none picked, no rule, nothing in what it printed).
    Else,
}

/// Where a branch goes: a step (0 the first), or the end of the run (done or failed), or the human.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Goto {
    Step { n: usize },
    Done,
    Fail,
    Wait,
}

impl Spec {
    /// What older workflows kept apart as one: sending back is a branch on an outcome.
    pub fn migrate(&mut self) {
        if let Some(n) = self.back_to.take() {
            if !self.branches.iter().any(|b| matches!(b.when, Cond::Outcome { .. }) && matches!(b.to, Goto::Step { .. })) {
                self.branches.push(Branch { when: Cond::Outcome { name: crate::tr!("wf.backOutcome") }, to: Goto::Step { n }, max: self.back_max });
            }
        }
        self.back_max = None;
    }
}

/// `{name}` in a step's words or command: its run's variable, as it is now.
pub fn fill_vars(s: &str, vars: &std::collections::BTreeMap<String, String>) -> String {
    if vars.is_empty() || !s.contains('{') {
        return s.to_string();
    }
    vars.iter().fold(s.to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

/// What an agent proposed: not run until the human publishes it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Draft {
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub steps: Vec<Vec<Spec>>,
    /// The agent's alias.
    pub by: String,
    #[serde(default)]
    pub why: String,
    pub at: u64,
    /// The chat it was written in.
    #[serde(default)]
    pub chat: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Version {
    pub version: u32,
    /// "" is the human; else the agent whose draft it was.
    #[serde(default)]
    pub by: String,
    pub at: u64,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Workflow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    /// 0: only a draft so far.
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub steps: Vec<Vec<Spec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<Draft>,
    #[serde(default)]
    pub history: Vec<Version>,
    /// Chats it belongs to: made there, or set to run there. Shown first in their Tasks.
    #[serde(default)]
    pub chats: Vec<String>,
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub updated: u64,
    /// Where it lives ("project" or "shared"): not saved, set when read.
    #[serde(default, skip_serializing)]
    pub scope: String,
    /// Minutes a task of a run may go without a sign of life from its agent (a step can say its
    /// own): reminded, then as long again and it waits for the human. Part of the version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_m: Option<u32>,
    /// When it runs by itself. Not part of the version: changing them is no new version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub triggers: Vec<Trigger>,
    /// What kind it is: "" (steps as written) or "debate" (its steps are made for each run from
    /// what the human gives then: a topic, who debates, who moderates; see `debate_steps`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    /// A debate's rounds of speaking (DEBATE_ROUNDS if not said).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rounds: Option<u8>,
    /// Its runs' agents at once (each run adds its own); None: RUN_AGENTS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_agents: Option<u8>,
    /// Chats its runs' agents may read (they start knowing nothing of any).
    #[serde(default, skip_serializing_if = "crate::workspace::Sources::is_none")]
    pub sources: crate::workspace::Sources,
    /// How free its runs' agents are; None: as the chat's own agents are (when they agree).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::workspace::PermMode>,
    /// The account its runs' agents of each kind use ("claude" / "codex" → account id); a kind
    /// not here: the usual one.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub accounts: std::collections::BTreeMap<String, String>,
}

pub const DEBATE_ROUNDS: u8 = 3;
pub const DEBATE_ROUNDS_MAX: u8 = 5;

impl Workflow {
    pub fn is_debate(&self) -> bool {
        self.kind == "debate"
    }
    pub fn debate_rounds(&self) -> u8 {
        self.rounds.unwrap_or(DEBATE_ROUNDS).clamp(1, DEBATE_ROUNDS_MAX)
    }
}

/// When a workflow starts a run by itself, and in which chat.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Trigger {
    pub id: String,
    #[serde(default)]
    pub on: bool,
    pub when: When,
    /// The chat (panel) its runs are in.
    pub chat: String,
    /// Start another run even while the last one is still going (else that time is skipped).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub overlap: bool,
    /// The next time it fires (ms), worked out when it is saved and after each time.
    #[serde(default)]
    pub next: u64,
    /// What came of the times it fired, the latest last (a few kept).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fired: Vec<Fired>,
    #[serde(default)]
    pub created: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum When {
    /// Every day at "HH:MM", local time.
    Daily { at: String },
    /// On these weekdays (0 Sunday … 6 Saturday) at "HH:MM".
    Weekly { days: Vec<u8>, at: String },
    /// Every n seconds, minutes or hours from when it was made.
    Every { n: u32, unit: Unit },
    /// Every n hours (as `Every` was first kept).
    Hours { n: u32 },
    /// Five fields: minute hour day-of-month month day-of-week.
    Cron { expr: String },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    S,
    M,
    H,
}

impl Unit {
    fn ms(self) -> u64 {
        match self {
            Unit::S => 1000,
            Unit::M => 60_000,
            Unit::H => 3_600_000,
        }
    }
}

impl Default for When {
    fn default() -> Self {
        When::Daily { at: "09:00".into() }
    }
}

/// One time a trigger came due.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Fired {
    pub at: u64,
    /// "ran", "missed" (Recursion wasn't running then), "skipped" (`why`), or "now" (立刻跑一次).
    pub what: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// The run's plan id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub run: String,
}

const FIRED_KEPT: usize = 20;

/// Local time of `ms` as (minute, hour, day of month, month 1-12, weekday 0 Sunday).
fn local(ms: u64) -> (u32, u32, u32, u32, u32) {
    let t = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_min as u32, tm.tm_hour as u32, tm.tm_mday as u32, (tm.tm_mon + 1) as u32, tm.tm_wday as u32)
}

fn hhmm(at: &str) -> Option<(u32, u32)> {
    let (h, m) = at.trim().split_once(':')?;
    let (h, m) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// One cron field: which values (in `lo..=hi`) it allows.
fn cron_field(f: &str, lo: u32, hi: u32) -> Option<Vec<bool>> {
    let mut ok = vec![false; hi as usize + 1];
    for part in f.split(',') {
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().ok().filter(|s| *s > 0)?),
            None => (part, 1),
        };
        let (a, b) = if range == "*" {
            (lo, hi)
        } else if let Some((a, b)) = range.split_once('-') {
            (a.parse().ok()?, b.parse().ok()?)
        } else {
            let a: u32 = range.parse().ok()?;
            (a, if step > 1 { hi } else { a })
        };
        if a < lo || b > hi || a > b {
            return None;
        }
        let mut v = a;
        while v <= b {
            ok[v as usize] = true;
            v += step;
        }
    }
    Some(ok)
}

/// A cron expression's five fields, or None if it isn't one.
fn cron(expr: &str) -> Option<[Vec<bool>; 5]> {
    let f: Vec<&str> = expr.split_whitespace().collect();
    if f.len() != 5 {
        return None;
    }
    let mut dow = cron_field(f[4], 0, 7)?;
    if dow[7] {
        dow[0] = true;
    }
    Some([cron_field(f[0], 0, 59)?, cron_field(f[1], 0, 23)?, cron_field(f[2], 1, 31)?, cron_field(f[3], 1, 12)?, dow])
}

impl When {
    /// Whether it makes sense (a time, some days, a cron of five fields).
    pub fn check(&self) -> Result<(), String> {
        let ok = match self {
            When::Daily { at } => hhmm(at).is_some(),
            When::Weekly { days, at } => hhmm(at).is_some() && !days.is_empty() && days.iter().all(|d| *d < 7),
            When::Hours { n } => (1..=24 * 31).contains(n),
            When::Every { n, unit } => *n >= 1 && *n as u64 * unit.ms() <= 31 * 24 * 3_600_000,
            When::Cron { expr } => cron(expr).is_some(),
        };
        if ok { Ok(()) } else { Err(crate::tr!("trig.err.when")) }
    }

    /// The first time it comes due after `after` (ms), from `from` (when it was made, for every n
    /// hours); 0 if none within a year.
    pub fn next(&self, after: u64, from: u64) -> u64 {
        const MIN: u64 = 60_000;
        let every = match self {
            When::Hours { n } => Some(*n as u64 * 3_600_000),
            When::Every { n, unit } => Some(*n as u64 * unit.ms()),
            _ => None,
        };
        if let Some(every) = every.filter(|e| *e > 0) {
            let from = from.min(after);
            return from + ((after - from) / every + 1) * every;
        }
        let c = match self {
            When::Cron { expr } => cron(expr),
            _ => None,
        };
        let fits = |ms: u64| {
            let (mi, h, d, mo, wd) = local(ms);
            match self {
                When::Daily { at } => hhmm(at) == Some((h, mi)),
                When::Weekly { days, at } => hhmm(at) == Some((h, mi)) && days.contains(&(wd as u8)),
                When::Cron { .. } => c.as_ref().is_some_and(|c| c[0][mi as usize] && c[1][h as usize] && c[2][d as usize] && c[3][mo as usize] && c[4][wd as usize]),
                When::Hours { .. } | When::Every { .. } => false,
            }
        };
        let mut t = (after / MIN + 1) * MIN;
        for _ in 0..366 * 24 * 60 {
            if fits(t) {
                return t;
            }
            t += MIN;
        }
        0
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

fn shared_dir() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("recursiond-test-workflows-{}", std::process::id()));
    }
    crate::home().join("workflows")
}

fn project_dir(cwd: &str) -> PathBuf {
    Path::new(cwd).join(".recursion").join("workflows")
}

/// Home's chats run in the home folder: what they keep is shared, never in `~/.recursion` by
/// another way round (which is the real one even when testing with another home).
fn is_home(cwd: &str) -> bool {
    dirs::home_dir().is_some_and(|h| Path::new(cwd) == h)
}

fn dir_of(cwd: &str, scope: &str) -> PathBuf {
    if scope == "shared" || is_home(cwd) { shared_dir() } else { project_dir(cwd) }
}

fn ok_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())
}

fn read_dir(dir: &Path, scope: &str) -> Vec<Workflow> {
    let mut out: Vec<Workflow> = std::fs::read_dir(dir)
        .map(|d| d.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "json")).filter_map(|e| serde_json::from_slice::<Workflow>(&std::fs::read(e.path()).ok()?).ok()).collect())
        .unwrap_or_default();
    for w in &mut out {
        w.scope = scope.to_string();
        // Files to be there were checks once; now they are a step's outputs (`./` the project's).
        for t in w.steps.iter_mut().chain(w.draft.iter_mut().flat_map(|d| d.steps.iter_mut())).flatten() {
            t.migrate();
            let (files, rest): (Vec<Check>, Vec<Check>) = std::mem::take(&mut t.checks).into_iter().partition(|c| matches!(c, Check::File { path } if !path.starts_with('/')));
            t.checks = rest;
            for c in files {
                if let Check::File { path } = c {
                    let o = format!("./{}", path.trim_start_matches("./"));
                    if !t.outputs.contains(&o) {
                        t.outputs.push(o);
                    }
                }
            }
        }
    }
    out
}

/// A project's workflows, then the shared ones: by name.
pub fn list(cwd: &str) -> Vec<Workflow> {
    let _l = lock();
    let mut out = own(cwd);
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    let mut shared = read_dir(&shared_dir(), "shared");
    shared.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out.extend(shared);
    out
}

pub fn get(cwd: &str, id: &str) -> Option<Workflow> {
    list(cwd).into_iter().find(|w| w.id == id)
}

/// By id, or by name (any case).
pub fn find(cwd: &str, key: &str) -> Option<Workflow> {
    let key = key.trim();
    list(cwd).into_iter().find(|w| w.id == key || w.name.eq_ignore_ascii_case(key))
}

fn write(cwd: &str, w: &Workflow) -> Result<(), String> {
    if !ok_id(&w.id) {
        return Err("bad workflow id".into());
    }
    let dir = dir_of(cwd, &w.scope);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("{}.json", w.id));
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(w).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn clean(steps: Vec<Vec<Spec>>) -> Result<Vec<Vec<Spec>>, String> {
    let steps: Vec<Vec<Spec>> = steps
        .into_iter()
        .map(|s| s.into_iter().map(|mut t| (t.text = t.text.trim().to_string(), t.migrate(), t).2).filter(|t| !t.text.is_empty()).collect::<Vec<_>>())
        .filter(|s: &Vec<Spec>| !s.is_empty())
        .collect();
    if steps.is_empty() {
        return Err(crate::tr!("wf.err.empty"));
    }
    for (i, s) in steps.iter().enumerate() {
        for t in s {
            match &t.script {
                Some(Script::Cmd { cmd }) if cmd.trim().is_empty() => return Err(crate::tr!("wf.err.noScript", step = i + 1)),
                Some(Script::Star { code }) if code.trim().is_empty() => return Err(crate::tr!("wf.err.noScript", step = i + 1)),
                _ => {}
            }
            if !t.file.is_empty() && (t.file.starts_with('/') || t.file.contains("..")) {
                return Err(crate::tr!("wf.err.file", step = i + 1));
            }
            let has = |f: fn(&Cond) -> bool| t.branches.iter().any(|b| f(&b.when));
            if has(|c| matches!(c, Cond::Outcome { .. })) && has(|c| matches!(c, Cond::Rule { .. })) {
                return Err(crate::tr!("wf.err.branchMix", step = i + 1));
            }
            if t.branches.iter().filter(|b| b.when == Cond::Else).count() > 1 {
                return Err(crate::tr!("wf.err.branchElse", step = i + 1));
            }
            for b in &t.branches {
                if matches!(&b.when, Cond::Rule { code } if code.trim().is_empty()) {
                    return Err(crate::tr!("wf.err.branchRule", step = i + 1));
                }
                if matches!(&b.when, Cond::Outcome { name } if name.trim().is_empty()) || matches!(&b.when, Cond::Contains { text } if text.is_empty()) {
                    return Err(crate::tr!("wf.err.branchName", step = i + 1));
                }
                if matches!(b.to, Goto::Step { n } if n >= steps.len()) {
                    return Err(crate::tr!("wf.err.branchTo", step = i + 1));
                }
                if t.script.is_none() && matches!(b.when, Cond::Empty | Cond::Contains { .. }) {
                    return Err(crate::tr!("wf.err.branchScript", step = i + 1));
                }
                if t.script.is_some() && matches!(b.when, Cond::Outcome { .. } | Cond::Rule { .. }) {
                    return Err(crate::tr!("wf.err.branchAgent", step = i + 1));
                }
            }
        }
    }
    Ok(steps)
}

/// How many times a step may send its run back when its workflow doesn't say.
pub const BACK_MAX: u32 = 3;

/// The human saves a workflow (new without an id): a new version, run from now on.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
pub fn save(cwd: &str, id: Option<&str>, scope: &str, name: &str, note: &str, steps: Vec<Vec<Spec>>, timeout_m: Option<u32>, chat: Option<&str>, kind: &str, rounds: Option<u8>, run: Option<(Option<u8>, crate::workspace::Sources)>) -> Result<Workflow, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(crate::tr!("wf.err.noName"));
    }
    let debate = kind == "debate";
    // A debate's steps are made for each run; it keeps none of its own.
    let steps = if debate { vec![] } else { clean(steps)? };
    let rounds = rounds.filter(|_| debate).map(|r| r.clamp(1, DEBATE_ROUNDS_MAX));
    let _l = lock();
    let now = crate::workspace::now_ms();
    let mut w = match id {
        Some(id) => list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?,
        None => Workflow { id: crate::model::new_id(), scope: if scope == "shared" || is_home(cwd) { "shared".into() } else { "project".into() }, created: now, ..Default::default() },
    };
    let timeout_m = timeout_m.filter(|m| *m > 0);
    let kind = if debate { "debate".to_string() } else { String::new() };
    let (max_agents, sources) = run.map(|(m, s)| (m.map(|m| m.clamp(1, 20)), s)).unwrap_or_else(|| (w.max_agents, w.sources.clone()));
    if w.version > 0 && w.steps == steps && w.name == name && w.note == note && w.timeout_m == timeout_m && w.kind == kind && w.rounds == rounds && w.max_agents == max_agents && w.sources == sources {
        return Ok(w);
    }
    w.max_agents = max_agents;
    w.sources = sources;
    w.kind = kind;
    w.rounds = rounds;
    w.name = name.to_string();
    w.note = note.to_string();
    w.steps = steps;
    w.timeout_m = timeout_m;
    w.version += 1;
    w.updated = now;
    w.history.push(Version { version: w.version, by: String::new(), at: now, note: String::new() });
    if let Some(c) = chat.filter(|c| !w.chats.iter().any(|x| x == c)) {
        w.chats.push(c.to_string());
    }
    write(cwd, &w)?;
    Ok(w)
}

/// A run started with changes (⚙ 調整後執行): who does each step, how many agents at once, what
/// they may read, their permission mode and accounts. For that run only, or saved to the workflow.
#[derive(Debug, Clone, Deserialize, Default)]
pub struct RunTweak {
    #[serde(default)]
    pub steps: Option<Vec<Vec<Spec>>>,
    #[serde(default)]
    pub max_agents: Option<u8>,
    #[serde(default)]
    pub sources: Option<crate::workspace::Sources>,
    #[serde(default)]
    pub mode: Option<crate::workspace::PermMode>,
    #[serde(default)]
    pub accounts: std::collections::BTreeMap<String, String>,
    /// Kept in the workflow too (a new version when its steps or limits changed).
    #[serde(default)]
    pub save: bool,
}

impl RunTweak {
    /// The workflow as this run has it (nothing saved). A step's tasks keep what they say; only
    /// who does them, and the run's own settings, change.
    pub fn apply(&self, w: &Workflow) -> Workflow {
        let mut w = w.clone();
        if let Some(steps) = &self.steps {
            w.steps = steps.clone();
        }
        if let Some(m) = self.max_agents {
            w.max_agents = Some(m.clamp(1, 20));
        }
        if let Some(s) = &self.sources {
            w.sources = s.clone();
        }
        w.mode = self.mode;
        w.accounts = self.accounts.clone();
        w
    }

    /// Kept in the workflow: its steps and limits a new version (if they changed), the agents'
    /// mode and accounts with it.
    pub fn save_to(&self, cwd: &str, w: &Workflow, chat: &str) -> Result<Workflow, String> {
        let t = self.apply(w);
        let saved = save(cwd, Some(&w.id), &w.scope, &t.name, &t.note, t.steps.clone(), t.timeout_m, Some(chat), &t.kind, t.rounds, Some((t.max_agents, t.sources.clone())))?;
        set_prefs(cwd, &saved.id, t.mode, t.accounts)
    }
}

/// How its runs' agents work (their permission mode, their accounts): kept with it, no new version.
pub fn set_prefs(cwd: &str, id: &str, mode: Option<crate::workspace::PermMode>, accounts: std::collections::BTreeMap<String, String>) -> Result<Workflow, String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    if w.mode != mode || w.accounts != accounts {
        w.mode = mode;
        w.accounts = accounts;
        w.updated = crate::workspace::now_ms();
        write(cwd, &w)?;
    }
    Ok(w)
}

/// A project's own (none for Home, whose folder's are the shared ones).
fn own(cwd: &str) -> Vec<Workflow> {
    let dir = project_dir(cwd);
    if is_home(cwd) || dir.canonicalize().ok().is_some_and(|d| shared_dir().canonicalize().ok() == Some(d)) {
        return vec![];
    }
    read_dir(&dir, "project")
}

fn list_unlocked(cwd: &str) -> Vec<Workflow> {
    let mut out = own(cwd);
    out.extend(read_dir(&shared_dir(), "shared"));
    out
}

/// An agent writes a workflow: a draft of a new one, or of the next version of one there is.
pub fn draft(cwd: &str, key: Option<&str>, name: &str, note: &str, steps: Vec<Vec<Spec>>, by: &str, why: &str, chat: &str) -> Result<Workflow, String> {
    let steps = clean(steps)?;
    let _l = lock();
    let now = crate::workspace::now_ms();
    let mut w = match key.filter(|k| !k.trim().is_empty()) {
        Some(k) => list_unlocked(cwd).into_iter().find(|w| w.id == k.trim() || w.name.eq_ignore_ascii_case(k.trim())).ok_or_else(|| crate::tr!("wf.err.gone"))?,
        None => Workflow { id: crate::model::new_id(), scope: if is_home(cwd) { "shared".into() } else { "project".into() }, created: now, ..Default::default() },
    };
    let name = if name.trim().is_empty() { w.name.clone() } else { name.trim().to_string() };
    if name.is_empty() {
        return Err(crate::tr!("wf.err.noName"));
    }
    if w.name.is_empty() {
        w.name = name.clone();
    }
    w.draft = Some(Draft { name, note: note.to_string(), steps, by: by.to_string(), why: why.to_string(), at: now, chat: chat.to_string() });
    if !chat.is_empty() && !w.chats.iter().any(|c| c == chat) {
        w.chats.push(chat.to_string());
    }
    w.updated = now;
    write(cwd, &w)?;
    Ok(w)
}

/// The human publishes a draft (as it is, or as they edited it): the next version.
pub fn publish(cwd: &str, id: &str, edited: Option<(String, String, Vec<Vec<Spec>>, Option<u32>)>, run: Option<(Option<u8>, crate::workspace::Sources)>) -> Result<Workflow, String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    let d = w.draft.take().ok_or_else(|| crate::tr!("wf.err.noDraft"))?;
    let (name, note, steps, timeout_m) = edited.unwrap_or((d.name.clone(), d.note.clone(), d.steps.clone(), w.timeout_m));
    w.timeout_m = timeout_m.filter(|m| *m > 0);
    if let Some((m, s)) = run {
        (w.max_agents, w.sources) = (m.map(|m| m.clamp(1, 20)), s);
    }
    let now = crate::workspace::now_ms();
    w.name = name.trim().to_string();
    w.note = note;
    w.steps = clean(steps)?;
    w.version += 1;
    w.updated = now;
    w.history.push(Version { version: w.version, by: d.by, at: now, note: d.why });
    write(cwd, &w)?;
    Ok(w)
}

/// Drops a draft; a workflow that was only a draft goes with it.
pub fn discard(cwd: &str, id: &str) -> Result<(), String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    if w.version == 0 {
        return std::fs::remove_file(dir_of(cwd, &w.scope).join(format!("{id}.json"))).map_err(|e| e.to_string());
    }
    w.draft = None;
    write(cwd, &w)
}

pub fn remove(cwd: &str, id: &str) -> Result<(), String> {
    let _l = lock();
    let w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    std::fs::remove_file(dir_of(cwd, &w.scope).join(format!("{id}.json"))).map_err(|e| e.to_string())
}

/// Whether a chat shows it first (it was made there, or set to run there).
pub fn pin(cwd: &str, id: &str, chat: &str, on: bool) -> Result<(), String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    w.chats.retain(|c| c != chat);
    if on {
        w.chats.push(chat.to_string());
    }
    write(cwd, &w)
}

/// Adds a trigger to a workflow, or changes one (by id): when it next fires is worked out anew.
pub fn set_trigger(cwd: &str, id: &str, mut t: Trigger) -> Result<Workflow, String> {
    t.when.check()?;
    if t.chat.is_empty() {
        return Err(crate::tr!("trig.err.chat"));
    }
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    let now = crate::workspace::now_ms();
    match w.triggers.iter_mut().find(|x| x.id == t.id && !t.id.is_empty()) {
        Some(x) => {
            t.created = x.created;
            t.fired = std::mem::take(&mut x.fired);
            t.next = t.when.next(now, t.created);
            *x = t;
        }
        None => {
            t.id = crate::model::new_id();
            t.created = now;
            t.fired.clear();
            t.next = t.when.next(now, now);
            w.triggers.push(t);
        }
    }
    write(cwd, &w)?;
    Ok(w)
}

pub fn remove_trigger(cwd: &str, id: &str, trigger: &str) -> Result<(), String> {
    let _l = lock();
    let mut w = list_unlocked(cwd).into_iter().find(|w| w.id == id).ok_or_else(|| crate::tr!("wf.err.gone"))?;
    w.triggers.retain(|t| t.id != trigger);
    write(cwd, &w)
}

/// The triggers come due by `now`, of a project's own workflows (or, `shared`, of the shared
/// ones): each with whether it was missed (due a while ago, when Recursion wasn't running). Their
/// next time is moved on. With them, the soonest any comes due next.
pub fn due(cwd: &str, shared: bool, now: u64) -> (Vec<(Workflow, Trigger, bool)>, u64) {
    let _l = lock();
    let ws = if shared { read_dir(&shared_dir(), "shared") } else { own(cwd) };
    let mut out = vec![];
    let mut soonest = u64::MAX;
    for mut w in ws {
        let mut came: Vec<(Trigger, bool)> = vec![];
        for t in w.triggers.iter_mut().filter(|t| t.on && t.next > 0 && t.next <= now) {
            let missed = now - t.next > 3 * 60_000;
            t.next = t.when.next(now, t.created);
            came.push((t.clone(), missed));
        }
        soonest = w.triggers.iter().filter(|t| t.on && t.next > 0).map(|t| t.next).fold(soonest, u64::min);
        if !came.is_empty() && write(cwd, &w).is_ok() {
            out.extend(came.into_iter().map(|(t, m)| (w.clone(), t, m)));
        }
    }
    (out, soonest)
}

/// What came of a trigger firing, kept with it.
pub fn fired(cwd: &str, id: &str, trigger: &str, f: Fired) {
    let _l = lock();
    let Some(mut w) = list_unlocked(cwd).into_iter().find(|w| w.id == id) else { return };
    let Some(t) = w.triggers.iter_mut().find(|t| t.id == trigger) else { return };
    t.fired.push(f);
    if t.fired.len() > FIRED_KEPT {
        t.fired.remove(0);
    }
    let _ = write(cwd, &w);
}

/// A trigger in words, for the human ("每週五 17:00").
pub fn when_words(w: &When) -> String {
    match w {
        When::Daily { at } => crate::tr!("trig.daily", at = at),
        When::Weekly { days, at } => {
            let names: Vec<String> = days.iter().map(|d| crate::tr!(&format!("trig.day{d}"))).collect();
            crate::tr!("trig.weekly", days = names.join("、"), at = at)
        }
        When::Hours { n } => crate::tr!("trig.every.h", n = n),
        When::Every { n, unit } => crate::tr!(match unit { Unit::S => "trig.every.s", Unit::M => "trig.every.m", Unit::H => "trig.every.h" }, n = n),
        When::Cron { expr } => format!("cron {expr}"),
    }
}

/// The commands a workflow's checks and script steps run (the human sees them when saving it).
pub fn commands(w: &Workflow) -> Vec<String> {
    let checks = w.steps.iter().flatten().flat_map(|t| &t.checks).filter_map(|c| match c { Check::Cmd { cmd, .. } => Some(cmd.clone()), _ => None });
    let scripts = w.steps.iter().flatten().filter_map(|t| match &t.script { Some(Script::Cmd { cmd }) => Some(cmd.clone()), _ => None });
    checks.chain(scripts).collect()
}

/// A branch in words, for agents.
pub fn branch_words(b: &Branch) -> String {
    let when = match &b.when {
        Cond::Failed => "it fails".to_string(),
        Cond::Empty => "it prints nothing".to_string(),
        Cond::Contains { text } => format!("what it prints has \"{text}\""),
        Cond::Outcome { name } => format!("its outcome is \"{name}\""),
        Cond::Rule { code } => format!("the rule `{}` holds", code.replace('\n', "; ")),
        Cond::Else => "nothing else holds".to_string(),
    };
    let to = match &b.to {
        Goto::Step { n } => format!("to step {}{}", n + 1, b.max.map(|m| format!(" (at most {m} times)")).unwrap_or_default()),
        Goto::Done => "the run ends, done".into(),
        Goto::Fail => "the run ends, failed".into(),
        Goto::Wait => "the human decides".into(),
    };
    format!("when {when}: {to}")
}

/// What the agents read of a workflow.
pub fn for_agent(w: &Workflow, names: &dyn Fn(&str) -> String, roles: &dyn Fn(&str) -> String) -> String {
    let steps_text = |steps: &[Vec<Spec>]| {
        steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                s.iter()
                    .enumerate()
                    .map(|(k, t)| {
                        let place = if s.len() > 1 { format!("{}.{}", i + 1, k + 1) } else { format!("{}", i + 1) };
                        let who = match &t.assign {
                            Assign::Member(m) => format!(" — by @{}", names(m)),
                            Assign::Role(r) => format!(" — by whoever holds the role {}", roles(r)),
                            Assign::Anyone => String::new(),
                            Assign::Agent(p) => format!(" — by an agent on {}", if p.is_empty() { "the usual model".to_string() } else { p.clone() }),
                        };
                        let rel = match t.rel {
                            Rel::Same => " — same one as the step before",
                            Rel::Other => " — not whoever did the step before",
                            Rel::Any => "",
                        };
                        let checks: Vec<String> = t.checks.iter().map(|c| match c { Check::Cmd { cmd, .. } => format!("`{cmd}` succeeds"), Check::File { path } => format!("`{path}` exists"), Check::Rule { code } => format!("the rule `{}` holds", code.replace('\n', "; ")), Check::Prompt { text } => format!("a judge finds: {text}") }).collect();
                        let who = match &t.script { Some(Script::Cmd { cmd }) => format!(" — a script Recursion runs: `{cmd}`"), Some(Script::Star { .. }) => " — a Starlark script Recursion runs".to_string(), Some(Script::Vote { .. }) => " — a poll Recursion holds".to_string(), None => who };
                        let rel = match (t.rel, t.rel_to) {
                            (Rel::Same, Some(n)) => format!(" — same one as step {}", n + 1),
                            (Rel::Other, Some(n)) => format!(" — not whoever did step {}", n + 1),
                            _ => rel.to_string(),
                        };
                        let mut line = format!("  {place} {}{who}{rel}{}{}{}", t.text, if t.detach { " — don't wait for it" } else { "" }, if checks.is_empty() { String::new() } else { format!(" — done when {}", checks.join(" and ")) }, if t.gate { " — the human passes it before the run goes on" } else { "" });
                        // What each step is for and how, as the one doing it will be told.
                        if !t.var.is_empty() {
                            line.push_str(&format!(" — what it prints is {{{}}}", t.var));
                        }
                        for b in &t.branches {
                            line.push_str(&format!(" — {}", branch_words(b)));
                        }
                        if !t.knowledge.is_empty() {
                            let all = crate::knowledge::items();
                            let names: Vec<String> = t.knowledge.iter().map(|id| all.iter().find(|i| &i.id == id).map(|i| i.name.clone()).unwrap_or_else(|| format!("(removed {id})"))).collect();
                            line.push_str(&format!("\n      Knowledge: {}", names.join(", ")));
                        }
                        for (label, v) in [("Goal", &t.goal), ("How", &t.how), ("References", &t.refs)] {
                            if !v.trim().is_empty() {
                                line.push_str(&format!("\n      {label}: {}", v.trim().replace('\n', "\n        ")));
                            }
                        }
                        line
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut out = format!("Workflow \"{}\" (id {}, {}{})", w.name, w.id, if w.scope == "shared" { "for every project" } else { "this project's" }, if w.version > 0 { format!(", version {}", w.version) } else { ", only a draft".into() });
    if !w.note.is_empty() {
        out.push_str(&format!("\n{}", w.note));
    }
    if w.version > 0 {
        out.push_str(&format!("\n{}", steps_text(&w.steps)));
    }
    if let Some(d) = &w.draft {
        out.push_str(&format!("\nDraft by @{} waiting for the human to publish:\n{}", d.by, steps_text(&d.steps)));
    }
    out
}

pub fn tools() -> serde_json::Value {
    let spec = serde_json::json!({
        "type": "object",
        "properties": {
            "title": { "type": "string", "description": "What to do; {卡片} stands for the title of the card a run is for" },
            "goal": { "type": "string" },
            "how": { "type": "string" },
            "references": { "type": "string" },
            "back_to": { "type": "integer", "description": "An earlier step's number this one may send the run back to (e.g. a review that fails sends it back to 1): those steps are done again" },
            "back_max": { "type": "integer", "description": "At most how many times it may send back (default 3); then the human decides" },
            "outputs": { "type": "array", "items": { "type": "string" }, "description": "Files this step makes: a name (\"report.md\") goes in its run's folder, ./path (\"./docs/changelog.md\") is the project's. Checked when it's done, handed to the steps after" },
            "knowledge": { "type": "array", "items": { "type": "string" }, "description": "Knowledge items (names or ids) whoever does it should use: this step's data sources" },
            "dont_wait": { "type": "boolean", "description": "The next step goes on without waiting for it" },
            "who": { "type": "string", "description": "\"anyone\" (default: whoever is free), a member as @alias, or a role as role:<name> (whoever holds it)" },
            "after": { "type": "string", "enum": ["any", "same", "other"], "description": "Tie to the step before: the same member goes on, or another one (a review)" },
            "human_passes": { "type": "boolean", "description": "Once done, the human looks it over and passes it (or sends it back) before the run goes on" },
            "done_when": { "type": "array", "items": { "type": "string" }, "description": "How it's checked when it's said to be done: \"cmd: <command that must succeed in the project's folder>\", \"rule: <Starlark coming to True; read(path), exists(path), lines(path), matches(re, text), json.decode(text), result>\", or \"prompt: <a criterion in words, judged apart>\". The human sees them before publishing. Files to make go in outputs" }
        },
        "required": ["title"]
    });
    serde_json::json!([
        {
            "name": "workflow_list",
            "description": "The workflows this project can run (its own and shared ones): ways of working kept to run again. Look here before laying out steps for something that has been done before.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "workflow_read",
            "description": "One workflow in full: its steps, who does each, how each is checked, and any draft.",
            "inputSchema": { "type": "object", "properties": { "workflow": { "type": "string", "description": "Its name or id" } }, "required": ["workflow"] }
        },
        {
            "name": "workflow_write",
            "description": "Write a workflow as a DRAFT the human opens, edits and publishes (only then can it run): a new one, or the next version of one (name it in `workflow`). Use it when the human asks to keep a way of working, e.g. \"save what we just did as a workflow\". Give steps in order; a step's tasks run alongside.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "workflow": { "type": "string", "description": "An existing workflow's name or id, to draft its next version; leave out for a new one" },
                    "name": { "type": "string" },
                    "note": { "type": "string", "description": "What it is for" },
                    "steps": { "type": "array", "items": { "oneOf": [spec, { "type": "array", "items": spec }] } },
                    "why": { "type": "string", "description": "What it is based on, for the human" }
                },
                "required": ["steps", "why"]
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(t: &str) -> Spec {
        Spec { text: t.into(), ..Default::default() }
    }

    #[test]
    fn a_run_started_with_changes_has_them_and_the_workflow_keeps_its_own() {
        use crate::workspace::{Assign, PermMode, Sources};
        let w = Workflow { id: "w".into(), name: "flow".into(), version: 2, steps: vec![vec![spec("a"), spec("b")], vec![spec("review")]], max_agents: Some(3), ..Default::default() };
        let mut steps = w.steps.clone();
        for t in &mut steps[0] {
            t.assign = Assign::Agent("codex:gpt-5".into());
        }
        let t = RunTweak { steps: Some(steps), max_agents: Some(0), sources: Some(Sources { any: true, chats: vec![] }), mode: Some(PermMode::Auto), accounts: Default::default(), save: false };
        let run = t.apply(&w);
        assert_eq!(run.steps[0][1].assign, Assign::Agent("codex:gpt-5".into()));
        assert_eq!(run.steps[1][0].assign, Assign::Anyone, "a step not changed stays");
        assert_eq!((run.max_agents, run.sources.any, run.mode, run.version), (Some(1), true, Some(PermMode::Auto), 2), "at least one agent; the version it is of");
        assert_eq!((w.max_agents, w.steps[0][0].assign.clone(), w.mode), (Some(3), Assign::Anyone, None), "the workflow itself is untouched");

        // Saved: a new version with the steps, the mode and accounts kept with it.
        let dir = std::env::temp_dir().join(format!("wf-tweak-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cwd = dir.to_string_lossy().to_string();
        let mine = save(&cwd, None, "project", "flow", "", w.steps.clone(), None, None, "", None, None).unwrap();
        let kept = RunTweak { save: true, accounts: [("claude".to_string(), "work".to_string())].into(), ..t }.save_to(&cwd, &mine, "chat").unwrap();
        let read = get(&cwd, &mine.id).unwrap();
        assert_eq!((kept.version, read.version), (2, 2));
        assert_eq!((read.steps[0][0].assign.clone(), read.mode, read.accounts.get("claude").map(String::as_str)), (Assign::Agent("codex:gpt-5".into()), Some(PermMode::Auto), Some("work")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sending_back_kept_before_is_a_branch_and_branches_are_checked_when_saved() {
        let mut old: Spec = serde_json::from_str(r#"{"text":"review","back_to":0,"back_max":2}"#).unwrap();
        old.migrate();
        assert_eq!(old.branches, vec![Branch { when: Cond::Outcome { name: crate::tr!("wf.backOutcome") }, to: Goto::Step { n: 0 }, max: Some(2) }]);
        assert!(!serde_json::to_string(&old).unwrap().contains("back_to"), "written as a branch from now on");
        let script = |b: Vec<Branch>| Spec { script: Some(Script::Cmd { cmd: "gh issue list".into() }), branches: b, ..spec("find") };
        assert!(clean(vec![vec![script(vec![Branch { when: Cond::Empty, to: Goto::Done, max: None }])], vec![spec("fix")]]).is_ok());
        assert!(clean(vec![vec![script(vec![Branch { when: Cond::Failed, to: Goto::Step { n: 5 }, max: None }])]]).is_err(), "no step 6");
        assert!(clean(vec![vec![script(vec![Branch { when: Cond::Outcome { name: "x".into() }, to: Goto::Done, max: None }])]]).is_err(), "a script picks no outcome");
        assert!(clean(vec![vec![Spec { branches: vec![Branch { when: Cond::Empty, to: Goto::Done, max: None }], ..spec("agent") }]]).is_err(), "an agent prints nothing to look at");
        assert!(clean(vec![vec![Spec { script: Some(Script::Cmd { cmd: " ".into() }), ..spec("empty") }]]).is_err());
        let agent = |b: Vec<Cond>| clean(vec![vec![Spec { branches: b.into_iter().map(|when| Branch { when, to: Goto::Done, max: None }).collect(), ..spec("judge") }]]);
        assert!(agent(vec![Cond::Rule { code: "True".into() }, Cond::Else]).is_ok());
        assert!(agent(vec![Cond::Outcome { name: "ok".into() }, Cond::Rule { code: "True".into() }]).is_err(), "the agent judges, or rules do: not both");
        assert!(agent(vec![Cond::Else, Cond::Else]).is_err());
        let mut v = std::collections::BTreeMap::new();
        v.insert("issue".to_string(), "12".to_string());
        assert_eq!(fill_vars("fix #{issue} ({卡片})", &v), "fix #12 ({卡片})");
    }

    #[test]
    fn saves_are_versions_drafts_wait_for_publishing() {
        let cwd = std::env::temp_dir().join(format!("recursiond-test-wfproj-{}", std::process::id()));
        let cwd = cwd.to_string_lossy().to_string();
        let w = save(&cwd, None, "project", "dev", "", vec![vec![spec("build")], vec![spec("review"), spec("notes")]], None, Some("chat1"), "", None, None).unwrap();
        assert_eq!((w.version, w.steps.len(), w.chats.clone()), (1, 2, vec!["chat1".to_string()]));
        // The same again isn't a new version.
        assert_eq!(save(&cwd, Some(&w.id), "project", "dev", "", w.steps.clone(), None, None, "", None, None).unwrap().version, 1);
        let d = draft(&cwd, Some("DEV"), "", "", vec![vec![spec("build")], vec![spec("review")]], "claude", "drop notes", "chat2").unwrap();
        assert_eq!((d.version, d.steps.len(), d.draft.as_ref().unwrap().steps.len()), (1, 2, 2), "the running version stays until published");
        let p = publish(&cwd, &w.id, None, None).unwrap();
        assert_eq!((p.version, p.steps.len(), p.draft.is_none(), p.history.last().unwrap().by.as_str()), (2, 2, true, "claude"));
        // A new one that is only a draft goes when discarded.
        let n = draft(&cwd, None, "new", "", vec![vec![spec("x")]], "claude", "", "").unwrap();
        assert_eq!(n.version, 0);
        discard(&cwd, &n.id).unwrap();
        assert!(get(&cwd, &n.id).is_none());
        // What an agent reads of it carries each step's goal and how.
        let g = save(&cwd, None, "project", "goals", "", vec![vec![Spec { goal: "find the bug".into(), how: "read the log".into(), ..spec("look") }]], None, None, "", None, None).unwrap();
        let read = for_agent(&g, &|_| "x".into(), &|_| "r".into());
        assert!(read.contains("Goal: find the bug") && read.contains("How: read the log"), "{read}");
        assert!(save(&cwd, None, "project", "  ", "", vec![vec![spec("x")]], None, None, "", None, None).is_err());
        assert!(save(&cwd, None, "project", "e", "", vec![vec![spec("  ")]], None, None, "", None, None).is_err());
        let d = save(&cwd, None, "project", "辯論", "", vec![], None, None, "debate", Some(9), None).unwrap();
        assert!(d.is_debate() && d.steps.is_empty() && d.version == 1, "a debate keeps no steps of its own");
        assert_eq!(d.debate_rounds(), DEBATE_ROUNDS_MAX);
        assert!(save(&cwd, None, "project", "n", "", vec![], None, None, "", Some(3), None).is_err(), "a normal one needs steps");
        let _ = std::fs::remove_dir_all(cwd);
    }

    #[test]
    fn when_comes_due() {
        let now = crate::workspace::now_ms();
        let day = 24 * 3_600_000;
        let n = When::Daily { at: "09:30".into() }.next(now, now);
        let (mi, h, ..) = local(n);
        assert!((mi, h) == (30, 9) && n > now && n - now <= day);
        let n = When::Weekly { days: vec![5], at: "17:00".into() }.next(now, now);
        let (mi, h, _, _, wd) = local(n);
        assert!((mi, h, wd) == (0, 17, 5) && n - now <= 7 * day);
        assert_eq!(When::Hours { n: 6 }.next(1000, 0), 6 * 3_600_000);
        assert_eq!(When::Hours { n: 6 }.next(6 * 3_600_000, 0), 12 * 3_600_000, "the time itself is past");
        assert_eq!(When::Every { n: 10, unit: Unit::S }.next(25_000, 0), 30_000);
        assert_eq!(When::Every { n: 5, unit: Unit::M }.next(1, 0), 300_000);
        assert!(When::Every { n: 0, unit: Unit::S }.check().is_err() && When::Every { n: 800, unit: Unit::H }.check().is_err());
        let n = When::Cron { expr: "*/15 * * * *".into() }.next(now, now);
        assert!(local(n).0 % 15 == 0 && n - now <= 15 * 60_000);
        let n = When::Cron { expr: "0 17 * * 1-5".into() }.next(now, now);
        let (mi, h, _, _, wd) = local(n);
        assert!((mi, h) == (0, 17) && (1..=5).contains(&wd));
        for bad in ["61 * * * *", "* * *", "* * * * 9", "a b c d e"] {
            assert!(When::Cron { expr: bad.into() }.check().is_err(), "{bad}");
        }
        assert!(When::Weekly { days: vec![], at: "09:00".into() }.check().is_err());
        assert!(When::Daily { at: "25:00".into() }.check().is_err());
    }

    #[test]
    fn a_trigger_due_fires_once_and_one_long_past_is_missed() {
        let cwd = std::env::temp_dir().join(format!("recursiond-test-trig-{}", std::process::id()));
        let cwd = cwd.to_string_lossy().to_string();
        let w = save(&cwd, None, "project", "nightly", "", vec![vec![spec("build")]], Some(30), None, "", None, None).unwrap();
        assert_eq!(w.timeout_m, Some(30));
        let w = set_trigger(&cwd, &w.id, Trigger { on: true, when: When::Hours { n: 1 }, chat: "c".into(), ..Default::default() }).unwrap();
        let t = w.triggers[0].clone();
        assert!(t.next > t.created);
        assert!(due(&cwd, false, t.next - 1).0.is_empty());
        let d = due(&cwd, false, t.next + 1000).0;
        assert_eq!((d.len(), d[0].2), (1, false));
        assert!(due(&cwd, false, t.next + 1000).0.is_empty(), "moved on to the next time");
        let later = get(&cwd, &w.id).unwrap().triggers[0].next;
        let d = due(&cwd, false, later + 3_600_000 * 5 + 1).0;
        assert!(d[0].2, "due hours ago: missed");
        // Saving the steps again keeps the triggers (they aren't the version).
        let again = save(&cwd, Some(&w.id), "project", "nightly", "", vec![vec![spec("build")], vec![spec("test")]], Some(30), None, "", None, None).unwrap();
        assert_eq!((again.version, again.triggers.len()), (2, 1));
        fired(&cwd, &w.id, &t.id, Fired { at: 1, what: "ran".into(), why: String::new(), run: "r".into() });
        assert_eq!(get(&cwd, &w.id).unwrap().triggers[0].fired.len(), 1);
        remove_trigger(&cwd, &w.id, &t.id).unwrap();
        assert!(get(&cwd, &w.id).unwrap().triggers.is_empty());
        let _ = std::fs::remove_dir_all(cwd);
    }
}
