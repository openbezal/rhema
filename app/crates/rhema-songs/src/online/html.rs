//! A small, tolerant HTML reader: one pass over the text, no tree, no recursion.
//!
//! Only two sites' posts are read with it, so it knows tags, comments, raw text (`<script>`) and
//! character references and nothing else. Every step moves forward, so broken or hostile input
//! costs no more than its length.

/// Longest character reference looked for, without `&` and `;`.
const LONGEST_REFERENCE: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Token<'a> {
    Text(&'a str),
    Open(Tag<'a>),
    /// Lower-case name.
    Close(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Tag<'a> {
    /// Lower case.
    pub name: String,
    attributes: &'a str,
}

impl<'a> Tag<'a> {
    /// The first attribute of that name; its character references are left as written.
    pub fn attribute(&self, name: &str) -> Option<&'a str> {
        let space = |c: char| c.is_ascii_whitespace() || c == '/';
        let mut rest = self.attributes.trim_start_matches(space);
        while !rest.is_empty() {
            // A stray `=` counts as part of a name, so that every turn moves on.
            let end = rest
                .char_indices()
                .skip(1)
                .find(|&(_, c)| space(c) || c == '=')
                .map_or(rest.len(), |(i, _)| i);
            let (key, tail) = rest.split_at(end);
            let after = tail.trim_start();
            let (value, tail) = match after.strip_prefix('=') {
                None => ("", tail),
                Some(v) => {
                    let v = v.trim_start();
                    match v.chars().next().filter(|c| matches!(c, '"' | '\'')) {
                        Some(q) => {
                            let v = v.get(1..).unwrap_or_default();
                            v.split_once(q).unwrap_or((v, ""))
                        }
                        None => {
                            v.split_at(v.find(|c: char| c.is_ascii_whitespace()).unwrap_or(v.len()))
                        }
                    }
                }
            };
            if key.eq_ignore_ascii_case(name) {
                return Some(value);
            }
            rest = tail.trim_start_matches(space);
        }
        None
    }
}

/// Elements whose content is not markup.
fn is_raw(name: &str) -> bool {
    matches!(
        name,
        "script" | "style" | "noscript" | "iframe" | "textarea" | "title" | "template" | "xmp"
    )
}

/// Elements that never have an end tag.
pub(super) fn is_void(name: &str) -> bool {
    matches!(
        name,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Splits a page into tokens. Comments, declarations and raw text are left out.
pub(super) fn tokens(page: &str) -> impl Iterator<Item = Token<'_>> {
    let mut rest = page;
    std::iter::from_fn(move || {
        loop {
            if rest.is_empty() {
                return None;
            }
            let Some(after) = rest.strip_prefix('<') else {
                let (text, tail) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
                rest = tail;
                return Some(Token::Text(text));
            };
            if let Some(comment) = after.strip_prefix("!--") {
                rest = comment.split_once("-->").map_or("", |(_, t)| t);
                continue;
            }
            if after.starts_with(['!', '?']) {
                rest = after.split_once('>').map_or("", |(_, t)| t);
                continue;
            }
            let (closing, body) = match after.strip_prefix('/') {
                Some(b) => (true, b),
                None => (false, after),
            };
            if !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
                // "I <3 you": a bare sign.
                let (text, tail) = rest.split_at(1);
                rest = tail;
                return Some(Token::Text(text));
            }
            // A tag that never ends takes the rest of the page with it.
            let end = tag_end(body)?;
            let (inside, tail) = body.split_at(end);
            rest = tail.get(1..).unwrap_or_default();
            let name_end = inside
                .find(|c: char| c.is_ascii_whitespace() || c == '/')
                .unwrap_or(inside.len());
            let (name, attributes) = inside.split_at(name_end);
            let name = name.to_ascii_lowercase();
            if closing {
                return Some(Token::Close(name));
            }
            if is_raw(&name) {
                rest = after_raw(rest, &name);
                continue;
            }
            return Some(Token::Open(Tag { name, attributes }));
        }
    })
}

/// Where the tag's `>` is, not counting one inside a quoted value.
fn tag_end(s: &str) -> Option<usize> {
    let mut quote = None;
    let mut value = false;
    for (i, b) in s.bytes().enumerate() {
        match (quote, b) {
            (Some(q), _) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'>') => return Some(i),
            (None, b'"' | b'\'') if value => quote = Some(b),
            _ => {}
        }
        if !b.is_ascii_whitespace() {
            value = b == b'=';
        }
    }
    None
}

/// What follows `</name …>`, or nothing when it never comes.
fn after_raw<'a>(s: &'a str, name: &str) -> &'a str {
    let mut rest = s;
    while let Some((_, tail)) = rest.split_once("</") {
        rest = tail;
        if tail
            .get(..name.len())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
        {
            return tail.split_once('>').map_or("", |(_, t)| t);
        }
    }
    ""
}

/// Text with its character references replaced. An unknown one stays as written.
pub(super) fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some((head, tail)) = rest.split_once('&') {
        out.push_str(head);
        let end = tail
            .bytes()
            .take(LONGEST_REFERENCE + 1)
            .position(|b| b == b';');
        let found = end.and_then(|e| Some((reference(tail.get(..e)?)?, tail.get(e + 1..)?)));
        match found {
            Some((c, after)) => {
                out.push_str(&c);
                rest = after;
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<String> {
    if let Some(n) = name.strip_prefix('#') {
        let n = match n.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => n.parse().ok()?,
        };
        return char::from_u32(n).filter(|c| *c != '\0').map(String::from);
    }
    let plain = match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => "\u{a0}",
        "ensp" | "emsp" | "thinsp" => " ",
        "shy" | "zwnj" | "zwj" => "",
        "hellip" => "…",
        "ndash" => "–",
        "mdash" => "—",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        "laquo" => "«",
        "raquo" => "»",
        "copy" => "©",
        "bull" => "•",
        "middot" => "·",
        "szlig" => "ß",
        "aelig" => "æ",
        "AElig" => "Æ",
        "oelig" => "œ",
        "OElig" => "Œ",
        "oslash" => "ø",
        "Oslash" => "Ø",
        _ => return accented(name),
    };
    Some(plain.to_owned())
}

/// `&eacute;`, `&Ograve;`, `&ntilde;` …: a letter and the name of its mark.
fn accented(name: &str) -> Option<String> {
    use unicode_normalization::char::compose;
    let mut c = name.chars();
    let letter = c.next().filter(char::is_ascii_alphabetic)?;
    let mark = match c.as_str() {
        "grave" => '\u{300}',
        "acute" => '\u{301}',
        "circ" => '\u{302}',
        "tilde" => '\u{303}',
        "uml" => '\u{308}',
        "ring" => '\u{30a}',
        "caron" => '\u{30c}',
        "cedil" => '\u{327}',
        "macr" => '\u{304}',
        _ => return None,
    };
    compose(letter, mark).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(page: &str) -> String {
        tokens(page)
            .filter_map(|t| match t {
                Token::Text(t) => Some(decode(t)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn text_without_scripts_and_comments() {
        assert_eq!(
            words("<!DOCTYPE html><p>a<!-- <b>no</b> -->b<SCRIPT>if(a</b>c){}</Script >c</p>"),
            "abc"
        );
        assert_eq!(words("I <3 you & me"), "I <3 you & me");
        assert_eq!(words("a<b title='x>y'>b"), "ab");
        assert_eq!(words("a<p don't>b"), "ab");
    }

    #[test]
    fn attributes() {
        let Some(Token::Open(t)) =
            tokens("<DIV hidden =x data-a='1 class=no' Class = \"a b\" id=q>").next()
        else {
            panic!("no tag")
        };
        assert_eq!(t.name, "div");
        assert_eq!(t.attribute("class"), Some("a b"));
        assert_eq!(t.attribute("id"), Some("q"));
        assert_eq!(t.attribute("hidden"), Some("x"));
        assert_eq!(t.attribute("href"), None);
    }

    #[test]
    fn references() {
        assert_eq!(
            decode("&#7885;l&#x1ECD;&#769;run &eacute;&Ograve;&ntilde; &amp;amp;"),
            "ọlọ\u{301}run éÒñ &amp;"
        );
        assert_eq!(
            decode("&#0; &#xD800; &nope; & &;"),
            "&#0; &#xD800; &nope; & &;"
        );
        assert_eq!(decode("&éééééé;"), "&éééééé;");
    }

    #[test]
    fn broken_markup_ends() {
        for s in [
            "<",
            "</",
            "<a",
            "<a href=\"",
            "<!--",
            "<!",
            "<script>",
            "<a =>",
            "<a ==\"é",
            "</>",
            "&#",
            "<a é=é/>",
        ] {
            for t in tokens(&s.repeat(3)) {
                if let Token::Open(t) = t {
                    t.attribute("class");
                }
            }
        }
    }
}
