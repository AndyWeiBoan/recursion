// Translating a part of a message for the human (picked in the chat, like a quote): English to
// Chinese, Chinese to English, by a small model apart from the chat's agents. The translation is
// kept on the message and shown under it; agents are never given it.
use super::*;
use crate::workspace::Translation;

const TRANSLATE_MODEL: &str = "haiku";

impl Hub {
    /// Starts translating `quote` of message `msg`; it shows as being made at once, then as done.
    pub fn translate(self: &Arc<Self>, panel: &str, msg: &str, quote: &str) -> Result<(), String> {
        let quote: String = quote.trim().chars().take(4000).collect();
        if quote.is_empty() {
            return Err("Nothing to translate".into());
        }
        let had = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == msg).map(|m| m.translations.iter().any(|t| t.quote == quote && !t.failed)));
        match had {
            None => return Err(tr!("translate.noMsg")),
            Some(true) => return Ok(()),
            Some(false) => {}
        }
        self.update_msg(panel, msg, |m| {
            m.translations.retain(|t| t.quote != quote);
            m.translations.push(Translation { quote: quote.clone(), text: String::new(), failed: false });
        });
        let (hub, panel, msg) = (self.clone(), panel.to_string(), msg.to_string());
        tokio::spawn(async move {
            let done = hub.translated(&panel, &quote).await;
            hub.update_msg(&panel, &msg, |m| {
                if let Some(t) = m.translations.iter_mut().find(|t| t.quote == quote) {
                    match done {
                        Ok(text) => t.text = text,
                        Err(e) => (t.text, t.failed) = (e, true),
                    }
                }
            });
        });
        Ok(())
    }

    async fn translated(&self, panel: &str, quote: &str) -> Result<String, String> {
        let to = if mostly_chinese(quote) { "English" } else { "Traditional Chinese as used in Taiwan" };
        let prompt = format!(
            "Translate the text between the lines into {to}. Keep its formatting (Markdown, code, names, numbers as they are). \
Reply with the translation only, nothing before or after it.\n\n---\n{quote}\n---"
        );
        let text = self.ask_translator(panel, &prompt).await?;
        let text = text.trim().trim_matches('-').trim().to_string();
        if text.is_empty() {
            return Err(tr!("translate.empty"));
        }
        Ok(text)
    }
}

impl Hub {
    /// One prompt to the small translating model, on the chat's Claude agent's account, else any
    /// logged-in Claude account, else the Claude CLI's own login.
    async fn ask_translator(&self, panel: &str, prompt: &str) -> Result<String, String> {
        // On the chat's Claude agent's account, else any logged-in Claude account, else the
        // Claude CLI's own login.
        let account = self
            .with_ws(panel, |ws| ws.members.iter().find(|m| m.kind == AgentKind::Claude).map(|m| m.account.clone()))
            .flatten()
            .or_else(|| self.accounts.list().into_iter().find(|a| a.kind == AgentKind::Claude && a.logged_in).map(|a| a.id));
        let who: Member = serde_json::from_value(json!({ "id": "translator", "kind": "claude", "alias": "translator", "model": TRANSLATE_MODEL, "account": account })).map_err(|e| e.to_string())?;
        let env = self.env().await;
        let dir = std::env::temp_dir();
        let (text, _) = super::threads::claude_turn(&env, &self.accounts, &who, super::threads::Start::Fresh, &dir.to_string_lossy(), prompt, None).await?;
        Ok(text)
    }
}

/// Chinese (or Japanese kanji) characters outnumber the words in Latin letters: it goes into
/// English; anything else into Chinese. Decided here, not left to the model (which turned
/// Simplified Chinese into Traditional instead of English).
fn mostly_chinese(text: &str) -> bool {
    let han = text.chars().filter(|c| matches!(*c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)).count();
    let words = text.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty()).count();
    han > 0 && han >= words
}

#[cfg(test)]
mod tests {
    #[test]
    fn chinese_goes_into_english_and_the_rest_into_chinese() {
        assert!(super::mostly_chinese("這則一樣只有它自己在往下長。"));
        assert!(super::mostly_chinese("测试消息还在自动送进来"), "Simplified too");
        assert!(super::mostly_chinese("改 `todo_update` 的提示詞"), "Chinese with a name in it");
        assert!(!super::mostly_chinese("The test messages keep coming in."));
        assert!(!super::mostly_chinese("Run 測試 for every build of the app"), "English with a word of Chinese");
    }
}
