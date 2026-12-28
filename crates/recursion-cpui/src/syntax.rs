//! The colours of code: its words told apart well enough to be read, in the languages met most, with
//! no grammar of any. What it doesn't know stays as it is.

use cpui::{Color, Ui};
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ink {
    Key,
    Text,
    Number,
    Note,
    /// What is called.
    Call,
    Type,
    /// A field's name, a variable of a shell's.
    Field,
    Tag,
    Meta,
}

impl Ink {
    /// The colours the app has had for them (ui/src/styles.css).
    fn color(self, dark: bool) -> Color {
        let (d, l) = match self {
            Ink::Key => (0xc792ea, 0x8250df),
            Ink::Text => (0x86efac, 0x116329),
            Ink::Number => (0xffd28a, 0x953800),
            Ink::Note => (0x7d808a, 0x6e7781),
            Ink::Call => (0x93c0ff, 0x0550ae),
            Ink::Type => (0xf6c177, 0x953800),
            Ink::Field => (0x7fe8da, 0x1b7c83),
            Ink::Tag => (0xff8787, 0xcf222e),
            Ink::Meta => (0x6aa6ff, 0x0550ae),
        };
        Color::hex(if dark { d } else { l })
    }
}

/// The parts of a line that have a colour, in order.
pub type Inks = Vec<(Range<usize>, Ink)>;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Code,
    Rust,
    Python,
    Shell,
    /// `name: value`, `name = value`.
    Data,
    Css,
    Markup,
}

pub struct Lang {
    kind: Kind,
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// Those of the quotes that go on over the end of a line.
    long: &'static str,
    keys: &'static str,
    /// The case of a key doesn't matter.
    any_case: bool,
}

const C: Lang = Lang { kind: Kind::Code, line: &["//"], block: Some(("/*", "*/")), quotes: "\"'", long: "", keys: "", any_case: false };
const RUST: Lang = Lang { kind: Kind::Rust, long: "\"", keys: "as async await break const continue crate dyn else enum extern false fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait true type unsafe use where while bool char f32 f64 i8 i16 i32 i64 i128 isize str u8 u16 u32 u64 u128 usize", ..C };
const JS: Lang = Lang { quotes: "\"'`", long: "`", keys: "abstract as async await break case catch class const continue debugger declare default delete do else enum export extends false finally for from function get if implements import in instanceof interface keyof let namespace new null of private protected public readonly return satisfies set static super switch this throw true try type typeof undefined var void while yield any boolean never number string unknown", ..C };
const GO: Lang = Lang { quotes: "\"'`", long: "`", keys: "break case chan const continue default defer else fallthrough false for func go goto if import interface iota map nil package range return select struct switch true type var any bool byte error float32 float64 int int32 int64 rune string uint uint32 uint64", ..C };
/// C, C++, C#, Java, Kotlin, Swift and the like: what any of them keeps for itself.
const FAMILY: Lang = Lang { keys: "abstract as async await auto base bool boolean break byte case catch char class companion const constexpr continue data default defer delegate delete do double else enum event explicit extends extension extern false final finally float for foreach fun func get goto guard if implements import in inline int interface internal is let lock long namespace new nil null nullptr object open operator out override package params private protected protocol public readonly record ref return sealed set short signed sizeof static string struct super switch template this throw throws true try typedef typename union unsigned using val var virtual void volatile when where while yield", ..C };
const PHP: Lang = Lang { line: &["//", "#"], kind: Kind::Shell, keys: "abstract array as break case catch class const continue default do echo else elseif extends false final finally fn for foreach function global if implements include instanceof interface match namespace new null private protected public readonly require require_once return static switch throw trait true try use var while yield", ..C };
const PYTHON: Lang = Lang { kind: Kind::Python, line: &["#"], block: None, keys: "and as assert async await break case class continue def del elif else except False finally for from global if import in is lambda match None nonlocal not or pass raise return self True try while with yield", ..C };
const RUBY: Lang = Lang { kind: Kind::Shell, line: &["#"], block: None, keys: "alias and begin break case class def do else elsif end ensure false for if in module next nil not or redo rescue retry return self super then true unless until when while yield require", ..C };
const SHELL: Lang = Lang { kind: Kind::Shell, line: &["#"], block: None, long: "\"'", keys: "case do done elif else esac exit export fi for function if in local readonly return select set shift source then trap unset until while", ..C };
const SQL: Lang = Lang { line: &["--"], any_case: true, keys: "add all alter and as asc begin between by case check commit constraint create cross default delete desc distinct drop else end exists false foreign from full group having if in index inner insert into is join key left like limit not null offset on or order outer primary references returning right rollback select set table then true union unique update using values view when where with bigint boolean int integer numeric text timestamp varchar", ..C };
const JSON: Lang = Lang { kind: Kind::Data, quotes: "\"", keys: "true false null", ..C };
const YAML: Lang = Lang { kind: Kind::Data, line: &["#"], block: None, keys: "true false null yes no", ..C };
const CSS: Lang = Lang { kind: Kind::Css, line: &[], ..C };
const MARKUP: Lang = Lang { kind: Kind::Markup, line: &[], block: Some(("<!--", "-->")), ..C };

/// By what a file's name ends in, or as a block of code is told to be.
pub fn lang(name: &str) -> Option<&'static Lang> {
    let name = name.rsplit(['/', '\\']).next()?;
    let end = name.rsplit('.').next()?.split([' ', ',', '{']).next()?.to_ascii_lowercase();
    Some(match end.as_str() {
        "rs" | "rust" => &RUST,
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "javascript" | "typescript" => &JS,
        "go" | "golang" => &GO,
        "c" | "h" | "cc" | "cpp" | "hpp" | "cxx" | "c++" | "cs" | "csharp" | "java" | "kt" | "kts" | "kotlin" | "swift" | "scala" | "dart" | "m" | "mm" | "proto" => &FAMILY,
        "php" => &PHP,
        "py" | "pyi" | "python" => &PYTHON,
        "rb" | "ruby" => &RUBY,
        "sh" | "bash" | "zsh" | "shell" | "fish" | "dockerfile" | "makefile" | "mk" => &SHELL,
        "sql" => &SQL,
        "json" | "jsonc" | "json5" => &JSON,
        "yml" | "yaml" | "toml" | "ini" | "conf" | "env" | "properties" => &YAML,
        "css" | "scss" | "less" => &CSS,
        "html" | "htm" | "xml" | "svg" | "vue" | "svelte" | "plist" => &MARKUP,
        _ => return None,
    })
}

/// What a line leaves open for the next: what ends it, and its colour.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Open(Option<(String, Ink)>);

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Where what `end` ends is over, from `at`; none: not on this line.
fn close(s: &str, at: usize, end: &str, escapes: bool) -> Option<usize> {
    let mut i = at;
    while i < s.len() {
        if escapes && s.as_bytes()[i] == b'\\' {
            i += 1;
            i += s[i..].chars().next().map_or(0, char::len_utf8);
        } else if s[i..].starts_with(end) {
            return Some(i + end.len());
        } else {
            i += s[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    None
}

impl Lang {
    fn key(&self, w: &str) -> bool {
        self.keys.split(' ').any(|k| if self.any_case { k.eq_ignore_ascii_case(w) } else { k == w }) && !w.is_empty()
    }

    /// What a quote at `at` begins: where its words start, what ends it, whether it goes on over
    /// lines, and whether `\` escapes.
    fn quote(&self, s: &str, at: usize) -> Option<(usize, String, bool, bool)> {
        let rest = &s[at..];
        let c = rest.chars().next()?;
        if self.kind == Kind::Rust {
            // r"…", br#"…"#: ended by as many #.
            let raw = rest.strip_prefix("br").or(rest.strip_prefix('r'));
            if let Some(r) = raw {
                let n = r.bytes().take_while(|b| *b == b'#').count();
                if r[n..].starts_with('"') {
                    return Some((s.len() - r.len() + n + 1, format!("\"{}", "#".repeat(n)), true, false));
                }
            }
            // 'a' is a letter, 'a alone a lifetime.
            if c == '\'' {
                let mut next = rest[1..].chars();
                let one = next.next()?;
                return (one == '\\' || next.next() == Some('\'')).then(|| (at + 1, "'".into(), false, true));
            }
        }
        if !self.quotes.contains(c) {
            return None;
        }
        if self.kind == Kind::Python {
            let three = c.to_string().repeat(3);
            if rest.starts_with(&three) {
                return Some((at + 3, three, true, true));
            }
        }
        // It's, don't: no quote.
        if c == '\'' && self.kind != Kind::Python && s[..at].chars().next_back().is_some_and(word) {
            return None;
        }
        Some((at + 1, c.into(), self.long.contains(c), true))
    }

    /// A line's colours; `open` is what the lines before left open.
    pub fn inks(&self, s: &str, open: &mut Open) -> Inks {
        let mut out: Inks = vec![];
        let mut i = 0;
        if let Some((end, ink)) = open.0.take() {
            let escapes = ink == Ink::Text && !end.contains('#');
            match close(s, 0, &end, escapes) {
                Some(to) => (i, _) = (to, out.push((0..to, ink))),
                None => {
                    open.0 = Some((end, ink));
                    return if s.is_empty() { out } else { vec![(0..s.len(), ink)] };
                }
            }
        }
        let mut in_tag = false;
        while let Some(c) = s[i..].chars().next() {
            let rest = &s[i..];
            let before = s[..i].chars().next_back();
            if let Some((_, end)) = self.block.filter(|b| rest.starts_with(b.0)) {
                let from = i + self.block.unwrap().0.len();
                let to = close(s, from, end, false);
                out.push((i..to.unwrap_or(s.len()), Ink::Note));
                match to {
                    Some(to) => i = to,
                    None => {
                        open.0 = Some((end.into(), Ink::Note));
                        return out;
                    }
                }
                continue;
            }
            // A # within a word begins no note; nor does the // of an address.
            if self.line.iter().any(|n| rest.starts_with(n) && if *n == "#" { before.is_none_or(char::is_whitespace) } else { before != Some(':') }) {
                out.push((i..s.len(), Ink::Note));
                return out;
            }
            let begins = !before.is_some_and(word);
            if begins || !word(c) {
                if let Some((from, end, long, escapes)) = self.quote(s, i).filter(|_| self.kind != Kind::Markup || in_tag) {
                    let to = close(s, from, &end, escapes);
                    let stop = to.unwrap_or(s.len());
                    let named = self.kind == Kind::Data && s[stop..].trim_start().starts_with(':');
                    out.push((i..stop, if named { Ink::Field } else { Ink::Text }));
                    if to.is_none() && long {
                        open.0 = Some((end, Ink::Text));
                    }
                    i = stop;
                    continue;
                }
            }
            if self.kind == Kind::Markup {
                if c == '<' {
                    let n = 1 + rest[1..].bytes().take_while(|b| matches!(b, b'/' | b'!' | b'?')).count();
                    let to = i + n + rest[n..].find(|c: char| !word(c) && !matches!(c, '-' | ':' | '.')).unwrap_or(rest.len() - n);
                    if to > i + n {
                        out.push((i + n..to, Ink::Tag));
                        in_tag = true;
                    }
                    i = to;
                    continue;
                }
                in_tag &= c != '>';
            }
            if self.kind == Kind::Rust && c == '#' && (rest.starts_with("#[") || rest.starts_with("#![")) {
                let to = i + rest.find(']').map_or(rest.len(), |n| n + 1);
                out.push((i..to, Ink::Meta));
                i = to;
                continue;
            }
            let sigil = match c {
                '$' if self.kind == Kind::Shell => Some(Ink::Field),
                '@' if matches!(self.kind, Kind::Code | Kind::Python | Kind::Css) => Some(Ink::Meta),
                _ => None,
            };
            if sigil.is_some() || word(c) {
                let first = c.len_utf8();
                // A name may have a - in it where nothing is taken away.
                let dash = matches!(self.kind, Kind::Css | Kind::Data) || self.kind == Kind::Markup;
                let number = c.is_ascii_digit();
                let to = i + first + rest[first..].char_indices().find(|&(n, c)| !(word(c) || dash && c == '-' || number && c == '.' && rest[first + n + 1..].starts_with(|c: char| c.is_ascii_digit()))).map_or(rest.len() - first, |x| x.0);
                let (w, after) = (&s[i..to], s[to..].trim_start());
                let ink = if let Some(ink) = sigil.filter(|_| w.len() > first) {
                    Some(ink)
                } else if number {
                    Some(Ink::Number)
                } else {
                    match self.kind {
                        Kind::Markup => (in_tag && after.starts_with('=')).then_some(Ink::Field),
                        Kind::Css => after.starts_with(':').then_some(Ink::Field),
                        Kind::Data if s[..i].trim_start_matches([' ', '-', '[']).is_empty() && after.starts_with([':', '=', ']']) => Some(Ink::Field),
                        // `x.type`, `r#type`: a name for all that.
                        _ if self.key(w) && before != Some('.') => Some(Ink::Key),
                        Kind::Data => None,
                        Kind::Rust if s[to..].starts_with('!') && !s[to..].starts_with("!=") => Some(Ink::Meta),
                        _ if s[to..].starts_with('(') => Some(Ink::Call),
                        Kind::Rust | Kind::Code | Kind::Python if !self.any_case && c.is_uppercase() => Some(Ink::Type),
                        _ => None,
                    }
                };
                if let Some(ink) = ink {
                    out.push((i..to, ink));
                }
                i = to;
                continue;
            }
            i += c.len_utf8();
        }
        out
    }
}

/// All of a text, its lines' colours counted from its start.
pub fn whole(lang: &Lang, text: &str) -> Inks {
    let (mut open, mut at, mut out) = (Open::default(), 0, vec![]);
    for line in text.split('\n') {
        out.extend(lang.inks(line, &mut open).into_iter().map(|(r, ink)| (r.start + at..r.end + at, ink)));
        at += line.len() + 1;
    }
    out
}

/// Code in its colours, to be selected as any words are.
pub fn show(ui: &mut Ui<'_>, text: &str, inks: &[(Range<usize>, Ink)], size: f32, fill: bool) {
    show_lit(ui, text, inks, None, size, fill)
}

/// The same, with words looked for marked in it.
pub fn show_lit(ui: &mut Ui<'_>, text: &str, inks: &[(Range<usize>, Ink)], lit: Option<&crate::markdown::Lit>, size: f32, fill: bool) {
    let dark = ui.theme().is_dark();
    if inks.is_empty() && lit.is_none() {
        let t = ui.text(text).mono().text_size(size).line_height(20).selectable();
        return if fill { drop(t.w_fill()) } else { drop(t) };
    }
    let mut marks = lit.map_or(&[][..], |l| &l.at).iter().peekable();
    let t = ui.rich_text::<()>(|t| {
        // A piece all in one colour, cut where a mark begins and ends.
        let mut piece = |r: Range<usize>, ink: Option<Ink>| {
            let mut at = r.start;
            while at < r.end {
                while marks.peek().is_some_and(|m| m.end <= at) {
                    marks.next();
                }
                let on = marks.peek().is_some_and(|m| m.start <= at);
                let end = marks.peek().map_or(r.end, |m| if on { m.end } else { m.start }).min(r.end);
                let run = t.text(&text[at..end]).mono();
                let run = if let Some(i) = ink { run.text_color(i.color(dark)) } else { run };
                let run = if ink == Some(Ink::Note) { run.italic() } else { run };
                if let Some((bg, fg)) = lit.filter(|_| on).map(|l| l.ink) {
                    let run = run.bg(bg);
                    if let Some(c) = fg {
                        run.text_color(c);
                    }
                }
                at = end;
            }
        };
        let mut at = 0;
        for (r, ink) in inks {
            piece(at..r.start, None);
            piece(r.clone(), Some(*ink));
            at = r.end;
        }
        piece(at..text.len(), None);
    }).text_size(size).line_height(20).selectable();
    if fill { drop(t.w_fill()) } else { drop(t) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inked(name: &str, text: &str) -> Vec<(String, Ink)> {
        whole(lang(name).unwrap(), text).into_iter().map(|(r, ink)| (text[r].to_string(), ink)).collect()
    }

    fn has(name: &str, text: &str, want: &[(&str, Ink)]) {
        let got = inked(name, text);
        assert_eq!(got, want.iter().map(|(w, i)| (w.to_string(), *i)).collect::<Vec<_>>(), "{text}");
    }

    #[test]
    fn words_are_told_apart() {
        has("a/b.rs", "let s: Vec<&'a str> = f('x', \"a\\\"b\", 1.5); // 好", &[("let", Ink::Key), ("Vec", Ink::Type), ("str", Ink::Key), ("f", Ink::Call), ("'x'", Ink::Text), ("\"a\\\"b\"", Ink::Text), ("1.5", Ink::Number), ("// 好", Ink::Note)]);
        has("x.rs", "#[test] tr!(\"好\") 0..n r#\"a\"b\"# x", &[("#[test]", Ink::Meta), ("tr", Ink::Meta), ("\"好\"", Ink::Text), ("0", Ink::Number), ("r#\"a\"b\"#", Ink::Text)]);
        has("ts", "const u = 'http://x' + o.type", &[("const", Ink::Key), ("'http://x'", Ink::Text)]);
        has("json", "{\"a\": \"b\", \"n\": true}", &[("\"a\"", Ink::Field), ("\"b\"", Ink::Text), ("\"n\"", Ink::Field), ("true", Ink::Key)]);
        has("yaml", "on-it: don't # why", &[("on-it", Ink::Field), ("# why", Ink::Note)]);
        has("sh", "echo $HOME#1 # x", &[("$HOME", Ink::Field), ("1", Ink::Number), ("# x", Ink::Note)]);
        has("sql", "SELECT a FROM t -- x", &[("SELECT", Ink::Key), ("FROM", Ink::Key), ("-- x", Ink::Note)]);
        has("html", "<a href=\"x\">it's</a>", &[("a", Ink::Tag), ("href", Ink::Field), ("\"x\"", Ink::Text), ("a", Ink::Tag)]);
        assert!(lang("a.bin").is_none() && lang("").is_none());
    }

    #[test]
    fn what_goes_on_over_lines_does() {
        has("c", "/* a\n\nb */ int", &[("/* a", Ink::Note), ("b */", Ink::Note), ("int", Ink::Key)]);
        has("py", "x = \"\"\"a\nif\"\"\" if", &[("\"\"\"a", Ink::Text), ("if\"\"\"", Ink::Text), ("if", Ink::Key)]);
        // One of a line alone is over with it.
        has("js", "'a\nif", &[("'a", Ink::Text), ("if", Ink::Key)]);
    }

    #[test]
    fn nothing_written_halfway_stops_it() {
        for name in ["rs", "js", "py", "sh", "json", "yaml", "css", "html", "sql", "php"] {
            for text in ["\\", "'", "\"\\", "'\\", "r#", "r", "<", "</", "#", "#[", "$", "@", "好\"好", "/*", "1.", "'好", "\"\"\"", "é'é", "<!--好"] {
                whole(lang(name).unwrap(), text);
                whole(lang(name).unwrap(), &format!("{text}\n{text}好"));
            }
        }
    }
}
