//! Appointing a project's agent, and taking it back (the human's side; agents/project.rs has the
//! rest). Appointed, it gets a chat of its own (or the one it had, appointed again) and every other
//! chat of the project is frozen; taken back, those chats speak again and its chat is a plain one.

use crate::agents::project::Role;
use crate::i18n::tr;
use crate::model::{PanelKind, ProjectAgent};
use crate::workspace::{now_ms, AgentKind, PermMode};
use crate::App;

impl App {
    pub async fn project_agent_set(&self, session: &str, kind: AgentKind, model: Option<String>, account: Option<String>) -> Result<(), String> {
        let (was, mode, home) = {
            let st = self.state.lock().unwrap();
            let s = st.sessions.iter().find(|s| s.id == session).ok_or_else(|| tr!("err.noSession"))?;
            if s.agent.is_some() {
                return Err(tr!("project.err.hasAgent"));
            }
            // Its chat from before, while it is still there with its agent in it.
            let was = s.agent_was.clone().filter(|a| st.panels.get(&a.chat).is_some_and(|p| p.kind == PanelKind::Workspace) && st.chats_of(session).contains(&a.chat));
            (was, s.defaults.mode, s.home)
        };
        if home {
            return Err(tr!("project.err.home"));
        }
        let was = was.filter(|a| self.hub.alias_of(&a.chat, &a.member).is_some());
        let agent = match was {
            // The one before, as asked (its model set to the one picked): its process starts again,
            // its tools the project agent's now.
            Some(a) if self.hub.reuse_as_agent(&a.chat, &a.member, kind, &model, &account) => {
                self.hub.restart_member(&a.chat, &a.member).await;
                ProjectAgent { chat: a.chat, member: a.member, since: now_ms() }
            }
            // Another kind or account: the chat stays, the one before leaves it, a new one joins.
            Some(a) => {
                let cwd = self.state.lock().unwrap().panel_cwd(&a.chat);
                self.hub.remove_agent(&a.chat, &a.member, cwd).await;
                let mode = mode.unwrap_or(PermMode::Edits);
                let member = self.hub.add_agent_as(&a.chat, kind, tr!("project.agentAlias"), model, account, mode, None).await?;
                ProjectAgent { chat: a.chat, member, since: now_ms() }
            }
            None => {
                let chat = {
                    let mut st = self.state.lock().unwrap();
                    let w = st.create_window(session, PanelKind::Workspace).map_err(|e| e.to_string())?;
                    let p = st.sessions.iter().find(|s| s.id == session).and_then(|s| s.windows.iter().find(|x| x.id == w)).map(|x| x.focus.clone()).ok_or_else(|| tr!("err.noSession"))?;
                    let _ = st.set_panel_title(&p, tr!("project.chatTitle"));
                    p
                };
                self.mark_changed();
                let mode = mode.unwrap_or(PermMode::Edits);
                let member = self.hub.add_agent_as(&chat, kind, tr!("project.agentAlias"), model, account, mode, None).await?;
                ProjectAgent { chat, member, since: now_ms() }
            }
        };
        let chats = {
            let mut st = self.state.lock().unwrap();
            let s = st.sessions.iter_mut().find(|s| s.id == session).ok_or_else(|| tr!("err.noSession"))?;
            s.agent = Some(agent.clone());
            s.agent_was = None;
            st.chats_of(session)
        };
        self.mark_changed();
        for c in chats.iter().filter(|c| **c != agent.chat) {
            self.hub.freeze(c).await;
        }
        self.hub.unfreeze(&agent.chat);
        debug_assert_eq!(self.hub.project_role(&agent.chat, &agent.member), Role::Agent);
        self.hub.project_said(&agent.chat, &agent.member);
        Ok(())
    }

    pub async fn project_agent_clear(&self, session: &str) -> Result<(), String> {
        let (agent, chats) = {
            let mut st = self.state.lock().unwrap();
            let s = st.sessions.iter_mut().find(|s| s.id == session).ok_or_else(|| tr!("err.noSession"))?;
            let a = s.agent.take().ok_or_else(|| tr!("project.err.noAgent"))?;
            s.agent_was = Some(a.clone());
            (a, st.chats_of(session))
        };
        self.mark_changed();
        self.hub.project_agent_gone(&agent.chat).await;
        // Its tools are a plain agent's again.
        self.hub.restart_member(&agent.chat, &agent.member).await;
        for c in chats.iter().filter(|c| **c != agent.chat) {
            self.hub.unfreeze(c);
        }
        self.hub.system_line(&agent.chat, tr!("project.agentTaken"));
        Ok(())
    }
}
