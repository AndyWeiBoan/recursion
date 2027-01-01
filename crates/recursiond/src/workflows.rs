//! What a plan's task may carry besides its words: how it is told to be done, a script Recursion runs
//! itself, and where the plan goes from it. An agent's `task_add` makes branches; the rest was written by
//! workflows, which are gone: what they left in chats still reads, and can be stopped.

use serde::{Deserialize, Serialize};

/// A check of a task done. Nothing runs them now: the task waits for the human to look it over.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Check {
    Cmd { cmd: String, #[serde(default)] timeout_s: Option<u64> },
    File { path: String },
    /// A rule in Starlark on what it made.
    Rule { code: String },
    /// A criterion in words, judged by a small model apart from its agent.
    Prompt { text: String },
}

/// A script step's: a command, or Starlark. Nothing runs them now: the step waits for the human.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Script {
    Cmd { cmd: String },
    Star { code: String },
    /// A poll of these members (ids) on the options in `file` (in its run's folder, one a line):
    /// of a debate's run.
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
    /// Its agent finished it, and this Starlark came to True on what it made. Nothing
    /// judges it now: the step waits for the human.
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

/// `{name}` in a step's words or command: its run's variable, as it is now.
pub fn fill_vars(s: &str, vars: &std::collections::BTreeMap<String, String>) -> String {
    if vars.is_empty() || !s.contains('{') {
        return s.to_string();
    }
    vars.iter().fold(s.to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

pub const BACK_MAX: u32 = 3;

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
