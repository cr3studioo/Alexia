// SPDX-License-Identifier: AGPL-3.0-only
//! Markdown → Telegram's HTML subset (D-P5-11). A line-by-line scanner: the subset is small and
//! no Markdown crate is in the workspace.
//!
//! Only `b i s code pre a blockquote` are ever written; every `&`, `<`, `>` of the input is
//! escaped. Inline styles are closed at the end of their line, so every piece converts alone.
// ponytail: inline styles do not span lines (`**a\nb**` stays literal-ish); a full CommonMark
// parser would be the upgrade.

use crate::Error;

/// Telegram's error for HTML it could not parse.
pub(crate) fn refused(e: &Error) -> bool {
    matches!(e, Error::Service(d) if d.contains("can't parse entities"))
}

fn push_esc(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        c => out.push(c),
    }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    s.chars().for_each(|c| push_esc(&mut out, c));
    out
}

pub(crate) fn to_html(md: &str) -> String {
    let lines: Vec<&str> = md.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let t = lines[i].trim_start();
        if let Some(lang) = t.strip_prefix("```") {
            let lang = lang.trim();
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                body.push(esc(lines[i]));
                i += 1;
            }
            i += 1; // the closing fence; absent when the block is unclosed
            let class = if !lang.is_empty()
                && lang
                    .chars()
                    .all(|c| c.is_alphanumeric() || "+-_#.".contains(c))
            {
                format!(" class=\"language-{lang}\"")
            } else {
                String::new()
            };
            out.push(format!(
                "<pre><code{class}>{}</code></pre>",
                body.join("\n")
            ));
        } else if t.starts_with('|') {
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('|') {
                rows.push(esc(lines[i]));
                i += 1;
            }
            out.push(format!("<pre>{}</pre>", rows.join("\n")));
        } else if t.starts_with('>') {
            let mut rows = Vec::new();
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let q = lines[i].trim_start()[1..].trim_start_matches(' ');
                rows.push(inline(q));
                i += 1;
            }
            out.push(format!("<blockquote>{}</blockquote>", rows.join("\n")));
        } else {
            out.push(line(lines[i]));
            i += 1;
        }
    }
    out.join("\n")
}

/// Headings and list items, else plain inline text.
fn line(l: &str) -> String {
    let t = l.trim_start();
    let hashes = t.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes) {
        if let Some(rest) = t[hashes..].strip_prefix(' ') {
            return format!("<b>{}</b>", inline(rest.trim()));
        }
    }
    for bullet in ["- ", "* "] {
        if let Some(rest) = t.strip_prefix(bullet) {
            let indent = &l[..l.len() - t.len()];
            return format!("{indent}• {}", inline(rest));
        }
    }
    inline(l)
}

fn tag(name: &str, open: bool) -> String {
    if open {
        format!("<{name}>")
    } else {
        format!("</{name}>")
    }
}

fn safe_url(url: &str) -> bool {
    url.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "tg", "mailto", "alexia"].contains(&scheme.to_ascii_lowercase().as_str())
    })
}

/// `[label](url)` at `c[i]`: the label, the url, and the index of the closing `)`.
fn link(c: &[char], i: usize) -> Option<(String, String, usize)> {
    let close = i + 1 + c[i + 1..].iter().position(|&x| x == ']')?;
    if c.get(close + 1) != Some(&'(') {
        return None;
    }
    let end = close + 2 + c[close + 2..].iter().position(|&x| x == ')')?;
    Some((
        c[i + 1..close].iter().collect(),
        c[close + 2..end]
            .iter()
            .collect::<String>()
            .trim()
            .to_owned(),
        end,
    ))
}

fn inline(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut open: Vec<&'static str> = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        match ch {
            '\\' if c.get(i + 1).is_some_and(|n| "\\`*_~[]()#>-|".contains(*n)) => {
                push_esc(&mut out, c[i + 1]);
                i += 2;
            }
            '`' => match c[i + 1..].iter().position(|&x| x == '`') {
                Some(n) if n > 0 => {
                    let code: String = c[i + 1..i + 1 + n].iter().collect();
                    out.push_str(&format!("<code>{}</code>", esc(&code)));
                    i += n + 2;
                }
                _ => {
                    out.push('`');
                    i += 1;
                }
            },
            '[' => match link(&c, i) {
                Some((label, url, end)) => {
                    let label = inline(&label);
                    if safe_url(&url) {
                        let href = esc(&url).replace('"', "&quot;");
                        out.push_str(&format!("<a href=\"{href}\">{label}</a>"));
                    } else {
                        out.push_str(&label);
                    }
                    i = end + 1;
                }
                None => {
                    out.push('[');
                    i += 1;
                }
            },
            '*' | '_' | '~' => {
                let run = if c.get(i + 1) == Some(&ch) { 2 } else { 1 };
                if ch == '~' && run == 1 {
                    out.push('~');
                    i += 1;
                    continue;
                }
                let name = match (ch, run) {
                    ('~', _) => "s",
                    (_, 2) => "b",
                    _ => "i",
                };
                let prev = i.checked_sub(1).map(|p| c[p]);
                let next = c.get(i + run).copied();
                // An `_` inside a word is literal; a delimiter hugs the text it styles.
                let intra = ch == '_';
                let is_open = open.contains(&name);
                let word = |x: Option<char>| x.is_some_and(char::is_alphanumeric);
                if is_open && prev.is_some_and(|p| !p.is_whitespace()) && !(intra && word(next)) {
                    let at = open.iter().rposition(|t| *t == name).unwrap_or(0);
                    let above = open.split_off(at + 1);
                    above
                        .iter()
                        .rev()
                        .for_each(|t| out.push_str(&tag(t, false)));
                    open.pop();
                    out.push_str(&tag(name, false));
                    for t in above {
                        out.push_str(&tag(t, true));
                        open.push(t);
                    }
                } else if !is_open
                    && next.is_some_and(|n| !n.is_whitespace())
                    && !(intra && word(prev))
                {
                    open.push(name);
                    out.push_str(&tag(name, true));
                } else {
                    for _ in 0..run {
                        out.push(ch);
                    }
                }
                i += run;
            }
            other => {
                push_esc(&mut out, other);
                i += 1;
            }
        }
    }
    for t in open.iter().rev() {
        out.push_str(&tag(t, false));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bold_italic_code() {
        assert_eq!(to_html("**a** _b_ `c`"), "<b>a</b> <i>b</i> <code>c</code>");
        assert_eq!(to_html("__a__ *b* ~~c~~"), "<b>a</b> <i>b</i> <s>c</s>");
    }

    #[test]
    fn escapes_everything_else() {
        assert_eq!(to_html("1 < 2 & <b>"), "1 &lt; 2 &amp; &lt;b&gt;");
        assert_eq!(to_html("`<a>`"), "<code>&lt;a&gt;</code>");
    }

    #[test]
    fn snake_case_is_not_italic() {
        assert_eq!(to_html("my_var_name"), "my_var_name");
    }

    #[test]
    fn fence() {
        assert_eq!(
            to_html("```rust\nlet a = 1 < 2;\n```"),
            "<pre><code class=\"language-rust\">let a = 1 &lt; 2;</code></pre>"
        );
        assert_eq!(to_html("```\nx\n```"), "<pre><code>x</code></pre>");
    }

    #[test]
    fn unclosed_is_closed() {
        assert_eq!(to_html("**open"), "<b>open</b>");
        assert_eq!(
            to_html("```py\nprint(1)"),
            "<pre><code class=\"language-py\">print(1)</code></pre>"
        );
    }

    #[test]
    fn links() {
        assert_eq!(to_html("[x](https://a.b)"), "<a href=\"https://a.b\">x</a>");
        assert_eq!(to_html("[x](javascript:1)"), "x");
        assert_eq!(
            to_html("[x](https://a.b/?q=\"1\"&r=2)"),
            "<a href=\"https://a.b/?q=&quot;1&quot;&amp;r=2\">x</a>"
        );
    }

    #[test]
    fn headings_lists_quotes_tables() {
        assert_eq!(to_html("## Title"), "<b>Title</b>");
        assert_eq!(to_html("- one\n* two\n1. three"), "• one\n• two\n1. three");
        assert_eq!(
            to_html("> quoted **x**\n> more"),
            "<blockquote>quoted <b>x</b>\nmore</blockquote>"
        );
        assert_eq!(
            to_html("| a | b |\n|---|---|\n| 1 | 2 |"),
            "<pre>| a | b |\n|---|---|\n| 1 | 2 |</pre>"
        );
    }

    #[test]
    fn refused_reads_the_description() {
        assert!(refused(&Error::Service(
            "Bad Request: can't parse entities: x".into()
        )));
        assert!(!refused(&Error::Service("chat not found".into())));
    }
}
