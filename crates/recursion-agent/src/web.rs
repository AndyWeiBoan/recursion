//! `web_fetch`, done the way Claude Code's and Qwen Code's are: the page is not put into the
//! conversation. It is turned into text with its links kept, and a fresh call to the model, with
//! nothing but the page and the question, answers from it alone. Then every passage the answer
//! quotes is looked up in the page, and one that isn't there is marked, so the agent can't pass
//! it on as fact. The conversation gets that short answer and the address.

use rig_agent::agent::AgentBuilder;
use rig_core::providers::openai::OpenAIConfig;
use rig_core::tool::{Tool, ToolContext, ToolExecutionError};
use serde::Deserialize;
use serde_json::{json, Value};

/// The model server a fetch asks.
#[derive(Clone)]
pub struct Llm {
    pub base: String,
    pub key: String,
    pub model: String,
}

#[derive(Deserialize)]
pub struct FetchArgs {
    url: String,
    #[serde(default)]
    prompt: String,
}

pub struct WebFetch(pub Llm);

impl Tool for WebFetch {
    const NAME: &'static str = "web_fetch";
    type Args = FetchArgs;
    type Output = String;
    type Error = ToolExecutionError;
    fn description(&self) -> String {
        "Fetch a web page (http or https) and get an answer to `prompt` drawn from that page only, with the page's links. \
Say in `prompt` exactly what you need from the page (e.g. \"the three top headlines with their links\"). \
Passages in quotes are checked against the page; ones marked [NOT ON THE PAGE] must not be repeated as fact."
            .into()
    }
    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {
            "url": { "type": "string", "description": "The full URL, starting with http:// or https://" },
            "prompt": { "type": "string", "description": "What to find out from the page" } },
            "required": ["url", "prompt"] })
    }
    async fn call(&self, _: &mut ToolContext, a: FetchArgs) -> Result<String, ToolExecutionError> {
        let page = fetch_page(&a.url).await.map_err(ToolExecutionError::refused)?;
        let question = if a.prompt.trim().is_empty() { "Summarize the main content of this page." } else { a.prompt.trim() };
        let answer = extract(&self.0, &a.url, &page, question).await.map_err(ToolExecutionError::refused)?;
        let (answer, missing) = check_quotes(&answer, &page);
        let note = if missing > 0 { format!("\n\nNote: {missing} quoted passage(s) were not found on the page; do not repeat them as fact.") } else { String::new() };
        Ok(format!("Source: {}\n\n{answer}{note}", a.url))
    }
}

const FETCH_MAX_BYTES: usize = 5 * 1024 * 1024;
/// About what a page may take of the extracting call's context.
const PAGE_MAX_CHARS: usize = 60_000;

/// The page as text, links inline as `[text](url)`, cut to [`PAGE_MAX_CHARS`].
pub async fn fetch_page(url: &str) -> Result<String, String> {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err("only http and https addresses".into());
    }
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).user_agent("Mozilla/5.0 (recursion-agent)").build().map_err(|e| e.to_string())?;
    let mut res = client.get(url).send().await.map_err(|e| e.to_string())?;
    let status = res.status();
    // Links resolve against where the page ended up, after redirects.
    let at = res.url().clone();
    let html = res.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|t| t.contains("html"));
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|e| e.to_string())? {
        body.extend_from_slice(&chunk);
        if body.len() > FETCH_MAX_BYTES {
            break;
        }
    }
    if !status.is_success() {
        return Err(format!("HTTP {status}"));
    }
    let text = if html { page_text(&body, Some(at))? } else { String::from_utf8_lossy(&body).into_owned() };
    let mut out: String = text.chars().take(PAGE_MAX_CHARS).collect();
    if out.len() < text.len() {
        out.push_str("\n… (the rest of the page was cut)");
    }
    Ok(out)
}

/// HTML as text, one line a paragraph (no wrapping, so a quote is never split), links inline
/// and whole (resolved against `base`, the page's address).
pub fn page_text(html: &[u8], base: Option<reqwest::Url>) -> Result<String, String> {
    let text = html2text::from_read(html, 100_000).map_err(|e| e.to_string())?;
    Ok(inline_links(&text, base.as_ref()))
}

/// html2text writes links as `[text][3]` with `[3]: url` lines at the end: put each url in place.
fn inline_links(text: &str, base: Option<&reqwest::Url>) -> String {
    let mut urls = std::collections::HashMap::new();
    let mut body = vec![];
    for line in text.lines() {
        let foot = line.strip_prefix('[').and_then(|r| r.split_once("]: ")).filter(|(n, u)| n.chars().all(|c| c.is_ascii_digit()) && !u.contains(' '));
        match foot {
            Some((n, u)) => {
                let whole = base.and_then(|b| b.join(u).ok()).map(|x| x.to_string()).unwrap_or_else(|| u.to_string());
                urls.insert(n.to_string(), whole);
            }
            None => body.push(line),
        }
    }
    let mut out = String::with_capacity(text.len());
    for line in body {
        let mut rest = line;
        while let Some(i) = rest.find("][") {
            let after = &rest[i + 2..];
            let Some(j) = after.find(']') else { break };
            let n = &after[..j];
            out.push_str(&rest[..i]);
            match urls.get(n).filter(|_| n.chars().all(|c| c.is_ascii_digit())) {
                Some(u) => out.push_str(&format!("]({u})")),
                None => out.push_str(&rest[i..i + 2 + j + 1]),
            }
            rest = &after[j + 1..];
        }
        out.push_str(rest);
        out.push('\n');
    }
    out
}

/// The question answered from the page alone, in a call of its own: no chat, no tools.
async fn extract(llm: &Llm, url: &str, page: &str, question: &str) -> Result<String, String> {
    let client = OpenAIConfig::new(if llm.key.is_empty() { "none".to_string() } else { llm.key.clone() }).with_base_url(llm.base.clone()).client();
    let agent = AgentBuilder::new(client.chat(llm.model.clone())).build();
    let prompt = format!(
        "Web page content from {url}:\n---\n{page}\n---\n\n{question}\n\n\
Answer based only on the content above.\n\
- Use only what the page says. Do not add background, commentary, opinions, names, dates or numbers that are not on the page.\n\
- If the page does not answer something, write: The page does not say.\n\
- Copy headlines and key sentences exactly, inside double quotes \"like this\".\n\
- For each item, give its link from the page as [title](url) when it has one.\n\
- Be concise, and write in the language of the page."
    );
    agent.prompt(prompt).await.map(|r| r.output()).map_err(|e| e.to_string())
}

/// Marks each quoted passage of `answer` that is not in `page` (spacing aside); returns how many.
pub fn check_quotes(answer: &str, page: &str) -> (String, usize) {
    let flat = |s: &str| s.split_whitespace().collect::<String>();
    let page = flat(page);
    let mut out = String::with_capacity(answer.len() + 64);
    let mut missing = 0;
    let mut rest = answer;
    loop {
        let next = ['"', '“', '「'].iter().filter_map(|&o| rest.find(o).map(|i| (i, o))).min();
        let Some((i, open)) = next else { break };
        let close = match open {
            '“' => '”',
            '「' => '」',
            _ => '"',
        };
        let start = i + open.len_utf8();
        let Some(len) = rest[start..].find(close) else { break };
        let quote = &rest[start..start + len];
        let end = start + len + close.len_utf8();
        out.push_str(&rest[..end]);
        if quote.chars().count() >= 4 && !quote.contains('\n') && !page.contains(&flat(quote)) {
            out.push_str(" [NOT ON THE PAGE]");
            missing += 1;
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    (out, missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_keeps_its_links_in_place() {
        let html = br#"<html><body><h1>News</h1><ul><li><a href="https://x.tw/a">Stocks fall 2077 points</a></li><li><a href="/b">Card fee is fake news</a></li></ul><p>Plain text.</p></body></html>"#;
        let t = page_text(html, reqwest::Url::parse("https://x.tw/list/n.aspx").ok()).unwrap();
        assert!(t.contains("[Stocks fall 2077 points](https://x.tw/a)"), "{t}");
        assert!(t.contains("[Card fee is fake news](https://x.tw/b)"), "{t}");
        assert!(!t.lines().any(|l| l.starts_with("[1]: ")), "{t}");
    }

    #[test]
    fn quotes_not_on_the_page_are_marked() {
        let page = "台積電跌120元 台股重挫2077點\n接見捷克國會議員 總統盼深化合作";
        let answer = "1. 「台積電跌120元 台股重挫2077點」\n2. 在野質疑有「綠色恐怖之虞」\n3. \"接見捷克國會議員\" 與 “總統盼深化合作”";
        let (out, missing) = check_quotes(answer, page);
        assert_eq!(missing, 1);
        assert!(out.contains("「綠色恐怖之虞」 [NOT ON THE PAGE]"));
        assert!(!out.contains("2077點」 [NOT"));
        assert!(out.contains("“總統盼深化合作”\n") || out.ends_with("“總統盼深化合作”"));
    }

    #[test]
    fn short_quotes_and_spacing_do_not_count() {
        let (out, missing) = check_quotes("it said \"ok\" and \"Stocks   fall\"", "Stocks fall today");
        assert_eq!((out.as_str(), missing), ("it said \"ok\" and \"Stocks   fall\"", 0));
    }
}

