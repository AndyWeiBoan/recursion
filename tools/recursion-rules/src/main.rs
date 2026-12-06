//! A step's rule: a check written in Starlark (Python-like, run here apart from recursiond,
//! nothing to install, no files written, no programs run, no network). It reads what the step
//! made through a few built-ins and comes to True (passes) or False / `fail("why")` (doesn't):
//!
//! ```python
//! joke = read("joke.md")          # a file of the run's folder; "./x" is the project's
//! len(joke) <= 300 and "?" in joke
//! ```
//!
//! Built-ins: `read(path)`, `exists(path)`, `lines(path)`, `matches(pattern, text)` (a regex),
//! `json.decode(text)`, and `result`, what its agent said came of it.
//!
//! recursiond writes `{"code", "cwd", "dir", "result"}` on stdin and reads one line back:
//! `{"outcome": "pass" | "fail" | "broken", "why"}`.
//!
//! A script step's Starlark (`"mode": "script"`, with the run's `vars`) is the same, but what its
//! last line comes to is what it printed (`output`): a string as it is, None or True nothing, False
//! a failure, anything else as JSON. `var(name)` reads a run variable; `end("why")` ends the run
//! there, done (`"outcome": "end"`).

use starlark::environment::{GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::starlark_module;
use starlark::syntax::{AstModule, Dialect};
use std::cell::RefCell;
use std::io::Read;
use std::path::{Path, PathBuf};

thread_local! {
    /// The project's folder and the run's, for the built-ins.
    static WHERE: RefCell<(PathBuf, PathBuf)> = RefCell::new(Default::default());
    /// A script's run variables, for `var`.
    static VARS: RefCell<serde_json::Map<String, serde_json::Value>> = RefCell::new(Default::default());
}

/// What `end("why")` raises, to be told from other errors.
const END: &str = "__recursion_end__:";

/// A path as rules write it: "./x" the project's, any other name in the run's folder; never above them.
fn place(path: &str) -> anyhow::Result<PathBuf> {
    if path.starts_with('/') || path.split('/').any(|p| p == "..") {
        anyhow::bail!("{path}: only names in the run's folder, or ./paths in the project");
    }
    Ok(WHERE.with(|w| {
        let (cwd, dir) = &*w.borrow();
        match path.strip_prefix("./") {
            Some(p) => cwd.join(p),
            None => dir.join(path),
        }
    }))
}

const MAX_READ: u64 = 2 * 1024 * 1024;

#[starlark_module]
fn builtins(builder: &mut GlobalsBuilder) {
    /// A file's text (2 MB at most).
    fn read(path: &str) -> anyhow::Result<String> {
        let p = place(path)?;
        let n = std::fs::metadata(&p).map_err(|e| anyhow::anyhow!("{path}: {e}"))?.len();
        if n > MAX_READ {
            anyhow::bail!("{path} is bigger than 2 MB");
        }
        std::fs::read_to_string(&p).map_err(|e| anyhow::anyhow!("{path}: {e}"))
    }
    fn exists(path: &str) -> anyhow::Result<bool> {
        Ok(place(path)?.exists())
    }
    /// A file's lines.
    fn lines(path: &str) -> anyhow::Result<Vec<String>> {
        let p = place(path)?;
        let text = std::fs::read_to_string(&p).map_err(|e| anyhow::anyhow!("{path}: {e}"))?;
        Ok(text.lines().map(str::to_string).collect())
    }
    /// Whether the regex finds anything in the text.
    fn matches(pattern: &str, text: &str) -> anyhow::Result<bool> {
        Ok(regex::Regex::new(pattern)?.is_match(text))
    }
    /// A run variable ("" if it has none by that name).
    fn var(name: &str) -> anyhow::Result<String> {
        Ok(VARS.with(|v| v.borrow().get(name).map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default()))
    }
    /// A script ends its run here, done, saying why.
    fn end(why: &str) -> anyhow::Result<starlark::values::none::NoneType> {
        anyhow::bail!("{END}{why}")
    }
}

/// How a rule came out: passed, didn't (why, in its own words), or is itself wrong (it doesn't
/// parse, names what isn't there, comes to neither True nor False): the human fixes the workflow.
#[derive(Debug, PartialEq)]
enum Outcome {
    Pass,
    Fail(String),
    Broken(String),
}

fn check(code: &str, cwd: &Path, dir: &Path, result: &str) -> Outcome {
    WHERE.with(|w| *w.borrow_mut() = (cwd.to_path_buf(), dir.to_path_buf()));
    let ast = match AstModule::parse("rule.star", code.to_string(), &Dialect::Standard) {
        Ok(a) => a,
        Err(e) => return Outcome::Broken(format!("the rule doesn't parse: {e}")),
    };
    let globals = GlobalsBuilder::extended_by(&[LibraryExtension::Json]).with(builtins).build();
    let out = Module::with_temp_heap(|module| {
        module.set("result", module.heap().alloc(result));
        let mut eval = Evaluator::new(&module);
        let v = eval.eval_module(ast, &globals).map_err(|e| e.to_string())?;
        Ok::<_, String>(v.unpack_bool())
    });
    match out {
        Ok(Some(true)) => Outcome::Pass,
        Ok(Some(false)) => Outcome::Fail("the rule came to False".into()),
        Ok(None) => Outcome::Broken("the rule's last line has to come to True or False".into()),
        // `fail("why")` is the rule saying no; any other error is the rule itself.
        Err(e) if e.contains("fail:") => Outcome::Fail(e.lines().find(|l| l.contains("fail:")).map(|l| l.trim().trim_start_matches("error:").trim().to_string()).unwrap_or(e)),
        Err(e) => Outcome::Broken(e),
    }
}

/// How a script came out: what it printed, the run's end it asked for (why), a failure, or broken.
#[derive(Debug, PartialEq)]
enum Scripted {
    Out(String),
    End(String),
    Fail(String),
    Broken(String),
}

fn script(code: &str, cwd: &Path, dir: &Path, result: &str, vars: serde_json::Map<String, serde_json::Value>) -> Scripted {
    WHERE.with(|w| *w.borrow_mut() = (cwd.to_path_buf(), dir.to_path_buf()));
    VARS.with(|v| *v.borrow_mut() = vars);
    let ast = match AstModule::parse("script.star", code.to_string(), &Dialect::Standard) {
        Ok(a) => a,
        Err(e) => return Scripted::Broken(format!("the script doesn't parse: {e}")),
    };
    let globals = GlobalsBuilder::extended_by(&[LibraryExtension::Json]).with(builtins).build();
    let out = Module::with_temp_heap(|module| {
        module.set("result", module.heap().alloc(result));
        let mut eval = Evaluator::new(&module);
        let v = eval.eval_module(ast, &globals).map_err(|e| e.to_string())?;
        Ok::<_, String>(if v.is_none() {
            Ok(String::new())
        } else if let Some(b) = v.unpack_bool() {
            if b { Ok(String::new()) } else { Err(()) }
        } else if let Some(s) = v.unpack_str() {
            Ok(s.to_string())
        } else {
            Ok(v.to_json().unwrap_or_else(|_| v.to_str()))
        })
    });
    match out {
        Ok(Ok(s)) => Scripted::Out(s),
        Ok(Err(())) => Scripted::Fail("the script came to False".into()),
        Err(e) if e.contains(END) => Scripted::End(e.split(END).nth(1).unwrap_or("").lines().next().unwrap_or("").trim().to_string()),
        Err(e) if e.contains("fail:") => Scripted::Fail(e.lines().find(|l| l.contains("fail:")).map(|l| l.trim().trim_start_matches("error:").trim().to_string()).unwrap_or(e)),
        Err(e) => Scripted::Broken(e),
    }
}

fn main() {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    let v: serde_json::Value = serde_json::from_str(&input).unwrap_or_default();
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    let (cwd, dir) = (PathBuf::from(s("cwd")), s("dir"));
    let dir = if dir.is_empty() { cwd.clone() } else { PathBuf::from(dir) };
    if s("mode") == "script" {
        let vars = v["vars"].as_object().cloned().unwrap_or_default();
        let (outcome, why, output) = match script(&s("code"), &cwd, &dir, &s("result"), vars) {
            Scripted::Out(o) => ("pass", String::new(), o),
            Scripted::End(w) => ("end", w, String::new()),
            Scripted::Fail(w) => ("fail", w, String::new()),
            Scripted::Broken(w) => ("broken", w, String::new()),
        };
        println!("{}", serde_json::json!({ "outcome": outcome, "why": why, "output": output }));
        return;
    }
    let (outcome, why) = match check(&s("code"), &cwd, &dir, &s("result")) {
        Outcome::Pass => ("pass", String::new()),
        Outcome::Fail(w) => ("fail", w),
        Outcome::Broken(w) => ("broken", w),
    };
    println!("{}", serde_json::json!({ "outcome": outcome, "why": why }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_read_what_was_made_and_come_to_true_or_false() {
        let dir = std::env::temp_dir().join(format!("recursion-rules-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("joke.md"), "Why? Because.").unwrap();
        std::fs::write(dir.join("score.json"), r#"{"score": 9}"#).unwrap();
        let run = |code: &str| check(code, &dir, &dir, "9/10, good");
        assert_eq!(run("j = read(\"joke.md\")\nlen(j) < 300 and \"?\" in j"), Outcome::Pass);
        assert_eq!(run("json.decode(read(\"score.json\"))[\"score\"] >= 8"), Outcome::Pass);
        assert_eq!(run("matches(r\"^\\d+/10\", result)"), Outcome::Pass);
        assert!(matches!(run("exists(\"nope.md\")"), Outcome::Fail(_)));
        assert!(matches!(run("fail(\"too long\")"), Outcome::Fail(w) if w.contains("too long")));
        assert!(matches!(run("len(read(\"joke.md\")) <"), Outcome::Broken(_)), "doesn't parse");
        assert!(matches!(run("nothing_here > 1"), Outcome::Broken(_)), "names what isn't there");
        assert!(matches!(run("read(\"../etc/passwd\")"), Outcome::Broken(_)));
        assert!(matches!(run("42"), Outcome::Broken(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scripts_print_what_they_come_to_read_variables_and_may_end_the_run() {
        let dir = std::env::temp_dir();
        let vars = |kv: &[(&str, &str)]| kv.iter().map(|(k, v)| (k.to_string(), serde_json::Value::String(v.to_string()))).collect();
        let run = |code: &str, v: serde_json::Map<String, serde_json::Value>| script(code, &dir, &dir, "12\n15", v);
        assert_eq!(run("result.split(\"\\n\")[0]", vars(&[])), Scripted::Out("12".into()));
        assert_eq!(run("\"bug #\" + var(\"issue\")", vars(&[("issue", "7")])), Scripted::Out("bug #7".into()));
        assert_eq!(run("None", vars(&[])), Scripted::Out(String::new()));
        assert_eq!(run("{\"vars\": {\"n\": 1}}", vars(&[])), Scripted::Out("{\"vars\":{\"n\":1}}".into()));
        assert_eq!(run("False", vars(&[])), Scripted::Fail("the script came to False".into()));
        assert_eq!(run("end(\"nothing to do\")", vars(&[])), Scripted::End("nothing to do".into()));
        assert!(matches!(run("x +", vars(&[])), Scripted::Broken(_)));
    }
}
