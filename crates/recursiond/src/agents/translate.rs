// Translating a part of a message for the human (picked in the chat, like a quote): English to
// Chinese, Chinese to English, by a small model apart from the chat's agents. The translation is
// kept on the message and shown under it; agents are never given it.
use super::*;
use crate::workspace::{Bilingual, Translation};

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

    /// Takes a translation away.
    pub fn untranslate(&self, panel: &str, msg: &str, quote: &str) {
        self.update_msg(panel, msg, |m| m.translations.retain(|t| t.quote != quote.trim()));
    }

    /// Starts translating message `msg` sentence by sentence into `to` ("en" or "zh-TW"): `sentences`
    /// as the chat cut them, so each translation lands under its own. Done once per language: asked
    /// again with the same sentences, it is kept as it is (unless it had failed).
    pub fn translate_sentences(self: &Arc<Self>, panel: &str, msg: &str, to: &str, sentences: Vec<String>) -> Result<(), String> {
        let to = if to == "en" { "en" } else { "zh-TW" }.to_string();
        let src: Vec<String> = sentences.into_iter().map(|s| s.trim().chars().take(2000).collect::<String>()).filter(|s| !s.is_empty()).take(400).collect();
        if src.is_empty() {
            return Err("Nothing to translate".into());
        }
        let had = self.with_ws(panel, |ws| ws.messages.iter().find(|m| m.id == msg).map(|m| m.bilingual.iter().any(|b| b.to == to && b.src == src && b.error.is_none())));
        match had {
            None => return Err(tr!("translate.noMsg")),
            Some(true) => return Ok(()),
            Some(false) => {}
        }
        self.update_msg(panel, msg, |m| {
            m.bilingual.retain(|b| b.to != to);
            m.bilingual.push(Bilingual { to: to.clone(), src: src.clone(), dst: vec![], making: true, error: None });
        });
        let (hub, panel, msg) = (self.clone(), panel.to_string(), msg.to_string());
        tokio::spawn(async move {
            let done = hub.sentences_translated(&panel, &to, &src).await;
            hub.update_msg(&panel, &msg, |m| {
                if let Some(b) = m.bilingual.iter_mut().find(|b| b.to == to) {
                    b.making = false;
                    match done {
                        Ok(dst) => b.dst = dst,
                        Err(e) => b.error = Some(e),
                    }
                }
            });
        });
        Ok(())
    }

    /// Each sentence's translation, at its index. Those already in the language stay as they are;
    /// the rest go to the model as a JSON array, a batch at a time, and must come back as many.
    async fn sentences_translated(&self, panel: &str, to: &str, src: &[String]) -> Result<Vec<String>, String> {
        let english = to == "en";
        let mut dst: Vec<String> = src.to_vec();
        let todo: Vec<usize> = (0..src.len()).filter(|&i| needs_translating(&src[i], english)).collect();
        let lang = if english { "English" } else { "Traditional Chinese as used in Taiwan" };
        for batch in todo.chunks(60) {
            let items: Vec<&str> = batch.iter().map(|&i| src[i].as_str()).collect();
            let prompt = format!(
                "Translate each string of this JSON array into {lang}, one by one. Keep inline Markdown, code, names and numbers as they are. \
Reply with a JSON array of strings only, exactly {n} long, in the same order, nothing before or after it.\n\n{json}",
                n = items.len(),
                json = serde_json::to_string(&items).map_err(|e| e.to_string())?
            );
            let text = self.ask_translator(panel, &prompt).await?;
            let out = parse_array(&text, items.len()).ok_or_else(|| tr!("translate.empty"))?;
            for (&i, t) in batch.iter().zip(out) {
                dst[i] = t;
            }
        }
        Ok(dst)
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

/// A sentence to send: one not in the language already (no Chinese in it, for Chinese; some, for
/// English), and with letters in it at all (not a lone number or symbol).
fn needs_translating(s: &str, into_english: bool) -> bool {
    let letters = s.chars().any(|c| c.is_alphabetic());
    letters && if into_english { s.chars().any(is_han) } else { !mostly_chinese(s) }
}

fn is_han(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

/// The model's JSON array of `n` strings, wherever it put it in its reply.
fn parse_array(text: &str, n: usize) -> Option<Vec<String>> {
    let (a, b) = (text.find('[')?, text.rfind(']')?);
    let v: Vec<String> = serde_json::from_str(text.get(a..=b)?).ok()?;
    (v.len() == n).then_some(v)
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

    #[test]
    fn only_sentences_not_in_the_language_are_sent() {
        assert!(super::needs_translating("翻譯不在右鍵選單裡。", true));
        assert!(!super::needs_translating("It only supports replies.", true));
        assert!(super::needs_translating("It only supports replies.", false));
        assert!(!super::needs_translating("另外它目前只支援 agent 的回覆。", false));
        assert!(!super::needs_translating("1.2.13", false), "no letters: nothing to translate");
    }

    #[test]
    fn the_models_array_is_read_wherever_it_is_and_must_be_as_long() {
        assert_eq!(super::parse_array("Here:\n[\"a\", \"b\"]\n", 2), Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(super::parse_array("[\"a\"]", 2), None, "one short: not used");
        assert_eq!(super::parse_array("no array", 1), None);
    }
}
