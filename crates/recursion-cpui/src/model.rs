//! What the window knows: the projects and their chats, and each chat opened, as the daemon says
//! (the messages of ui/src/client.ts, only those a chat needs).

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Msg {
    pub id: String,
    pub seq: u64,
    pub ts: u64,
    /// "you", "system", or a member's id.
    pub from: String,
    pub streaming: bool,
    /// The first of an agent's turn.
    pub turn: bool,
    pub kind: String,
    pub text: String,
    pub title: String,
    /// A tool's.
    pub name: String,
    pub summary: String,
    pub detail: String,
    pub result: Option<String>,
    pub is_error: bool,
    pub ended: Option<u64>,
    pub files: Vec<String>,
    /// Said while doing a run's step: kept out of the chat.
    pub run: Option<Value>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Member {
    pub id: String,
    pub alias: String,
    pub kind: String,
    pub status: String,
}

#[derive(Debug, Clone, Default)]
pub struct Chat {
    pub messages: Vec<Msg>,
    pub members: Vec<Member>,
    /// Agents that left, by id: their messages keep their names.
    pub former: HashMap<String, String>,
    /// How many messages are kept before the first one here.
    pub older: usize,
    pub loading_older: bool,
    /// Counts the changes, for what is worked out from it (view.rs).
    pub rev: u64,
}

impl Chat {
    pub fn name<'a>(&'a self, from: &'a str) -> &'a str {
        match from {
            "you" => "你",
            "system" => "系統",
            id => self.members.iter().find(|m| m.id == id).map(|m| m.alias.as_str()).or_else(|| self.former.get(id).map(String::as_str)).unwrap_or("agent"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub panel: String,
    pub title: String,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub chats: Vec<Entry>,
}

#[derive(Default)]
pub struct Model {
    pub projects: Vec<Project>,
    pub chats: HashMap<String, Chat>,
    pub error: Option<String>,
}

fn panels(node: &Value, out: &mut Vec<String>) {
    if let Some(p) = node["panel"].as_str() {
        out.push(p.into());
    }
    for c in node["children"].as_array().into_iter().flatten() {
        panels(c, out);
    }
}

fn read<T: for<'a> Deserialize<'a> + Default>(v: &mut Value) -> T {
    serde_json::from_value(v.take()).unwrap_or_default()
}

impl Model {
    /// Takes in one message of the daemon's.
    pub fn apply(&mut self, mut m: Value) {
        let kind = m["t"].as_str().unwrap_or_default().to_string();
        if kind == "state" {
            let state = if m["state"].is_object() { m["state"].take() } else { m };
            return self.state(&state);
        }
        if kind == "error" {
            self.error = Some(m["message"].as_str().or(m["error"].as_str()).unwrap_or("?").into());
            return;
        }
        let Some(panel) = m["panel"].as_str().map(str::to_string) else { return };
        if kind == "ws_state" {
            return self.open(panel, m["ws"].take());
        }
        let Some(chat) = self.chats.get_mut(&panel) else { return };
        match kind.as_str() {
            "ws_msg" => {
                let msg: Msg = read(&mut m["msg"]);
                match chat.messages.iter().rposition(|x| x.id == msg.id) {
                    Some(i) => chat.messages[i] = msg,
                    // A change to one not fetched: nothing to show.
                    None if chat.older > 0 && chat.messages.first().is_some_and(|f| msg.seq < f.seq) => return,
                    None => chat.messages.push(msg),
                }
            }
            "ws_delta" => {
                let (id, text) = (m["id"].as_str().unwrap_or_default(), m["text"].as_str().unwrap_or_default());
                let Some(x) = chat.messages.iter_mut().rev().find(|x| x.id == id) else { return };
                x.text.push_str(text);
            }
            "ws_older" => {
                let first = chat.messages.first().map_or(u64::MAX, |x| x.seq);
                let mut more: Vec<Msg> = read(&mut m["messages"]);
                more.retain(|x| x.seq < first);
                chat.messages.splice(0..0, more);
                chat.older = m["older"].as_u64().unwrap_or(0) as usize;
                chat.loading_older = false;
            }
            "ws_msg_removed" => chat.messages.retain(|x| Some(x.id.as_str()) != m["id"].as_str()),
            "ws_member" => {
                let member: Member = read(&mut m["member"]);
                match chat.members.iter_mut().find(|x| x.id == member.id) {
                    Some(x) => *x = member,
                    None => chat.members.push(member),
                }
            }
            "ws_member_removed" => {
                let id = m["member"].as_str().unwrap_or_default();
                if let Some(i) = chat.members.iter().position(|x| x.id == id) {
                    let gone = chat.members.remove(i);
                    chat.former.insert(gone.id, gone.alias);
                }
            }
            _ => return,
        }
        chat.rev += 1;
    }

    fn state(&mut self, state: &Value) {
        self.projects = state["sessions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| {
                let mut ids = Vec::new();
                s["windows"].as_array().into_iter().flatten().for_each(|w| panels(&w["root"], &mut ids));
                ids.retain(|p| state["panels"][p]["kind"] == "workspace");
                let chats = ids
                    .into_iter()
                    .enumerate()
                    .map(|(i, panel)| {
                        let title = state["panels"][&panel]["title"].as_str().filter(|t| !t.is_empty()).map(str::to_string);
                        Entry { title: title.unwrap_or_else(|| format!("群聊 {}", i + 1)), panel }
                    })
                    .collect();
                Project { id: s["id"].as_str().unwrap_or_default().into(), name: s["name"].as_str().unwrap_or_default().into(), chats }
            })
            .filter(|p: &Project| !p.chats.is_empty())
            .collect();
    }

    /// A chat as sent whole: its latest messages. Those fetched before them stay, but for any
    /// put away since.
    fn open(&mut self, panel: String, mut ws: Value) {
        let was = self.chats.remove(&panel).unwrap_or_default();
        let messages: Vec<Msg> = read(&mut ws["messages"]);
        let older = ws["older"].as_u64().unwrap_or(0) as usize;
        let first = messages.first().map_or(u64::MAX, |m| m.seq);
        let mut kept: Vec<Msg> = was.messages.into_iter().filter(|m| m.seq < first).collect();
        kept.drain(..kept.len().saturating_sub(older));
        let older = older - kept.len();
        kept.extend(messages);
        let former = ws["former"].as_object().into_iter().flatten().map(|(id, f)| (id.clone(), f["alias"].as_str().unwrap_or_default().to_string())).collect();
        self.chats.insert(panel, Chat { messages: kept, members: read(&mut ws["members"]), former, older, loading_older: false, rev: was.rev + 1 });
    }

    /// What to ask the daemon for the messages before those of a chat: nothing while it is asked.
    pub fn ask_older(&mut self, panel: &str) -> Option<Value> {
        let chat = self.chats.get_mut(panel).filter(|c| c.older > 0 && !c.loading_older)?;
        chat.loading_older = true;
        Some(json!({ "t": "ws_messages", "panel": panel, "before": chat.messages.first()?.seq, "limit": 200 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, seq: u64) -> Value {
        json!({ "id": id, "seq": seq, "from": "a", "kind": "text", "text": id })
    }
    fn seqs(m: &Model) -> Vec<u64> {
        m.chats["p"].messages.iter().map(|m| m.seq).collect()
    }

    #[test]
    fn a_reply_grows_older_ones_come_before_and_a_chat_sent_again_keeps_them() {
        let mut m = Model::default();
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("c", 3), msg("d", 4)], "older": 2, "members": [{ "id": "a", "alias": "claude" }] } }));
        m.apply(json!({ "t": "ws_delta", "panel": "p", "id": "d", "text": "!" }));
        assert_eq!(m.chats["p"].messages[1].text, "d!");
        assert_eq!(m.ask_older("p").unwrap()["before"], 3);
        assert!(m.ask_older("p").is_none(), "asked once");
        m.apply(json!({ "t": "ws_older", "panel": "p", "messages": [msg("a", 1), msg("b", 2)], "older": 0 }));
        assert_eq!(seqs(&m), [1, 2, 3, 4]);
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("d", 4), msg("e", 5)], "older": 3 } }));
        assert_eq!((seqs(&m), m.chats["p"].older), (vec![1, 2, 3, 4, 5], 0));
        // Two put away in a recap meanwhile.
        m.apply(json!({ "t": "ws_state", "panel": "p", "ws": { "messages": [msg("e", 5)], "older": 2 } }));
        assert_eq!(seqs(&m), [3, 4, 5]);
    }

    #[test]
    fn chats_are_listed_under_their_projects_in_order() {
        let mut m = Model::default();
        m.apply(json!({ "t": "state", "state": {
            "panels": { "a": { "kind": "workspace", "title": "dev" }, "b": { "kind": "terminal" }, "c": { "kind": "workspace" } },
            "sessions": [{ "id": "s", "name": "recursion", "windows": [{ "root": { "type": "split", "children": [{ "panel": "a" }, { "panel": "b" }] } }, { "root": { "panel": "c" } }] }, { "id": "t", "name": "empty", "windows": [] }]
        } }));
        assert_eq!(m.projects.len(), 1);
        assert_eq!(m.projects[0].chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["dev", "群聊 2"]);
    }
}
