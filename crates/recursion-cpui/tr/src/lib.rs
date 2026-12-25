//! `tr!("中文")` and `tr!("{n} 個", ..)`: the words as written (Traditional Chinese), or their
//! translation in `locales/<code>.json`, by the language there is (`crate::i18n`). What is written in
//! the code is the key, so that the code can be read; a text without a translation doesn't build.
//!
//! Without holes it is a `&'static str`, else a `String`, with holes and arguments as `format!`'s.
//! `"did§新增"` is 新增, translated by itself where one word isn't the same everywhere. In a translation,
//! `{n#file|files}` is "file" when `n` is 1 (`{0#..}`: the first argument).

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};
use std::collections::BTreeMap;
use std::sync::LazyLock;

type Table = BTreeMap<String, String>;

/// The languages by their codes, as `i18n::CODES` of the window has them after its own.
static TABLES: LazyLock<Vec<(String, Table)>> = LazyLock::new(|| {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("locales");
    let mut all: Vec<_> = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    all.sort();
    all.iter().map(|p| (p.file_stem().unwrap().to_string_lossy().into(), serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap_or_else(|e| panic!("{}: {e}", p.display())))).collect()
});

fn fail(span: Span, why: &str) -> TokenStream {
    let mut s = Literal::string(why);
    s.set_span(span);
    let t = [Ident::new("compile_error", span).into(), TokenTree::Punct(Punct::new('!', Spacing::Alone)), Group::new(Delimiter::Parenthesis, TokenTree::from(s).into()).into()];
    t.into_iter().collect()
}

/// The text of a string literal.
fn text(lit: &str) -> Option<String> {
    if let Some(raw) = lit.strip_prefix('r') {
        let raw = raw.trim_matches('#');
        return Some(raw.strip_prefix('"')?.strip_suffix('"')?.into());
    }
    let mut out = String::new();
    let mut c = lit.strip_prefix('"')?.strip_suffix('"')?.chars().peekable();
    while let Some(x) = c.next() {
        if x != '\\' {
            out.push(x);
            continue;
        }
        match c.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '0' => out.push('\0'),
            'u' => {
                let hex: String = c.by_ref().skip(1).take_while(|&h| h != '}').collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            '\n' => while c.next_if(|w| w.is_whitespace()).is_some() {},
            other => out.push(other),
        }
    }
    Some(out)
}

/// `{n#one|many}` taken out: the text with a hole in its place, and the arguments that fill them.
fn plurals(s: &str, args: &[TokenStream]) -> Result<(String, String), String> {
    let (mut out, mut more, mut rest) = (String::new(), String::new(), s);
    let mut n = 0;
    while let Some(at) = rest.find('{') {
        let end = at + rest[at..].find('}').ok_or("a { without its }")?;
        let hole = &rest[at + 1..end];
        let Some((name, words)) = hole.split_once('#') else {
            out.push_str(&rest[..=end]);
            rest = &rest[end + 1..];
            continue;
        };
        let (one, many) = words.split_once('|').ok_or("{n#one|many}")?;
        let what = match name.parse::<usize>() {
            Ok(i) => args.get(i).ok_or(format!("no argument {i}"))?.to_string(),
            // One given by name, or else one there is.
            Err(_) => args.iter().find_map(|a| a.to_string().split_once('=').filter(|(n, _)| n.trim() == name).map(|(_, e)| e.to_string())).unwrap_or(name.into()),
        };
        out.push_str(&rest[..at]);
        out.push_str(&format!("{{plural{n}}}"));
        more.push_str(&format!(", plural{n} = if ::std::string::ToString::to_string(&({what})) == \"1\" {{ {one:?} }} else {{ {many:?} }}"));
        n += 1;
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Ok((out, more))
}

#[proc_macro]
pub fn tr(input: TokenStream) -> TokenStream {
    let mut it = input.into_iter().peekable();
    let Some(mut first) = it.next() else { return fail(Span::call_site(), "tr!(\"…\")") };
    // As `$x:literal` hands it on.
    if let TokenTree::Group(g) = &first {
        if let Some(t) = g.stream().into_iter().next() {
            first = t;
        }
    }
    let span = first.span();
    let Some(key) = text(&first.to_string()) else { return fail(span, "tr! takes a string literal") };
    let own = key.split_once('§').map_or(key.as_str(), |x| x.1).to_string();
    let mut args: Vec<TokenStream> = vec![];
    for t in it {
        match &t {
            TokenTree::Punct(p) if p.as_char() == ',' => args.push(TokenStream::new()),
            _ => match args.last_mut() {
                Some(a) => a.extend([t]),
                None => return fail(t.span(), "a comma after the text"),
            },
        }
    }
    args.retain(|a| !a.is_empty());
    let plain = args.is_empty() && !own.contains(['{', '}']);
    let literal = |s: &str| {
        let mut l = Literal::string(s);
        l.set_span(span);
        TokenStream::from(TokenTree::Literal(l))
    };
    let put = |s: &str| -> Result<TokenStream, String> {
        if plain {
            return Ok(literal(s));
        }
        let (s, more) = plurals(s, &args)?;
        let mut inner = literal(&s);
        for a in &args {
            inner.extend([TokenTree::Punct(Punct::new(',', Spacing::Alone))]);
            inner.extend(a.clone());
        }
        let more: TokenStream = more.parse().map_err(|e| format!("{e}"))?;
        inner.extend(at(more, span));
        let mut out: TokenStream = "::std::format!".parse().unwrap();
        out.extend([TokenTree::Group(Group::new(Delimiter::Parenthesis, inner))]);
        Ok(out)
    };
    let mut arms = TokenStream::new();
    for (i, (code, table)) in TABLES.iter().enumerate() {
        let Some(there) = table.get(&key).or_else(|| TABLES.iter().find(|t| t.0 == "en")?.1.get(&key)) else { return fail(span, &format!("locales/{code}.json has no {key:?}")) };
        match put(there) {
            Ok(t) => {
                arms.extend(format!("{}u8 =>", i + 1).parse::<TokenStream>().unwrap());
                arms.extend(t);
                arms.extend([TokenTree::Punct(Punct::new(',', Spacing::Alone))]);
            }
            Err(e) => return fail(span, &format!("locales/{code}.json, {key:?}: {e}")),
        }
    }
    arms.extend("_ =>".parse::<TokenStream>().unwrap());
    match put(&own) {
        Ok(t) => arms.extend(t),
        Err(e) => return fail(span, &e),
    }
    let mut out: TokenStream = "match crate::i18n::now()".parse().unwrap();
    out.extend([TokenTree::Group(Group::new(Delimiter::Brace, arms))]);
    TokenTree::Group(Group::new(Delimiter::Parenthesis, out)).into()
}

/// The languages there are translations to: their codes and own names, in `tr!`'s order.
#[proc_macro]
pub fn languages(_: TokenStream) -> TokenStream {
    let all: String = TABLES.iter().map(|(code, t)| format!("({code:?}, {:?}),", t.get("_name").unwrap_or(code))).collect();
    format!("&[{all}]").parse().unwrap()
}

/// All of it written at `span`, so that it sees the names there.
fn at(t: TokenStream, span: Span) -> TokenStream {
    t.into_iter()
        .map(|t| match t {
            TokenTree::Group(g) => {
                let mut n = Group::new(g.delimiter(), at(g.stream(), span));
                n.set_span(span);
                TokenTree::Group(n)
            }
            mut t => {
                t.set_span(span);
                t
            }
        })
        .collect()
}
