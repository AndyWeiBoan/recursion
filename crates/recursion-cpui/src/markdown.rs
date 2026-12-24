//! A message's Markdown as blocks to draw: read once per change of its text, drawn each frame.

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
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Para(Vec<Run>),
    Head(u8, Vec<Run>),
    Code { lang: String, text: String },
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

pub fn parse(text: &str) -> Vec<Block> {
    let text = &out_of_quotes(text);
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

/// Words with their styles; the link clicked, if one was.
fn words(ui: &mut Ui<'_>, runs: &[Run], size: Option<f32>, color: Option<Color>, bold: bool) -> Option<String> {
    let t = ui.rich_text(|t| {
        for r in runs {
            let x = match &r.link {
                Some(url) => t.link(&r.text, url.clone()),
                None if r.code => t.code(&r.text),
                None => t.text(&r.text),
            };
            let x = if r.bold || bold { x.font_weight(FontWeight::BOLD) } else { x };
            let x = if r.italic { x.italic() } else { x };
            if r.strike {
                x.line_through();
            }
        }
    });
    let t = t.selectable().w_fill();
    let t = if let Some(c) = color { t.text_color(c) } else { t };
    let t = if let Some(s) = size { t.text_size(s).line_height(s * 1.5) } else { t.line_height(22) };
    t.clicked_key()
}

/// Draws the blocks; the link clicked, if one was.
pub fn show(ui: &mut Ui<'_>, blocks: &[Block]) -> Option<String> {
    let mut clicked = None;
    let th = ui.theme();
    for (i, b) in blocks.iter().enumerate() {
        ui.key(i, |ui| match b {
            Block::Para(r) => clicked = clicked.take().or(words(ui, r, None, None, false)),
            Block::Head(level, r) => {
                let size = [20.0, 17.0, 15.0][(*level as usize - 1).min(2)];
                clicked = clicked.take().or(words(ui, r, Some(size), None, true));
            }
            Block::Item { depth, marker, runs } => {
                ui.row().w_fill().gap(8).pl(*depth as f32 * 20.0 + 4.0).items_start().children(|ui| {
                    ui.text(marker).muted().line_height(22);
                    ui.column().w_fill().children(|ui| clicked = clicked.take().or(words(ui, runs, None, None, false)));
                });
            }
            Block::Quote(r) => {
                ui.row().w_fill().gap(10).items_stretch().children(|ui| {
                    ui.column().w(3).bg(th.border_strong).rounded_full().children(|_| {});
                    ui.column().w_fill().children(|ui| clicked = clicked.take().or(words(ui, r, None, Some(th.muted_foreground), false)));
                });
            }
            Block::Code { lang, text } => {
                ui.column().w_fill().bg_muted().rounded_md().px(12).py(8).gap(4).children(|ui| {
                    ui.row().w_fill().items_center().children(|ui| {
                        ui.text(lang).text_sm().muted();
                        ui.spacer();
                        if ui.button("複製").ghost().small().clicked() {
                            ui.copy_text(text);
                        }
                    });
                    ui.text(text).mono().selectable().line_height(20);
                });
            }
            Block::Table(rows) => {
                ui.column().w_fill().bordered().rounded_md().children(|ui| {
                    for (y, row) in rows.iter().enumerate() {
                        if y > 0 {
                            ui.separator();
                        }
                        ui.key(y, |ui| {
                            ui.row().w_fill().px(12).py(6).gap(16).items_start().when(y == 0, |r| r.bg_muted()).children(|ui| {
                                for (x, cell) in row.iter().enumerate() {
                                    ui.key(x, |ui| {
                                        ui.column().w_fill().children(|ui| clicked = clicked.take().or(words(ui, cell, None, None, y == 0)));
                                    });
                                }
                            });
                        });
                    }
                });
            }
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
    fn an_answer_under_a_quote_is_not_part_of_it() {
        let b = parse("> ↩#12 @codex\n> 這句\n好\n```\n> x\ny\n```");
        assert!(matches!(&b[0], Block::Quote(r) if plain(r) == "↩#12 @codex\n這句"));
        assert!(matches!(&b[1], Block::Para(r) if plain(r) == "好"));
        assert_eq!(b[2], Block::Code { lang: String::new(), text: "> x\ny".into() });
    }

    #[test]
    fn a_code_block_still_being_written_is_one_already() {
        assert_eq!(parse("```ts\nconst a"), [Block::Code { lang: "ts".into(), text: "const a".into() }]);
    }
}
