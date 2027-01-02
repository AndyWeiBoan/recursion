//! A plan's task that stands still until the human says something (the daemon's agents/auto.rs,
//! agents/project.rs): what it waits for, and its answers, under the task and over the chat's box.

use crate::icons;
use crate::look::Look;
use crate::model::{Chat, Plan, Task};
use crate::view::Act;
use cpui::Ui;
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Why {
    /// Asked with choices.
    Asked,
    /// Done, to be looked over before the plan goes on.
    Gate,
    Waiting,
    /// Its agent asked something in the chat: answered there, it goes on by itself.
    There,
    Failed,
}

/// Whether what its agent asked for (to run something, to change Knowledge) is still to be answered.
/// One that went with its agent isn't: the task is handed out again like any other.
fn asked_there(chat: &Chat, t: &Task) -> bool {
    let of = |kind: &str| chat.messages.iter().rev().filter(move |m| m.kind == kind && m.from == t.worker).any(|m| m.state == "pending" || m.change.as_ref().is_some_and(|c| c.state == "pending"));
    match t.log.last().map(|e| e.what.as_str()) {
        Some("permission") => of("permission") || chat.members.iter().any(|m| m.id == t.worker && m.status == "waiting_permission"),
        Some("proposal") => of("knowledge"),
        _ => false,
    }
}

fn why(t: &Task) -> Option<Why> {
    if t.archived || t.state == "done" {
        return None;
    }
    if t.ask.as_ref().is_some_and(|a| a.answer.is_none() && !a.options.is_empty()) {
        return Some(Why::Asked);
    }
    match t.state.as_str() {
        "waiting" if t.log.last().is_some_and(|e| e.what == "gate") => Some(Why::Gate),
        "waiting" => Some(Why::Waiting),
        "failed" if t.ignored.is_none() => Some(Why::Failed),
        _ => None,
    }
}

/// How many of a plan's tasks wait for the human.
pub fn count(p: &Plan) -> usize {
    p.items.iter().filter(|t| why(t).is_some()).count()
}

/// Over the box: those of plans that run by themselves, which go no further without the human.
/// One of a plan nobody runs (an old one left as it was) is said in the plan only.
pub fn over_box(ui: &mut Ui<'_>, acts: &mut Vec<Act>, l: Look, panel: &str, chat: &Chat, back: &mut Option<(String, String)>) {
    let all: Vec<(&Plan, &Task)> = chat.plans.iter().filter(|p| p.auto.is_some()).flat_map(|p| p.items.iter().map(move |t| (p, t))).filter(|(_, t)| why(t).is_some()).collect();
    if all.is_empty() {
        return;
    }
    ui.scroll().w_fill().max_h(220).rounded(12).border(1, l.warn.alpha(0.5)).bg(l.raised).px(12).py(10).gap(12).children(|ui| {
        for (p, t) in all {
            ui.key(&t.id, |ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    ui.row().w_fill().gap(6).items_center().children(|ui| {
                        ui.icon(icons::TODO_LIST).size(13).text_color(l.warn);
                        ui.text(&p.name).text_size(12).text_color(l.dim).truncate();
                        ui.text(format_args!("{} {}", t.num, t.text)).text_size(13).font_semibold().truncate();
                    });
                    answers(ui, acts, l, panel, chat, p, t, back);
                });
            });
        }
    });
}

/// What `t` waits for, and the answers to it. `back`: the task being sent back, and with what words.
pub fn answers(ui: &mut Ui<'_>, acts: &mut Vec<Act>, l: Look, panel: &str, chat: &Chat, p: &Plan, t: &Task, back: &mut Option<(String, String)>) {
    let Some(mut why) = why(t) else { return };
    if why == Why::Waiting && asked_there(chat, t) {
        why = Why::There;
    }
    let to = |what: &str| json!({ "t": what, "panel": panel, "list": p.id, "id": t.id });
    let runs = p.auto.is_some();
    let ask = t.ask.as_ref().filter(|_| why == Why::Asked);
    let said = match (ask, why) {
        (Some(a), _) if a.why.is_empty() => a.q.clone(),
        (Some(a), _) => format!("{}\n{}", a.q, a.why),
        (_, Why::Failed) if t.error.is_empty() => tr!("這個任務失敗了").into(),
        (_, Why::Failed) => tr!("失敗了：{}", t.error),
        _ if t.wait.is_empty() => tr!("等你決定").into(),
        _ => t.wait.clone(),
    };
    ui.column().w_fill().gap(8).children(|ui| {
        ui.text(said).text_size(12.5).line_height(18).text_color(if why == Why::Failed { l.err } else { l.warn }).w_fill();
        if why == Why::There {
            ui.text(tr!("在聊天裡回覆它問的那一則，任務就會自己接下去。")).text_size(12.5).line_height(18).text_color(l.dim).w_fill();
        }
        if let Some((_, words)) = back.as_mut().filter(|b| b.0 == t.id && why == Why::Gate) {
            let (mut go, mut no) = (false, false);
            let words_in = ui.text_input(words).aria_label(tr!("要改什麼")).placeholder(tr!("要改什麼（可以不寫）")).multiline(2).max_rows(6).w_fill().autofocus().submitted();
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                no = ui.button(tr!("取消")).ghost().small().clicked();
                go = ui.button(tr!("退回")).primary().small().clicked() || words_in;
            });
            if go {
                let mut m = to("plan_gate");
                (m["pass"], m["note"]) = (json!(false), json!(words.trim()));
                acts.push(Act::Send(m));
            }
            if go || no {
                *back = None;
            }
            return;
        }
        ui.row().w_fill().gap(8).flex_wrap().items_center().children(|ui| {
            if let Some(a) = ask {
                for (i, o) in a.options.iter().enumerate() {
                    ui.key(i, |ui| {
                        let b = ui.button(o).small();
                        if (if i == a.main { b.primary() } else { b.outline() }).clicked() {
                            let mut m = to("task_answer");
                            m["choice"] = json!(i);
                            acts.push(Act::Send(m));
                        }
                    });
                }
                return;
            }
            if why == Why::Gate {
                if ui.button(tr!("通過")).primary().small().clicked() {
                    let mut m = to("plan_gate");
                    m["pass"] = json!(true);
                    acts.push(Act::Send(m));
                }
                if ui.button(tr!("退回重做")).outline().small().clicked() {
                    *back = Some((t.id.clone(), String::new()));
                }
                return;
            }
            if why == Why::Waiting && ui.button(tr!("再試一次")).primary().small().clicked() {
                acts.push(Act::Send(to("plan_task_resume")));
            }
            // Having it done again sets the plan running: not one that doesn't.
            if why == Why::Failed && runs && ui.button(tr!("重做")).primary().small().clicked() {
                acts.push(Act::Send(to("plan_task_redo")));
            }
            if ui.button(tr!("跳過")).outline().small().clicked() {
                acts.push(Act::Send(to(if why == Why::Failed && !runs { "todo_ignore" } else { "plan_task_skip" })));
            }
            if runs && ui.button(tr!("結束整個計畫")).ghost().small().clicked() {
                acts.push(Act::Sure { title: tr!("結束「{}」？", p.name), text: tr!("還沒做完的任務都會跳過，不再叫醒 agent。").into(), yes: tr!("結束").into(), then: json!({ "t": "plan_end", "panel": panel, "list": p.id }) });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(v: serde_json::Value) -> Task {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_task_stands_still_for_a_reason() {
        let w = |v| why(&task(v));
        let ask = |answer: Option<&str>| json!({ "q": "哪個？", "options": ["A", "B"], "answer": answer });
        assert_eq!(w(json!({ "state": "doing", "ask": ask(None) })), Some(Why::Asked), "also while its agent holds it");
        assert_eq!(w(json!({ "state": "doing", "ask": ask(Some("A")) })), None);
        assert_eq!(w(json!({ "state": "waiting", "log": [{ "what": "claim" }, { "what": "gate" }] })), Some(Why::Gate));
        assert_eq!(w(json!({ "state": "waiting", "log": [{ "what": "gate" }, { "what": "stall" }] })), Some(Why::Waiting));
        assert_eq!(w(json!({ "state": "failed" })), Some(Why::Failed));
        assert_eq!(w(json!({ "state": "failed", "ignored": { "by": "you" } })), None);
        assert_eq!(w(json!({ "state": "failed", "archived": true })), None);
    }

    #[test]
    fn what_stands_still_is_answered_over_the_box_and_in_its_plan() {
        use cpui_test::Role;
        let mut h = crate::view::tests::sample();
        let lists = |auto: bool| json!({ "t": "ws_todos", "panel": "p", "lists": [{ "id": "l", "num": 1, "name": "發版前檢查", "auto": auto.then(|| json!({ "paused": false })), "items": [
            { "id": "a", "num": 1, "text": "整理改動說明", "state": "waiting", "wait": "做完了，等你通過", "log": [{ "what": "gate" }] },
            { "id": "b", "num": 2, "text": "跑完整測試", "state": "failed", "error": "有兩個測試沒過" },
            { "id": "c", "num": 3, "text": "決定要不要附舊版說明", "state": "doing", "ask": { "q": "舊版說明要留著嗎？", "why": "新版已經改寫過。", "options": ["留著", "拿掉"], "main": 1 } },
            { "id": "d", "num": 4, "text": "上傳", "state": "waiting", "wait": "30 分鐘沒有動靜" }] }] });
        h.app.model.apply(lists(true));
        h.settle();
        #[cfg(target_os = "linux")]
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() { h.assert_snapshot("stuck-box"); }
        let last = |h: &cpui_test::Harness<crate::view::Window>| h.app.sent.borrow().last().cloned().unwrap();
        h.click(Role::Button, "通過");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "plan_gate", "panel": "p", "list": "l", "id": "a", "pass": true }));
        h.click(Role::Button, "退回重做");
        h.settle();
        h.type_text("寫短一點");
        h.click(Role::Button, "退回");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "plan_gate", "panel": "p", "list": "l", "id": "a", "pass": false, "note": "寫短一點" }));
        h.click(Role::Button, "重做");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "plan_task_redo", "panel": "p", "list": "l", "id": "b" }));
        // The third is under the edge of a box no taller than it may be.
        let mut asked = lists(true);
        let c = asked["lists"][0]["items"][2].take();
        asked["lists"][0]["items"] = json!([c]);
        h.app.model.apply(asked);
        h.settle();
        h.click(Role::Button, "拿掉");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "task_answer", "panel": "p", "list": "l", "id": "c", "choice": 1 }));
        // What its agent asked in the chat is answered there, not by handing the task out again.
        let member = h.app.model.chats["p"].members[0].id.clone();
        let mut asked = lists(true);
        asked["lists"][0]["items"] = json!([{ "id": "e", "num": 5, "text": "刪舊檔", "state": "waiting", "wait": "等你核准", "worker": member, "log": [{ "what": "permission" }] }]);
        h.app.model.apply(asked);
        h.settle();
        assert!(h.find(Role::Button, "再試一次").is_some(), "the request went with its agent");
        h.app.model.chats.get_mut("p").unwrap().members[0].status = "waiting_permission".into();
        h.settle();
        assert!(h.find(Role::Button, "再試一次").is_none() && h.find(Role::Button, "跳過").is_some());
        // Only failed and let go: nothing left to run.
        let mut gone = lists(false);
        gone["lists"][0]["items"] = json!([{ "id": "b", "num": 1, "text": "x", "state": "failed", "ignored": { "by": "you" } }, { "id": "c", "num": 2, "text": "y", "state": "done" }]);
        h.app.model.apply(gone);
        assert_eq!(h.app.model.chats["p"].plans[0].stands(), "1/2 · 跳過 1");
        h.app.materials = Some(crate::materials::Tab::Tasks);
        h.settle();
        h.click(Role::Label, "發版前檢查");
        h.settle();
        assert!(h.find(Role::Button, "自動執行").is_none());
        h.app.materials = None;
        h.app.mat = Default::default();
        // Of a plan nobody runs it is said in the plan only, without having it done again by itself.
        h.app.model.apply(lists(false));
        h.settle();
        assert!(h.find(Role::Button, "通過").is_none());
        h.app.materials = Some(crate::materials::Tab::Tasks);
        h.settle();
        h.click(Role::Label, "發版前檢查");
        h.settle();
        assert!(h.find(Role::Button, "通過").is_some() && h.find(Role::Button, "重做").is_none());
        #[cfg(target_os = "linux")]
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() { h.assert_snapshot("stuck-plan"); }
    }

    #[test]
    fn a_missing_cli_is_installed_and_a_model_server_added_in_the_settings() {
        use cpui::Shortcut;
        use cpui_test::Role;
        let mut h = crate::view::tests::sample();
        h.app.model.apply(json!({ "t": "accounts", "accounts": [{ "id": "x", "kind": "claude", "name": "工作", "logged_in": true }, { "id": "s", "kind": "acp", "name": "Ollama", "url": "http://localhost:11434/v1", "error": "connection refused" }] }));
        h.app.model.apply(json!({ "t": "cli_status", "claude": { "version": "2.1.0" }, "codex": null }));
        h.shortcut(Shortcut::command(','));
        h.settle();
        h.app.page("帳號");
        h.settle();
        #[cfg(target_os = "linux")]
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() { h.assert_snapshot("accounts-missing"); }
        let last = |h: &cpui_test::Harness<crate::view::Window>| h.app.sent.borrow().last().cloned().unwrap();
        h.click(Role::Button, "安裝");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "cli_install", "kind": "codex" }));
        h.click(Role::Button, "新增模型伺服器");
        h.settle();
        h.type_text("LM Studio");
        h.click(Role::Button, "測試連線");
        h.settle();
        let asked = last(&h);
        assert_eq!((asked["t"].as_str(), asked["url"].as_str()), (Some("server_test"), Some("http://localhost:11434/v1")));
        h.app.away = Some("x".into());
        h.settle();
        let n = h.app.sent.borrow().len();
        h.click(Role::Button, "儲存");
        h.settle();
        assert_eq!(h.app.sent.borrow().len(), n, "not while the line is down");
        h.app.away = None;
        h.app.model.apply(json!({ "t": "server_test", "rid": asked["rid"], "ok": true, "models": [{ "id": "a" }] }));
        h.settle();
        #[cfg(target_os = "linux")]
        if std::env::var("CPUI_UPDATE_SNAPSHOTS").is_ok() { h.assert_snapshot("server-form"); }
        h.click(Role::Button, "儲存");
        h.settle();
        assert_eq!(last(&h), json!({ "t": "server_save", "account": null, "name": "LM Studio", "url": "http://localhost:11434/v1", "key": null, "rid": last(&h)["rid"] }));
        let rid = last(&h)["rid"].clone();
        h.app.model.apply(json!({ "t": "server_saved", "account": "m", "rid": "another" }));
        h.settle();
        assert!(h.app.server.is_some());
        h.app.model.apply(json!({ "t": "server_saved", "account": "n", "rid": rid }));
        h.settle();
        assert!(h.app.server.is_none());
    }
}
