//! A small XML parser that remembers the exact position of every tag.
//!
//! We need to change text inside a file without touching any other byte, so the usual
//! "read into a tree and write again" libraries do not fit.

use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    Open,
    Close,
    Empty,
    Text,
    /// Comments, instructions, DOCTYPE.
    Other,
}

#[derive(Debug, Clone)]
pub struct Token<'a> {
    pub kind: TokenKind,
    pub range: Range<usize>,
    /// Tag name with its prefix; an empty string for text.
    pub name: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XmlError {
    pub offset: usize,
}

pub struct Scanner<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> Scanner<'a> {
    pub fn new(src: &'a str) -> Self {
        Self { src, pos: 0 }
    }

    fn until(&self, from: usize, needle: &str) -> Result<usize, XmlError> {
        self.src[from..].find(needle).map(|i| from + i + needle.len()).ok_or(XmlError { offset: from })
    }

    fn tag_end(&self, from: usize) -> Result<usize, XmlError> {
        let mut quote = None;
        for (i, b) in self.src.as_bytes()[from..].iter().enumerate() {
            match (quote, b) {
                (Some(q), b) if q == *b => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(*b),
                (None, b'>') => return Ok(from + i + 1),
                _ => {}
            }
        }
        Err(XmlError { offset: from })
    }
}

impl<'a> Iterator for Scanner<'a> {
    type Item = Result<Token<'a>, XmlError>;

    fn next(&mut self) -> Option<Self::Item> {
        let start = self.pos;
        let rest = &self.src[start..];
        if rest.is_empty() {
            return None;
        }
        let (kind, end) = if !rest.starts_with('<') {
            let end = rest.find('<').map_or(self.src.len(), |i| start + i);
            (TokenKind::Text, Ok(end))
        } else if rest.starts_with("<!--") {
            (TokenKind::Other, self.until(start + 4, "-->"))
        } else if rest.starts_with("<![CDATA[") {
            (TokenKind::Text, self.until(start + 9, "]]>"))
        } else if rest.starts_with("<?") {
            (TokenKind::Other, self.until(start + 2, "?>"))
        } else if rest.starts_with("<!") {
            (TokenKind::Other, self.tag_end(start))
        } else if rest.starts_with("</") {
            (TokenKind::Close, self.tag_end(start))
        } else {
            (TokenKind::Open, self.tag_end(start))
        };
        let end = match end {
            Ok(e) => e,
            Err(e) => {
                self.pos = self.src.len();
                return Some(Err(e));
            }
        };
        self.pos = end;
        let raw = &self.src[start..end];
        let (kind, name) = match kind {
            TokenKind::Open | TokenKind::Close => {
                let body = raw.trim_start_matches(['<', '/']).trim_end_matches('>');
                let name = body.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
                let kind = if kind == TokenKind::Open && raw.ends_with("/>") { TokenKind::Empty } else { kind };
                (kind, name)
            }
            k => (k, ""),
        };
        Some(Ok(Token { kind, range: start..end, name }))
    }
}

/// Positions of attribute values inside a tag: (name, position of the value without quotes).
pub fn attributes(src: &str, tag: Range<usize>) -> Vec<(&str, Range<usize>)> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i = tag.start + 1;
    while i < tag.end && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
        i += 1;
    }
    loop {
        while i < tag.end && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name_start = i;
        while i < tag.end && !matches!(bytes[i], b'=' | b'>' | b'/') && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let name = &src[name_start..i];
        while i < tag.end && !matches!(bytes[i], b'"' | b'\'' | b'>') {
            i += 1;
        }
        if name.is_empty() || i >= tag.end || bytes[i] == b'>' {
            return out;
        }
        let quote = bytes[i];
        let start = i + 1;
        i = start;
        while i < tag.end && bytes[i] != quote {
            i += 1;
        }
        out.push((name, start..i));
        i += 1;
    }
}

pub fn unescape(raw: &str) -> String {
    // Raw blocks, comments and instructions in the middle of a text.
    if raw.contains('<') {
        let parts = Scanner::new(raw).flatten().filter(|t| t.kind == TokenKind::Text);
        return parts
            .map(|t| match raw[t.range.clone()].strip_prefix("<![CDATA[") {
                Some(cdata) => cdata.strip_suffix("]]>").unwrap_or(cdata).to_string(),
                None => unescape(&raw[t.range]),
            })
            .collect();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(end) = rest.find(';') else { break };
        let entity = &rest[1..end];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e => e
                .strip_prefix("#x")
                .or_else(|| e.strip_prefix("#X"))
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| e.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&rest[..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Control characters not allowed in XML.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Applies replacements to a string. The positions must not overlap.
pub fn splice(src: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = String::with_capacity(src.len());
    let mut pos = 0;
    for (r, text) in edits {
        assert!(r.start >= pos, "overlapping replacements");
        out.push_str(&src[pos..r.start]);
        out.push_str(&text);
        pos = r.end;
    }
    out.push_str(&src[pos..]);
    out
}
