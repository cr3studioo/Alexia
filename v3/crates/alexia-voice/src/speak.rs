// SPDX-License-Identifier: AGPL-3.0-only
//! A reply as it is written, cut into sentences to speak: each one is handed out the moment it is
//! complete, as plain speakable text, so she starts with the first sentence (VO-06).

/// The longest sentence sent to the engine, in chars.
pub const SENTENCE_MAX: usize = 300;

/// What a code block is read as.
const CODE_NOTE: &str = "(the code is in the chat)";

// ponytail: a fixed list, extended when a real reply splits badly.
const ABBREVIATIONS: [&str; 7] = ["e.g", "i.e", "mr", "dr", "např", "tj", "atd"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// New sentences to speak.
    Say(Vec<String>),
    /// The text changed under what was spoken: stop, then speak these.
    Restarted(Vec<String>),
}

#[derive(Default)]
pub struct Sentences {
    /// The draft up to the end of the last sentence handed out.
    taken: String,
}

impl Sentences {
    pub fn new() -> Sentences {
        Sentences::default()
    }

    /// `text` is the whole draft so far.
    pub fn draft(&mut self, text: &str) -> Next {
        let restarted = !text.starts_with(&self.taken);
        if restarted {
            self.taken.clear();
        }
        let from = self.taken.len();
        let (raws, end) = split(&text[from..]);
        let said = raws.into_iter().flat_map(pieces).collect();
        self.taken = text[..from + end].to_string();
        if restarted {
            Next::Restarted(said)
        } else {
            Next::Say(said)
        }
    }

    /// The reply is finished: the sentences still open, and whatever is left after them.
    pub fn finish(&mut self, text: &str) -> Next {
        let mut next = self.draft(text);
        let tail = pieces(&text[self.taken.len()..]);
        self.taken = text.to_string();
        match &mut next {
            Next::Say(v) | Next::Restarted(v) => v.extend(tail),
        }
        next
    }
}

fn is_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '…' | '。' | '！' | '？')
}

fn is_closer(c: char) -> bool {
    matches!(c, '"' | '\'' | '”' | '’' | ')' | ']' | '»' | '」' | '』')
}

/// Is the `.` after `before` the end of an abbreviation or an initial?
fn abbreviation(before: &str) -> bool {
    let word = before.rsplit(char::is_whitespace).next().unwrap_or("");
    let word = word.trim_start_matches(|c: char| !c.is_alphanumeric());
    let mut chars = word.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_uppercase() {
            return true;
        }
    }
    ABBREVIATIONS.contains(&word.to_lowercase().as_str())
}

/// The complete sentences (raw markdown) at the start of `text`, and how many bytes they take.
fn split(text: &str) -> (Vec<&str>, usize) {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_fence = false;
    let mut base = 0;
    for line in text.split_inclusive('\n') {
        let line_at = base;
        base += line.len();
        let whole = line.ends_with('\n');
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            if !in_fence && whole {
                out.push(&text[start..base]);
                start = base;
            }
            continue;
        }
        if in_fence {
            continue;
        }
        if whole && line.trim().is_empty() {
            out.push(&text[start..base]);
            start = base;
            continue;
        }
        let ch: Vec<(usize, char)> = line.char_indices().collect();
        for (k, &(i, c)) in ch.iter().enumerate() {
            if !is_end(c) || ch.get(k + 1).is_some_and(|&(_, n)| is_end(n)) {
                continue;
            }
            let mut j = k + 1;
            while ch.get(j).is_some_and(|&(_, n)| is_closer(n)) {
                j += 1;
            }
            let cjk = matches!(c, '。' | '！' | '？');
            if !cjk && !ch.get(j).is_some_and(|&(_, n)| n.is_whitespace()) {
                continue;
            }
            if c == '.' && abbreviation(&text[..line_at + i]) {
                continue;
            }
            let end = line_at + ch.get(j).map_or(line.len(), |&(at, _)| at);
            out.push(&text[start..end]);
            start = end;
        }
    }
    (out, start)
}

/// A raw sentence as speakable sentences: none if nothing is left to say, several if too long.
fn pieces(raw: &str) -> Vec<String> {
    let spoken = speakable(raw);
    let mut s = spoken.as_str();
    let mut out = Vec::new();
    while s.chars().count() > SENTENCE_MAX {
        let limit = s
            .char_indices()
            .nth(SENTENCE_MAX)
            .map_or(s.len(), |(i, _)| i);
        let at = s[..limit]
            .rfind([',', ';', ' '])
            .map_or(limit, |i| i + 1);
        let head = s[..at].trim();
        if !head.is_empty() {
            out.push(head.to_string());
        }
        s = s[at..].trim_start();
    }
    if !s.is_empty() {
        out.push(s.to_string());
    }
    out
}

/// Markdown as words to say.
pub fn speakable(markdown: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut in_fence = false;
    let mut noted = false;
    for line in markdown.lines() {
        let mut t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            if !noted {
                noted = true;
                lines.push(CODE_NOTE.to_string());
            }
            continue;
        }
        if in_fence {
            continue;
        }
        while let Some(rest) = t.strip_prefix('>') {
            t = rest.trim_start();
        }
        if t.starts_with('|') {
            if t.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                continue;
            }
            let cells: Vec<&str> = t
                .split('|')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect();
            lines.push(inline(&cells.join(", ")));
            continue;
        }
        if t.starts_with('#') {
            t = t.trim_start_matches('#').trim_start();
        } else if let Some(rest) = ["- ", "* ", "+ "].iter().find_map(|m| t.strip_prefix(m)) {
            t = rest;
        } else {
            let digits = t.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 && (t[digits..].starts_with(". ") || t[digits..].starts_with(") ")) {
                t = &t[digits + 2..];
            }
        }
        lines.push(inline(t));
    }
    lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Inline markdown inside one line.
fn inline(line: &str) -> String {
    let s = drop_between(line, "`", "`");
    let s = links(&s);
    let s = drop_tags(&s);
    let s = s
        .split_whitespace()
        .map(url_word)
        .collect::<Vec<_>>()
        .join(" ");
    s.replace("~~", "").replace(['*', '_'], "")
}

/// Remove `open ... close` spans; an `open` with no `close` stays.
fn drop_between(s: &str, open: &str, close: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(open) {
        let after = &rest[i + open.len()..];
        match after.find(close) {
            Some(j) => {
                out.push_str(&rest[..i]);
                rest = &after[j + close.len()..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// `[text](url)` becomes `text`; `![alt](url)` goes.
fn links(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('[') {
        let tail = &rest[i..];
        let found = tail.find("](").and_then(|j| {
            let k = tail[j + 2..].find(')')?;
            Some((&tail[1..j], j + 2 + k + 1))
        });
        match found {
            Some((text, used)) => {
                out.push_str(&rest[..i]);
                if out.ends_with('!') {
                    out.pop();
                } else {
                    out.push_str(text);
                }
                rest = &tail[used..];
            }
            None => {
                out.push_str(&rest[..=i]);
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Remove HTML tags (`<b>`, `</p>`, `<!-- -->`); a lone `<` stays.
fn drop_tags(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let is_tag = tail[1..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '/' || c == '!');
        match tail.find('>').filter(|_| is_tag) {
            Some(j) => rest = &tail[j + 1..],
            None => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A bare URL is "a link", keeping the punctuation after it.
fn url_word(word: &str) -> String {
    let bare = word.trim_start_matches('(');
    if !(bare.starts_with("http://") || bare.starts_with("https://") || bare.starts_with("www.")) {
        return word.to_string();
    }
    let trail = bare.len()
        - bare
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')'])
            .len();
    format!("a link{}", &bare[bare.len() - trail..])
}
