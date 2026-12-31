//! A message's Markdown as blocks to draw: read once per change of its text, drawn each frame.

use crate::look::look;
use cpui::{Color, FontWeight, Ui};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    /// Of an agent named in it.
    pub color: Option<Color>,
    /// Behind words looked for.
    pub bg: Option<Color>,
}

/// Where words looked for are in code, and the ink they are marked with.
#[derive(Debug, Clone, PartialEq)]
pub struct Lit {
    pub at: Vec<std::ops::Range<usize>>,
    pub ink: (Color, Option<Color>),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Para(Vec<Run>),
    Head(u8, Vec<Run>),
    Code { lang: String, text: String },
    /// Code with words looked for in it.
    CodeLit { lang: String, text: String, lit: Lit },
    /// A list's item: how deep, its marker ("•", "3."), its words.
    Item { depth: u8, marker: String, runs: Vec<Run> },
    Quote(Vec<Run>),
    Table(Vec<Vec<Vec<Run>>>),
    Rule,
}

/// A line right under a quote is the writer's own words, not more of the quote as Markdown has it:
/// answers are written that way (`> ↩#12 @x`, then the answer).
fn out_of_quotes(text: &str) -> String {
    let (mut out, mut quoted, mut fenced) = (String::with_capacity(text.len()), false, false);
    for line in text.split_inclusive('\n') {
        let at = line.trim_start();
        let quote = !fenced && at.starts_with('>');
        if quoted && !quote && !at.is_empty() {
            out.push('\n');
        }
        if at.starts_with("```") {
            fenced = !fenced;
        }
        quoted = quote;
        out.push_str(line);
    }
    out
}

/// An answer to several messages has the number of each on a line of its own, over its part: a link
/// to it where `there` says it can be gone to, and in any case a line apart from the words.
pub fn parts(text: &str, there: impl Fn(u64) -> bool) -> String {
    let (mut out, mut fenced) = (String::with_capacity(text.len()), false);
    for line in text.split_inclusive('\n') {
        let at = line.trim();
        if at.starts_with("```") {
            fenced = !fenced;
        }
        match at.trim_matches('*').trim_start_matches('↩').trim_start().strip_prefix('#').and_then(|n| n.parse::<u64>().ok()).filter(|_| !fenced && !line.starts_with("    ")) {
            Some(n) if there(n) => out.push_str(&format!("\n[↩ #{n}]({TO}{n})\n\n")),
            Some(n) => out.push_str(&format!("\n**#{n}**\n\n")),
            None => out.push_str(line),
        }
    }
    out
}

/// What a link to a message of the chat begins with, before its number.
pub const TO: &str = "msg:";

/// Stands where Markdown is told that a `**` holds on to the word beside it; never drawn. (Not a
/// character: no text has it.)
const HOLD: char = '\u{fdd0}';

/// Markdown takes a `**` between a punctuation mark and a word for no end or beginning of bold, as
/// in words with spaces between them it would be none. Chinese has no such spaces: in
/// `**哪裡：**兩邊` and `改成**「幣別」**` it is one, and the stars would show.
fn bold_by_words(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let (mut before, mut at) = (' ', 0);
    while let Some(c) = text[at..].chars().next() {
        let n = if c == '*' || c == '~' { text[at..].bytes().take_while(|b| *b == c as u8).count() } else { 0 };
        if n < 2 || before == '\\' {
            // (Of an escaped run only the first is, but what is left of it isn't meant either.)
            let end = at + n.max(c.len_utf8());
            out.push_str(&text[at..end]);
            (before, at) = (c, end);
            continue;
        }
        let after = text[at + n..].chars().next().unwrap_or(' ');
        let mark = |c: char| !c.is_alphanumeric() && !c.is_whitespace();
        let ends = mark(before) && !"「『（《〈【〔“‘([{|<".contains(before) && after.is_alphanumeric();
        // `2**-1` is no bold: only beside what isn't ASCII.
        let begins = before.is_alphanumeric() && mark(after) && !"，。、；：！？」』）》〉】〕”’…,.;:!?)]}|>%*~".contains(after) && !(before.is_ascii() && after.is_ascii());
        if ends {
            out.push(HOLD);
        }
        out.push_str(&text[at..at + n]);
        if begins {
            out.push(HOLD);
        }
        (before, at) = (c, at + n);
    }
    out
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = read(&bold_by_words(&out_of_quotes(text)));
    let clean = |t: &mut String| {
        if t.contains(HOLD) {
            t.retain(|c| c != HOLD);
        }
    };
    let words = |runs: &mut Vec<Run>| {
        for r in runs.iter_mut() {
            clean(&mut r.text);
            r.link.as_mut().map(clean);
        }
        runs.retain(|r| !r.text.is_empty());
    };
    for b in &mut blocks {
        match b {
            Block::Para(r) | Block::Head(_, r) | Block::Item { runs: r, .. } | Block::Quote(r) => words(r),
            Block::Table(rows) => rows.iter_mut().flatten().for_each(words),
            Block::Code { lang, text } | Block::CodeLit { lang, text, .. } => {
                clean(lang);
                clean(text);
            }
            Block::Rule => {}
        }
    }
    blocks
}

fn read(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut runs: Vec<Run> = Vec::new();
    let mut now = Run::default();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut marker: Option<String> = None;
    let mut quote = 0;
    let mut code: Option<(String, String)> = None;
    let mut table: Vec<Vec<Vec<Run>>> = Vec::new();
    let mut in_table = false;
    // The words gathered so far, as the block they stand in.
    fn close(out: &mut Vec<Block>, runs: &mut Vec<Run>, lists: &[Option<u64>], marker: &mut Option<String>, quote: usize) {
        if runs.is_empty() {
            return;
        }
        let runs = std::mem::take(runs);
        out.push(if !lists.is_empty() {
            Block::Item { depth: lists.len() as u8 - 1, marker: marker.take().unwrap_or_default(), runs }
        } else if quote > 0 {
            Block::Quote(runs)
        } else {
            Block::Para(runs)
        });
    }
    for e in Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS) {
        match e {
            Event::Start(Tag::Strong) => now.bold = true,
            Event::End(TagEnd::Strong) => now.bold = false,
            Event::Start(Tag::Emphasis) => now.italic = true,
            Event::End(TagEnd::Emphasis) => now.italic = false,
            Event::Start(Tag::Strikethrough) => now.strike = true,
            Event::End(TagEnd::Strikethrough) => now.strike = false,
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => now.link = Some(dest_url.to_string()),
            Event::End(TagEnd::Link | TagEnd::Image) => now.link = None,
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => {
                close(&mut out, &mut runs, &lists, &mut marker, quote);
                quote -= 1;
            }
            Event::Start(Tag::List(n)) => {
                close(&mut out, &mut runs, &lists, &mut marker, quote);
                lists.push(n);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                marker = Some(match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".into(),
                })
            }
            Event::TaskListMarker(done) => marker = Some(if done { "☑" } else { "☐" }.into()),
            Event::End(TagEnd::Paragraph | TagEnd::Item) => close(&mut out, &mut runs, &lists, &mut marker, quote),
            Event::End(TagEnd::Heading(level)) => {
                let level = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    _ => 3,
                };
                out.push(Block::Head(level, std::mem::take(&mut runs)));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                close(&mut out, &mut runs, &lists, &mut marker, quote);
                let lang = if let CodeBlockKind::Fenced(l) = kind { l.to_string() } else { String::new() };
                code = Some((lang, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((lang, text)) = code.take() {
                    out.push(Block::Code { lang, text: text.trim_end_matches('\n').into() });
                }
            }
            Event::Start(Tag::Table(_)) => in_table = true,
            Event::End(TagEnd::Table) => {
                in_table = false;
                out.push(Block::Table(std::mem::take(&mut table)));
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => table.push(Vec::new()),
            Event::End(TagEnd::TableCell) if in_table => {
                if let Some(row) = table.last_mut() {
                    row.push(std::mem::take(&mut runs));
                }
            }
            Event::Rule => out.push(Block::Rule),
            Event::Code(t) => runs.push(Run { text: t.to_string(), code: true, ..now.clone() }),
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => match &mut code {
                Some((_, c)) => c.push_str(&t),
                None => runs.push(Run { text: t.to_string(), ..now.clone() }),
            },
            // The chat keeps the line breaks people type.
            Event::SoftBreak | Event::HardBreak => runs.push(Run { text: "\n".into(), ..Run::default() }),
            _ => {}
        }
    }
    close(&mut out, &mut runs, &lists, &mut marker, quote);
    out
}

/// Each `@name` of these in its colour, but in code and links.
pub fn name(blocks: &mut [Block], who: &[(String, Color)]) {
    for b in blocks {
        match b {
            Block::Para(r) | Block::Head(_, r) | Block::Item { runs: r, .. } | Block::Quote(r) => named(r, who),
            Block::Table(rows) => rows.iter_mut().flatten().for_each(|r| named(r, who)),
            Block::Code { .. } | Block::CodeLit { .. } | Block::Rule => {}
        }
    }
}

fn named(runs: &mut Vec<Run>, who: &[(String, Color)]) {
    if !runs.iter().any(|r| r.text.contains('@')) {
        return;
    }
    let mut whole: Vec<Run> = Vec::new();
    for r in runs.drain(..) {
        match whole.last_mut() {
            // The parser cuts words at a `_`, which a name may have.
            Some(w) if !w.code && Run { text: String::new(), ..w.clone() } == (Run { text: String::new(), ..r.clone() }) => w.text.push_str(&r.text),
            _ => whole.push(r),
        }
    }
    for r in whole {
        if r.code || r.link.is_some() {
            runs.push(r);
            continue;
        }
        let (text, mut done) = (r.text.as_str(), 0);
        for (at, _) in text.match_indices('@') {
            // Not of an address: me@claude.
            if text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
                continue;
            }
            let rest = &text[at + 1..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || "_-".contains(c) || ('一'..='鿿').contains(&c))).unwrap_or(rest.len());
            let said = rest[..end].to_lowercase();
            let Some((_, color)) = who.iter().find(|w| w.0 == said) else { continue };
            if done < at {
                runs.push(Run { text: text[done..at].into(), ..r.clone() });
            }
            done = at + 1 + end;
            runs.push(Run { text: text[at..done].into(), bold: true, color: Some(*color), ..r.clone() });
        }
        if done < text.len() {
            runs.push(Run { text: text[done..].into(), ..r.clone() });
        }
    }
}

/// Marks the words looked for, wherever they are: behind them, and in the ink given.
pub fn mark(blocks: &mut [Block], words: &[Vec<char>], ink: (Color, Option<Color>)) {
    for b in blocks {
        match b {
            Block::Para(r) | Block::Head(_, r) | Block::Item { runs: r, .. } | Block::Quote(r) => lit(r, words, ink),
            Block::Table(rows) => rows.iter_mut().flatten().for_each(|r| lit(r, words, ink)),
            // Those of ours are cards, read from their source.
            Block::Code { lang, text } if !lang.eq_ignore_ascii_case("openui") => {
                let mut runs = vec![Run { text: text.clone(), ..Run::default() }];
                lit(&mut runs, words, ink);
                let (mut n, mut at) = (0, vec![]);
                for r in &runs {
                    if r.bg.is_some() {
                        at.push(n..n + r.text.len());
                    }
                    n += r.text.len();
                }
                if !at.is_empty() {
                    *b = Block::CodeLit { lang: std::mem::take(lang), text: std::mem::take(text), lit: Lit { at, ink } };
                }
            }
            Block::Code { .. } | Block::CodeLit { .. } | Block::Rule => {}
        }
    }
}

pub fn lit(runs: &mut Vec<Run>, words: &[Vec<char>], (bg, color): (Color, Option<Color>)) {
    for r in std::mem::take(runs) {
        match runs.last_mut() {
            Some(w) if Run { text: String::new(), ..w.clone() } == (Run { text: String::new(), ..r.clone() }) => w.text.push_str(&r.text),
            _ => runs.push(r),
        }
    }
    for r in std::mem::take(runs) {
        let low = crate::find::low(&r.text);
        let mut on = vec![false; low.len()];
        for w in words {
            crate::find::places(&low, w).for_each(|i| on[i..i + w.len()].fill(true));
        }
        if !on.contains(&true) {
            runs.push(r);
            continue;
        }
        let mut last = None;
        for (c, on) in r.text.chars().zip(on) {
            if last != Some(on) {
                let of = Run { text: String::new(), ..r.clone() };
                runs.push(if on { Run { bg: Some(bg), color: color.or(r.color), ..of } } else { of });
                last = Some(on);
            }
            runs.last_mut().unwrap().text.push(c);
        }
    }
}

/// Words with their styles; the link clicked, if one was.
fn words(ui: &mut Ui<'_>, runs: &[Run], size: f32, color: Option<Color>, bold: bool) -> Option<String> {
    let t = ui.rich_text(|t| {
        for r in runs {
            let x = match &r.link {
                Some(url) => t.link(&r.text, url.clone()),
                None if r.code => t.code(&r.text),
                None => t.text(&r.text),
            };
            let x = if r.bold || bold { x.font_weight(FontWeight::BOLD) } else { x };
            let x = if r.italic { x.italic() } else { x };
            let x = if r.strike { x.line_through() } else { x };
            let x = if let Some(c) = r.bg { x.bg(c) } else { x };
            if let Some(c) = r.color {
                x.text_color(c);
            }
        }
    });
    let t = t.selectable().w_fill();
    let t = if let Some(c) = color { t.text_color(c) } else { t };
    t.text_size(size).line_height((size * 1.6).round()).clicked_key()
}

/// About how wide a text is in one line: enough to share out a table's columns by.
fn width(runs: &[Run], size: f32) -> f32 {
    runs.iter().flat_map(|r| r.text.chars()).map(|c| match c {
        c if c as u32 >= 0x2e80 => 1.0,
        'A'..='Z' | 'm' | 'w' | '%' => 0.8,
        _ => 0.6,
    }).sum::<f32>() * size
}

/// A table's columns, as wide as what is in them, narrowed to the room there is.
fn columns(rows: &[Vec<Vec<Run>>], size: f32, room: f32) -> Vec<f32> {
    const PAD: f32 = 18.0;
    let n = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut w: Vec<f32> = (0..n).map(|x| rows.iter().filter_map(|r| r.get(x)).map(|c| width(c, size)).fold(size, f32::max) + PAD + 2.0).collect();
    // The wide ones give way first: all those over a common width are cut to it.
    let room = room.max(n as f32 * (PAD + size * 2.0));
    if w.iter().sum::<f32>() > room {
        let mut sorted = w.clone();
        sorted.sort_by(f32::total_cmp);
        let (mut left, mut most) = (room, 0.0);
        for (i, x) in sorted.iter().enumerate() {
            most = left / (n - i) as f32;
            if *x > most {
                break;
            }
            left -= x;
        }
        w.iter_mut().for_each(|x| *x = x.min(most));
    }
    w
}

/// How wide the longest line of a piece of code is, or a little more: its letters are all as wide.
fn code_width(text: &str, size: f32) -> f32 {
    let of = |c: char| match c {
        '\t' => 5.2,
        c if c as u32 >= 0x1100 => 1.25,
        _ => 0.63,
    };
    text.lines().map(|l| l.chars().map(of).sum::<f32>()).fold(0.0, f32::max) * size + 4.0
}

/// How high the lines of a piece of code are at most, before they are scrolled.
const CODE: f32 = 320.0;

/// How wide what has a table or code in it would be, with all the room there is; none without either.
/// Beside words it takes all of it.
pub fn full_width(blocks: &[Block], size: f32) -> Option<f32> {
    let each: Vec<Option<f32>> = blocks.iter().map(|b| match b {
        Block::Table(rows) => Some(columns(rows, size - 1.0, f32::MAX).iter().sum()),
        Block::Code { text, .. } => Some((code_width(text, size - 2.0) + 28.0).max(180.0)),
        _ => None,
    }).collect();
    each.iter().any(Option::is_some).then(|| each.iter().map(|w| w.unwrap_or(f32::MAX)).fold(0.0, f32::max))
}

/// Draws the blocks, their text of `size`; the link clicked, if one was.
pub fn show(ui: &mut Ui<'_>, blocks: &[Block], size: f32) -> Option<String> {
    let mut clicked = None;
    let (th, l) = (ui.theme(), look(ui));
    let line = (size * 1.6).round();
    for (i, b) in blocks.iter().enumerate() {
        ui.key(i, |ui| match b {
            Block::Para(r) => clicked = clicked.take().or(words(ui, r, size, None, false)),
            Block::Head(level, r) => {
                let up = [5.0, 2.5, 0.5][(*level as usize - 1).min(2)];
                clicked = clicked.take().or(words(ui, r, size + up, None, true));
            }
            Block::Item { depth, marker, runs } => {
                // Cut off: one long word in it would widen the whole message.
                ui.row().w_fill().overflow_hidden().gap(8).pl(*depth as f32 * 20.0 + 4.0).items_start().children(|ui| {
                    ui.text(marker).text_size(size).text_color(l.dim).line_height(line);
                    ui.column().w_fill().children(|ui| clicked = clicked.take().or(words(ui, runs, size, None, false)));
                });
            }
            Block::Quote(r) => {
                ui.row().w_fill().gap(10).items_stretch().children(|ui| {
                    ui.column().w(2).bg(l.line_strong).rounded_full().children(|_| {});
                    ui.column().w_fill().children(|ui| clicked = clicked.take().or(words(ui, r, size - 1.0, Some(l.dim), false)));
                });
            }
            Block::Code { lang, text } | Block::CodeLit { lang, text, .. } => {
                let lit = if let Block::CodeLit { lit, .. } = b { Some(lit) } else { None };
                ui.column().w_fill().bg(l.side.mix(th.background, 0.3)).border(1, l.line).rounded_md().px(12).py(8).gap(4).children(|ui| {
                    ui.row().w_fill().items_center().children(|ui| {
                        ui.text(lang).text_size(12).text_color(l.dim);
                        ui.spacer();
                        if ui.button(tr!("複製")).ghost().small().clicked() {
                            ui.copy_text(text);
                        }
                    });
                    let inks = crate::syntax::lang(lang).map(|l| crate::syntax::whole(l, text)).unwrap_or_default();
                    // A line is never broken: what it points to in the one above would be lost.
                    let (wide, lines) = (code_width(text, size - 2.0), text.lines().count().max(1) as f32 * 20.0);
                    let (across, down) = (wide > ui.available_width(), lines > CODE);
                    // The bars have room of their own, past the last line and the longest.
                    let (right, under) = (if down { 14.0 } else { 0.0 }, if across { 14.0 } else { 0.0 });
                    ui.scroll().both_axes().scrollbar(cpui::Scrollbar::Auto).w_fill().h((lines + under).min(CODE)).children(|ui| {
                        ui.column().w(wide + right).pb(under).children(|ui| crate::syntax::show_lit(ui, text, &inks, lit, size - 2.0, false));
                    });
                });
            }
            // In a box that asks for no width: measured by its own columns, a table would never narrow again.
            Block::Table(rows) => drop(ui.row().w_fill().overflow_hidden().children(|ui| {
                let wide = columns(rows, size - 1.0, ui.available_width());
                ui.column().my(4).children(|ui| {
                    let rule = |ui: &mut Ui<'_>| ui.column().w(wide.iter().sum::<f32>()).h(1).bg(l.line).children(|_| {});
                    rule(ui);
                    for (y, row) in rows.iter().enumerate() {
                        ui.key(y, |ui| {
                            ui.row().py(5).items_start().children(|ui| {
                                for (x, cell) in row.iter().enumerate() {
                                    ui.key(x, |ui| {
                                        let color = (y == 0).then_some(l.dim);
                                        ui.column().w(wide[x]).px(9).children(|ui| clicked = clicked.take().or(words(ui, cell, size - 1.0, color, false)));
                                    });
                                }
                            });
                        });
                        rule(ui);
                    }
                });
            })),
            Block::Rule => {
                ui.separator();
            }
        });
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(r: &[Run]) -> String {
        r.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn bold_beside_a_mark_and_a_word_without_a_space() {
        let drawn = |t: &str| match &parse(t)[0] {
            Block::Para(r) => r.iter().fold(String::new(), |s, r| match (r.bold, r.strike, r.code) {
                (true, ..) => s + "<" + &r.text + ">",
                (_, true, _) => s + "~" + &r.text + "~",
                (_, _, true) => s + "`" + &r.text + "`",
                _ => s + &r.text,
            }),
            b => panic!("{b:?}"),
        };
        for (text, want) in [
            ("**問題在哪：**兩邊決定", "<問題在哪：>兩邊決定"),
            ("**影響範圍：**KYC 報表", "<影響範圍：>KYC 報表"),
            ("**A。**B：**C**，D", "<A。>B：<C>，D"),
            ("改成**「幣別」**的時區", "改成<「幣別」>的時區"),
            ("用**`x`**後", "用<x>後"),
            ("會**（一定）**錯，說：**重點**。", "會<（一定）>錯，說：<重點>。"),
            ("**完成✅**下一步", "<完成✅>下一步"),
            ("~~不要。~~改這個", "~不要。~改這個"),
            // As before.
            ("「**重點**」與 **a** b", "「<重點>」與 <a> b"),
            ("2**-1 和 3**-2", "2**-1 和 3**-2"),
            ("\\*\\*不是：\\*\\*粗", "**不是：**粗"),
            ("`a：**b` 字", "`a：**b` 字"),
        ] {
            assert_eq!(drawn(text), want, "{text}");
        }
        assert_eq!(parse("```\n甲：**乙\n```"), [Block::Code { lang: String::new(), text: "甲：**乙".into() }]);
        assert!(matches!(&parse("| a |\n|---|\n| **共：**三**「個」** |")[0], Block::Table(t) if t[1][0].iter().map(|r| (r.text.as_str(), r.bold)).filter(|r| r.1).map(|r| r.0).collect::<String>() == "共：「個」"));
    }

    #[test]
    fn a_reply_as_agents_write_them() {
        let b = parse("**好**了\n第二行\n\n## 標題\n\n1. 一\n   - 子項 `x`\n2. 二\n\n> 引用\n\n| a | b |\n|---|---|\n| 1 | **2** |\n\n```rust\nfn f() {}\n```\n");
        assert!(matches!(&b[0], Block::Para(r) if r[0].bold && plain(r) == "好了\n第二行"));
        assert!(matches!(&b[1], Block::Head(2, r) if plain(r) == "標題"));
        assert!(matches!(&b[2], Block::Item { depth: 0, marker, runs } if marker == "1." && plain(runs) == "一"));
        assert!(matches!(&b[3], Block::Item { depth: 1, marker, runs } if marker == "•" && runs[1].code));
        assert!(matches!(&b[4], Block::Item { depth: 0, marker, .. } if marker == "2."));
        assert!(matches!(&b[5], Block::Quote(r) if plain(r) == "引用"));
        assert!(matches!(&b[6], Block::Table(t) if t.len() == 2 && t[1][1][0].bold));
        assert_eq!(b[7], Block::Code { lang: "rust".into(), text: "fn f() {}".into() });
    }

    #[test]
    fn those_named_are_in_their_colours() {
        let red = Color::hex(0xff0000);
        let who = [("claude".to_string(), red), ("my_bot".to_string(), red)];
        let read = |t: &str| {
            let mut b = parse(t);
            name(&mut b, &who);
            let Block::Para(r) = b.remove(0) else { panic!() };
            assert_eq!(plain(&r), plain(&match parse(t).remove(0) { Block::Para(r) => r, _ => panic!() }));
            r.into_iter().filter(|r| r.color == Some(red)).map(|r| r.text).collect::<Vec<_>>()
        };
        assert_eq!(read("測試 @claude"), ["@claude"]);
        assert_eq!(read("@Claude、@my_bot 看 @nobody"), ["@Claude", "@my_bot"]);
        assert!(read("me@claude.ai `@claude` @claudette").is_empty());
    }

    #[test]
    fn an_answer_under_a_quote_is_not_part_of_it() {
        let to = |n: u64| Run { text: format!("↩ #{n}"), link: Some(format!("msg:{n}")), ..Run::default() };
        let b = parse(&parts("#12\n可以。\n\n**#13**\n不行 #12 也是\n#99\n沒了\n```\n#12\n```", |n| n < 20));
        assert_eq!(b[0], Block::Para(vec![to(12)]));
        assert!(matches!(&b[1], Block::Para(r) if plain(r) == "可以。") && b[2] == Block::Para(vec![to(13)]) && matches!(&b[3], Block::Para(r) if plain(r) == "不行 #12 也是"), "{b:?}");
        assert!(matches!(&b[4], Block::Para(r) if plain(r) == "#99" && r[0].bold && r[0].link.is_none()) && matches!(&b[6], Block::Code { text, .. } if text == "#12"), "{b:?}");
        let b = parse("> ↩#12 @codex\n> 這句\n好\n```\n> x\ny\n```");
        assert!(matches!(&b[0], Block::Quote(r) if plain(r) == "↩#12 @codex\n這句"));
        assert!(matches!(&b[1], Block::Para(r) if plain(r) == "好"));
        assert_eq!(b[2], Block::Code { lang: String::new(), text: "> x\ny".into() });
    }

    #[test]
    fn a_code_block_still_being_written_is_one_already() {
        assert_eq!(parse("```ts\nconst a"), [Block::Code { lang: "ts".into(), text: "const a".into() }]);
    }

    #[test]
    fn a_table_too_wide_takes_from_its_wide_columns() {
        let cell = |n: usize| vec![Run { text: "字".repeat(n), ..Run::default() }];
        let w = columns(&[vec![cell(3), cell(100), cell(60)]], 10.0, 400.0);
        assert_eq!(w[0], 50.0, "a narrow one as it is");
        assert!(w[1] == w[2] && (w.iter().sum::<f32>() - 400.0).abs() < 0.1);
    }
}
