//! One song's page on CeeNaija or AfricanGospelLyrics → only its sung words.
//!
//! Many posts hold a story and a download link instead of words. When there is any doubt the
//! answer is "no words": a news paragraph must never become a song.

use std::collections::HashSet;

use super::Site;
use super::html::{Tag, Token, decode, is_void, tokens};
use crate::fold::fold;
use crate::parse::{GroupKind, cleanup, credits, heading, normalise};

/// Deeper pages are not read.
const MAX_DEPTH: usize = 256;
/// More lines than any song has.
const MAX_LINES: usize = 600;
/// A longer line is a paragraph of prose.
const PROSE_CHARS: usize = 160;
/// The same for a paragraph of one line that ends like a sentence.
const SENTENCE_CHARS: usize = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    /// A "are you a robot" page.
    BotCheck,
    /// Not a song page as Rhema knows them.
    Unreadable,
}

/// The sung words as plain text with a blank line between parts, or `None` when the page has none.
pub(super) fn words(site: Site, html: &str) -> Result<Option<String>, Problem> {
    let Some(lines) = post(site, html)? else {
        return Err(if is_bot_check(html) {
            Problem::BotCheck
        } else {
            Problem::Unreadable
        });
    };
    let after = |i: usize| lines.get(i + 1..).unwrap_or_default();
    let mut titles = (0..lines.len()).filter(|&i| lines.get(i).is_some_and(is_lyrics_title));
    Ok(match site {
        Site::LrcLib => None,
        Site::CeeNaija => titles.find_map(|i| sung(site, until_heading(after(i)))),
        // The words start the post, without a title.
        Site::AfricanGospelLyrics => sung(site, until_heading(&lines)),
    })
}

fn is_bot_check(html: &str) -> bool {
    [
        "challenge-platform",
        "cf-challenge",
        "cf-turnstile",
        "g-recaptcha",
        "h-captcha",
        "Just a moment",
    ]
    .iter()
    .any(|m| html.contains(m))
}

/// What separates a line from the one before.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Gap {
    Line,
    Paragraph,
    /// An empty line or an empty paragraph.
    Blank,
}

#[derive(Clone, Debug)]
struct Line {
    text: String,
    gap: Gap,
    heading: bool,
    /// All of it is bold.
    bold: bool,
    /// All of it is a link.
    link: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Style {
    heading: bool,
    bold: bool,
    italic: bool,
    link: bool,
    preformatted: bool,
}

struct Writer {
    site: Site,
    lines: Vec<Line>,
    now: Vec<(String, Style)>,
    gap: Gap,
}

impl Writer {
    fn text(&mut self, text: &str, style: Style) {
        let text = decode(text);
        if !style.preformatted {
            return self.now.push((text, style));
        }
        for (i, l) in text.split('\n').enumerate() {
            if i > 0 {
                self.end(Gap::Line);
            }
            self.now.push((l.to_owned(), style));
        }
    }

    /// Ends the line being written.
    fn end(&mut self, gap: Gap) {
        let mut now = std::mem::take(&mut self.now);
        let raw: String = now.iter().map(|(t, _)| t.as_str()).collect();
        if normalise(&raw).is_empty() {
            let blank = raw.contains('\u{a0}') || (gap == Gap::Line && !self.lines.is_empty());
            self.gap = self.gap.max(if blank { Gap::Blank } else { gap });
            return;
        }
        if self.site == Site::AfricanGospelLyrics {
            drop_translations(&mut now);
        }
        let text = normalise(&now.iter().map(|(t, _)| t.as_str()).collect::<String>());
        if text.is_empty() {
            self.gap = self.gap.max(gap);
            return;
        }
        let all = |is: fn(&Style) -> bool| {
            now.iter()
                .all(|(t, s)| is(s) || !t.contains(char::is_alphanumeric))
        };
        self.lines.push(Line {
            text,
            gap: self.gap,
            heading: all(|s| s.heading),
            bold: all(|s| s.bold),
            link: all(|s| s.link),
        });
        self.gap = gap;
    }
}

fn bracketed(s: &str) -> bool {
    s.starts_with('(') && s.ends_with(')')
}

/// AfricanGospelLyrics prints the meaning of each line beside it, in italics and brackets. It is
/// not sung.
fn drop_translations(now: &mut Vec<(String, Style)>) {
    let same = |a: &Style, b: &Style| (a.italic, a.bold) == (b.italic, b.bold);
    let mut runs: Vec<Vec<(String, Style)>> = Vec::new();
    for piece in now.drain(..) {
        match runs.last_mut() {
            Some(r)
                if piece.0.trim().is_empty() || r.last().is_some_and(|l| same(&l.1, &piece.1)) =>
            {
                // A space takes the style of the run it is in.
                let style = r.last().map_or(piece.1, |l| l.1);
                r.push((piece.0, style));
            }
            _ => runs.push(vec![piece]),
        }
    }
    // A bracket may stand just outside the italics it belongs to.
    for i in 1..runs.len() {
        let (before, rest) = runs.split_at_mut(i);
        let (Some(a), Some(b)) = (before.last_mut(), rest.first_mut()) else {
            continue;
        };
        let (Some(a), Some(b)) = (a.last_mut(), b.first_mut()) else {
            continue;
        };
        if !a.1.italic
            && b.1.italic
            && !b.0.trim_start().starts_with('(')
            && let Some(head) = a.0.trim_end().strip_suffix('(')
        {
            a.0 = head.to_owned();
            b.0.insert(0, '(');
        } else if a.1.italic
            && !b.1.italic
            && !a.0.trim_end().ends_with(')')
            && let Some(tail) = b.0.trim_start().strip_prefix(')')
        {
            b.0 = tail.to_owned();
            a.0.push(')');
        }
    }
    for r in &mut runs {
        let text = normalise(&r.iter().map(|(t, _)| t.as_str()).collect::<String>());
        if r.first().is_some_and(|p| p.1.italic)
            && bracketed(&text)
            && !cleanup::is_repeat_mark(&text, false)
            && heading::heading(&text, &[]).is_none()
        {
            // What stood on either side stays apart.
            *r = vec![(" ".to_owned(), Style::default())];
        }
    }
    now.extend(runs.into_iter().flatten());
}

struct Open {
    name: String,
    style: Style,
}

/// The lines of the post's own text, or `None` when the page has no post.
fn post(site: Site, html: &str) -> Result<Option<Vec<Line>>, Problem> {
    let body = match site {
        Site::LrcLib => return Ok(None),
        Site::CeeNaija => "td-post-content",
        Site::AfricanGospelLyrics => "post-content",
    };
    let mut open: Vec<Open> = Vec::new();
    let mut inside = false;
    // How deep the outermost left-out element is.
    let mut hidden: Option<usize> = None;
    let mut w = Writer {
        site,
        lines: Vec::new(),
        now: Vec::new(),
        gap: Gap::Paragraph,
    };
    for token in tokens(html) {
        let style = open.last().map(|o| o.style).unwrap_or_default();
        match token {
            Token::Text(t) if inside && hidden.is_none() => w.text(t, style),
            Token::Text(_) => {}
            Token::Open(tag) if !inside => {
                inside = classes(&tag).any(|c| c == body);
                if inside {
                    open.push(Open {
                        name: tag.name,
                        style,
                    });
                }
            }
            Token::Open(tag) => {
                if hidden.is_none() {
                    match tag.name.as_str() {
                        "br" => w.end(Gap::Line),
                        n if is_block(n) => w.end(Gap::Paragraph),
                        _ => {}
                    }
                }
                if is_void(&tag.name) {
                    continue;
                }
                // A paragraph or list item ends where the next one starts.
                if matches!(tag.name.as_str(), "p" | "li")
                    && open.len() > 1
                    && open.last().is_some_and(|o| o.name == tag.name)
                {
                    open.pop();
                    if hidden.is_some_and(|h| h > open.len()) {
                        hidden = None;
                    }
                }
                if open.len() >= MAX_DEPTH {
                    return Err(Problem::Unreadable);
                }
                let mut style = open.last().map(|o| o.style).unwrap_or_default();
                match tag.name.as_str() {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => style.heading = true,
                    "b" | "strong" => style.bold = true,
                    "i" | "em" => style.italic = true,
                    "a" => style.link = true,
                    "pre" => style.preformatted = true,
                    _ => {}
                }
                let left_out = is_left_out(&tag);
                open.push(Open {
                    name: tag.name,
                    style,
                });
                if left_out && hidden.is_none() {
                    hidden = Some(open.len());
                }
            }
            Token::Close(name) if inside => {
                let Some(at) = open.iter().rposition(|o| o.name == name) else {
                    continue;
                };
                if hidden.is_none() && is_block(&name) {
                    w.end(Gap::Paragraph);
                }
                open.truncate(at);
                if hidden.is_some_and(|h| h > open.len()) {
                    hidden = None;
                }
                if open.is_empty() {
                    break;
                }
            }
            Token::Close(_) => {}
        }
    }
    w.end(Gap::Paragraph);
    Ok(inside.then_some(w.lines))
}

fn classes<'a>(tag: &Tag<'a>) -> impl Iterator<Item = &'a str> {
    tag.attribute("class")
        .unwrap_or_default()
        .split_ascii_whitespace()
}

fn is_block(name: &str) -> bool {
    !matches!(
        name,
        "a" | "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "big"
            | "cite"
            | "code"
            | "em"
            | "font"
            | "i"
            | "img"
            | "ins"
            | "mark"
            | "q"
            | "s"
            | "small"
            | "span"
            | "strong"
            | "sub"
            | "sup"
            | "u"
            | "wbr"
    )
}

/// Menus, players, share buttons, adverts, comments and lists of other songs.
fn is_left_out(tag: &Tag) -> bool {
    const ELEMENTS: &[&str] = &[
        "aside",
        "audio",
        "button",
        "canvas",
        "dialog",
        "figcaption",
        "footer",
        "form",
        "header",
        "label",
        "math",
        "nav",
        "object",
        "select",
        "svg",
        "video",
    ];
    const CLASSES: &[&str] = &[
        "addtoany",
        "ads",
        "advert",
        "ai-viewport",
        "code-block",
        "comment",
        "csl-",
        "jp-relatedposts",
        "likes-widget",
        "lvs-",
        "pd-rating",
        "related",
        "robots-nocontent",
        "sd-",
        "share",
        "sharing",
        "social",
        "tmrp",
        "wp-block-audio",
        "wp-block-button",
        "wp-block-embed",
        "wp-block-file",
        "wp-block-jetpack",
        "wp-block-latest-posts",
        "wp-block-video",
        "wp-caption",
        "yarpp",
    ];
    ELEMENTS.contains(&tag.name.as_str())
        || classes(tag).any(|c| CLASSES.iter().any(|p| c.starts_with(p)))
        || tag.attribute("hidden").is_some()
        || tag.attribute("aria-hidden") == Some("true")
        || tag.attribute("style").is_some_and(|s| {
            let s = s.to_ascii_lowercase().replace(' ', "");
            s.contains("display:none") || s.contains("visibility:hidden")
        })
}

/// "Lyrics: Dawn Song by …", as a heading or a bold line. "Download … Mp3 & Lyrics" is not one:
/// the story follows it.
fn is_lyrics_title(line: &Line) -> bool {
    if !(line.heading || line.bold) || line.text.chars().count() > PROSE_CHARS {
        return false;
    }
    let f = fold(&line.text);
    let has = |w: &str| f.split(' ').any(|x| x == w);
    has("lyrics")
        && !["download", "mp3", "audio", "video", "stream"]
            .into_iter()
            .any(has)
        && (line.heading || f.starts_with("lyrics") || f.starts_with("song lyrics"))
}

fn part_label(text: &str) -> Option<heading::Heading> {
    heading::heading(text, &[]).filter(|h| h.label.kind != GroupKind::Lyrics)
}

/// The song ends at the next heading that does not name one of its parts.
fn until_heading(lines: &[Line]) -> &[Line] {
    let end = lines
        .iter()
        .position(|l| l.heading && part_label(&l.text).is_none())
        .unwrap_or(lines.len());
    lines.get(..end).unwrap_or_default()
}

/// Lines the sites put between or around the words.
fn is_furniture(site: Site, line: &Line) -> bool {
    let f = fold(&line.text);
    let starts = |s: &[&str]| s.iter().any(|s| f.starts_with(s));
    let has = |s: &[&str]| s.iter().any(|s| f.contains(s));
    let label = line.text.contains(':');
    f.is_empty()
        || is_lyrics_title(line)
        || credits::is_credit(&line.text)
        || starts(&[
            "download mp3",
            "download here",
            "download audio",
            "download video",
            "download song",
            "drop your comment",
            "leave a comment",
            "lyrics by",
            "lyrics courtesy",
            "lyrics provided",
            "lyrics sent",
            "lyrics submitted",
            "submitted by",
            "transcribed by",
            "translated by",
            "translation by",
            "watch the video",
            "watch video",
            "you may also like",
        ])
        || (label && starts(&["related", "read also", "see also", "also read", "also see"]))
        || has(&[
            "mp3",
            "official video",
            "official audio",
            "ceenaija",
            "africangospellyrics",
        ])
        // The title's meaning, or "(From the top)".
        || (site == Site::AfricanGospelLyrics
            && line.bold
            && bracketed(&line.text)
            && part_label(&line.text).is_none()
            && !cleanup::is_repeat_mark(&line.text, false))
}

/// "(Bridge + Refrain)" → the parts it names, in order.
fn named_parts(text: &str) -> Option<Vec<String>> {
    let inner = text.strip_prefix('(')?.strip_suffix(')')?;
    let parts: Vec<String> = inner
        .split(['+', '&', ','])
        .map(|p| format!("({})", p.trim()))
        .collect();
    (parts.len() > 1 && parts.iter().all(|p| part_label(p).is_some())).then_some(parts)
}

fn is_prose(block: &[Line]) -> bool {
    if block.iter().any(|l| l.text.chars().count() > PROSE_CHARS) {
        return true;
    }
    let [only] = block else {
        return false;
    };
    let chars = only.text.chars().count();
    let sentence = only
        .text
        .trim_end_matches(['"', '”', '’', ')', ' '])
        .ends_with(['.', '!', '?', '…']);
    let about = [
        "singer",
        "songwriter",
        "gospel artist",
        "recording artist",
        "music minister",
        "worship leader",
        "new single",
        "released",
        "this song",
    ];
    let f = fold(&only.text);
    sentence && (chars > SENTENCE_CHARS || (chars > 40 && about.iter().any(|a| f.contains(a))))
}

/// Keeps the words, or nothing when they do not look like a whole song.
fn sung(site: Site, lines: &[Line]) -> Option<String> {
    let mut kept: Vec<Line> = Vec::new();
    let mut prose = 0;
    let mut prose_first = false;
    // Lines after a paragraph of prose that follows the words.
    let mut after = None;
    // A line left out must not join the parts around it.
    let mut gap = Gap::Paragraph;
    for block in lines.chunk_by(|_, b| b.gap == Gap::Line) {
        if block.iter().all(|l| l.link) {
            gap = gap.max(Gap::Paragraph);
            continue;
        }
        let words = block.iter().filter(|l| !is_furniture(site, l));
        if is_prose(block) {
            prose += block.iter().map(|l| l.text.len()).sum::<usize>();
            if kept.is_empty() {
                prose_first = true;
            } else {
                after.get_or_insert(0);
            }
            continue;
        }
        if let Some(n) = &mut after {
            *n += words.count();
            continue;
        }
        for (i, l) in block.iter().enumerate() {
            gap = if i == 0 { gap.max(l.gap) } else { gap };
            if let Some(parts) = named_parts(&l.text) {
                kept.extend(parts.into_iter().map(|text| Line {
                    text,
                    gap: Gap::Paragraph,
                    ..l.clone()
                }));
                gap = Gap::Paragraph;
                continue;
            }
            if is_furniture(site, l) {
                continue;
            }
            kept.push(Line { gap, ..l.clone() });
            gap = Gap::Line;
        }
    }
    let count = kept
        .iter()
        .filter(|l| part_label(&l.text).is_none_or(|h| h.rest.is_some()))
        .count();
    let size: usize = kept.iter().map(|l| l.text.len()).sum();
    // CeeNaija prints nothing but words under "Lyrics:", so prose first means they are not there.
    // AfricanGospelLyrics has no such title and needs more to be sure.
    let (least, misplaced) = match site {
        Site::CeeNaija => (2, prose_first),
        _ => (4, prose > size),
    };
    // Song, prose, song: something in the middle would be missing.
    let broken = after.is_some_and(|n| n >= 4);
    if count < least || kept.len() > MAX_LINES || misplaced || broken {
        return None;
    }
    join_single_lines(&mut kept);
    Some(write(&kept))
}

/// Some posts make every line a paragraph and leave an empty one between parts.
fn join_single_lines(lines: &mut [Line]) {
    let blocks: Vec<usize> = lines
        .chunk_by(|_, b| b.gap == Gap::Line)
        .map(<[Line]>::len)
        .collect();
    let single = blocks.iter().filter(|n| **n == 1).count();
    if blocks.len() >= 6 && single * 4 >= blocks.len() * 3 {
        for l in lines.iter_mut().filter(|l| l.gap == Gap::Paragraph) {
            l.gap = Gap::Line;
        }
    }
}

/// Plain text with a blank line between parts. These sites often name only the refrain; without a
/// name of its own the verse after it would be read as more of the refrain, so when no verse on
/// the page is named, the unnamed parts become Verse 1, 2, …
fn write(lines: &[Line]) -> String {
    let blocks: Vec<&[Line]> = lines.chunk_by(|_, b| b.gap == Gap::Line).collect();
    let label = |l: &Line| part_label(&l.text);
    let labels: Vec<GroupKind> = lines
        .iter()
        .filter_map(label)
        .map(|h| h.label.kind)
        .collect();
    let name_verses = !labels.is_empty() && !labels.contains(&GroupKind::Verse);
    let mut known: HashSet<String> = HashSet::new();
    // The last block was only a name, and its words come next.
    let mut waiting = false;
    let mut verses = 0;
    let mut out = String::new();
    for block in blocks {
        if !out.is_empty() {
            out.push('\n');
        }
        match block.first().and_then(label) {
            Some(h) => {
                let only_name = block.len() == 1 && h.rest.is_none();
                waiting = only_name && !known.contains(&h.label.name);
                known.insert(h.label.name);
            }
            None if name_verses && !waiting => {
                verses += 1;
                out.push_str(&format!("[Verse {verses}]\n"));
            }
            None => waiting = false,
        }
        for l in block {
            out.push_str(&l.text);
            out.push('\n');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{ParseOptions, name_parts};

    const CEE: &str = include_str!("fixtures/ceenaija-words.html");
    const NONE: &str = include_str!("fixtures/ceenaija-no-words.html");
    const AGL: &str = include_str!("fixtures/africangospellyrics-words.html");

    fn cee(body: &str) -> Option<String> {
        let page = format!(r#"<div class="td-post-content"><h3>Lyrics</h3>{body}</div>"#);
        words(Site::CeeNaija, &page).unwrap()
    }

    fn agl(body: &str) -> Option<String> {
        let page = format!(r#"<div class="post-content">{body}</div>"#);
        words(Site::AfricanGospelLyrics, &page).unwrap()
    }

    #[test]
    fn ceenaija_gives_only_the_words() {
        let w = words(Site::CeeNaija, CEE).unwrap().unwrap();
        assert_eq!(
            w,
            "[Verse 1]\nÒwúrọ̀ tuntun ti dé o\nẸ jẹ\u{301} ká dìde kọrin\nLantern on the garden wall\n\n\
             Chorus:\nPaper boats, paper boats\nCarry the morning to me\n\n\
             [Verse 2]\nKettle sings at half past nine\nSeven spoons are keeping time\n\n\
             Chorus"
        );
        let p = name_parts(&w, &ParseOptions::lines(2));
        let names: Vec<_> = p.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["Verse 1", "Chorus", "Verse 2"]);
        assert_eq!(p.order, [0, 1, 2, 1]);
    }

    #[test]
    fn africangospellyrics_leaves_out_the_translation() {
        let w = words(Site::AfricanGospelLyrics, AGL).unwrap().unwrap();
        assert_eq!(
            w,
            "Refrain:\nMabata ya leso\nTembea nami, tembea (Repeat)\n\n\
             [Verse 1]\nTaa ukutani (taa, taa)\nVijiko saba\nBirika linaimba (x2)\n\n\
             (Refrain)\n\n\
             [Verse 2]\nSaa tatu na nusu\nBustani imelala\n\n\
             Bridge:\nKiatu kimoja\n\n(Refrain)\n\n(Bridge)"
        );
        let p = name_parts(&w, &ParseOptions::lines(2));
        assert_eq!(p.printed, [0, 1, 0, 2, 3, 0, 3]);
    }

    #[test]
    fn a_page_without_words_gives_none() {
        assert_eq!(words(Site::CeeNaija, NONE), Ok(None));
        let story = "<p>The group sang in a shed that was painted green, and four people came to \
                     listen before the rain began.</p>";
        assert_eq!(cee(&story.repeat(8)), None);
        assert_eq!(agl(&story.repeat(8)), None);
        // No "Lyrics:" title: what is there could be anything.
        let bare = r#"<div class="td-post-content"><p>a<br>b<br>c<br>d<br>e</p></div>"#;
        assert_eq!(words(Site::CeeNaija, bare), Ok(None));
        assert_eq!(cee("<ul><li><a>a</a></li><li><a>b</a></li></ul>"), None);
    }

    #[test]
    fn prose_among_the_words() {
        let story = format!("<p>{}.</p>", "long story ".repeat(12));
        let song = "<p>Tin roof<br>Rain drum<br>Wet shoes<br>Warm soup</p>";
        assert_eq!(cee(&format!("{story}{song}")), None);
        assert!(
            !cee(&format!("{song}{song}{story}<p>Bye</p>"))
                .unwrap()
                .contains("Bye")
        );
        assert_eq!(
            cee(&format!("{song}{story}{song}")),
            None,
            "the middle would be missing"
        );
    }

    #[test]
    fn other_layouts() {
        // Every line a paragraph, an empty one between parts.
        let lines = "<p>a one</p><p>a two</p><p>&nbsp;</p><p>b one</p><p>b two</p><p>b three</p><p>&nbsp;</p><p>c</p>";
        assert_eq!(
            cee(lines).as_deref(),
            Some("a one\na two\n\nb one\nb two\nb three\n\nc")
        );
        // A hymn in a table, with double breaks.
        let table = "<table><tr><td>1. a<br>b<br><br>2. c<br/>d</td></tr></table>";
        assert_eq!(cee(table).as_deref(), Some("1. a\nb\n\n2. c\nd"));
        // Names in their own paragraph or heading.
        let named =
            "<h4>Verse 1</h4><p>a<br>b</p><h4>Chorus</h4><p>c<br>d</p><h4>About them</h4><p>x</p>";
        assert_eq!(
            cee(named).as_deref(),
            Some("Verse 1\n\na\nb\n\nChorus\n\nc\nd")
        );
        assert_eq!(cee("<pre>a\nb\n\nc</pre>").as_deref(), Some("a\nb\n\nc"));
        assert_eq!(
            cee("<p>a<p>b <span hidden>x</span>c<p style='display: none'>x<p>d").as_deref(),
            Some("a\n\nb c\n\nd")
        );
    }

    #[test]
    fn hostile_pages_neither_panic_nor_hang() {
        let start = std::time::Instant::now();
        let open = r#"<div class="post-content">"#;
        for bit in [
            "<div>",
            "</div>",
            "<",
            "&",
            "<p",
            "<a href=\"",
            "<!--",
            "<script>",
            "</script",
            "&#x",
            "<p>é",
            "(",
            "<em>(",
            "<br>",
            "\u{0}",
            "<b>x</b><br>",
            "\u{301}",
            "a",
            "<svg>",
            "[",
        ] {
            let page = format!("{open}{}", bit.repeat(800_000 / bit.len()));
            for site in [Site::CeeNaija, Site::AfricanGospelLyrics] {
                let _ = words(site, &page);
                let _ = words(site, &page.replace("post-", "td-post-"));
            }
        }
        assert!(start.elapsed().as_secs() < 60);
        // Cut anywhere.
        for i in (0..AGL.len()).filter(|i| AGL.is_char_boundary(*i)) {
            let _ = words(Site::AfricanGospelLyrics, &AGL[..i]);
        }
        let deep = format!("{open}{}", "<div>".repeat(300));
        assert_eq!(
            words(Site::AfricanGospelLyrics, &deep),
            Err(Problem::Unreadable)
        );
    }
}
