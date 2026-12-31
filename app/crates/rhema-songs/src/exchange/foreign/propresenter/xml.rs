//! ProPresenter 4 to 6. Version 6 names its lists with an attribute, `<array
//! rvXMLIvarName="slides">`, where 4 and 5 write `<slides>`; the rest is much the same.

use base64::Engine;
use base64::alphabet::STANDARD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use roxmltree::{Document, Node, ParsingOptions};

use super::super::super::openlyrics::too_deep;
use super::{
    Group, Incoming, MAX_DOCUMENT, Presentation, ReadOptions, SkipReason, copyright, id, normalise,
    rtf, slide, unreadable,
};

const ROOT: &str = "RVPresentationDocument";
/// Every slide carries its fonts, shadows and strokes as elements.
const MAX_NODES: u32 = 300_000;

const BASE64: GeneralPurpose = GeneralPurpose::new(
    &STANDARD,
    GeneralPurposeConfig::new()
        .with_decode_allow_trailing_bits(true)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// Whether XML is a ProPresenter 4 to 6 document.
pub fn is_xml(xml: &str) -> bool {
    let mut rest = xml.trim_start();
    loop {
        let end = if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else {
            break;
        };
        let Some((_, after)) = rest.split_once(end) else {
            return false;
        };
        rest = after.trim_start();
    }
    rest.strip_prefix('<')
        .and_then(|r| r.strip_prefix(ROOT))
        .is_some_and(|r| r.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/')))
}

/// Whether this is the list or text called `name`.
fn named(n: &Node<'_, '_>, name: &str) -> bool {
    n.has_tag_name(name) || n.attribute("rvXMLIvarName") == Some(name)
}

/// Elements called `item` in the list called `name`.
fn items<'a, 'i>(n: Node<'a, 'i>, name: &str, item: &str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children()
        .filter(move |c| named(c, name))
        .flat_map(|l| l.children())
        .filter(move |c| c.has_tag_name(item))
}

fn unpack(s: &str) -> Option<Vec<u8>> {
    let s: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    BASE64.decode(s).ok()
}

/// The words of one text box.
fn words(text: Node<'_, '_>) -> Option<String> {
    let value = |name: &str| {
        let inside = || text.children().find(|c| named(c, name))?.text();
        text.attribute(name).or_else(inside)
    };
    let rich = value("RTFData")
        .and_then(unpack)
        .and_then(|b| rtf::words(&b));
    rich.or_else(|| String::from_utf8(unpack(value("PlainText")?)?).ok())
}

fn slide_words(display: Node<'_, '_>) -> Option<String> {
    slide(items(display, "displayElements", "RVTextElement").filter_map(words))
}

fn groups(root: Node<'_, '_>) -> Vec<Group> {
    let mut out: Vec<Group> = items(root, "groups", "RVSlideGrouping")
        .map(|g| Group {
            id: id(g.attribute("uuid").unwrap_or_default()),
            name: g.attribute("name").unwrap_or_default().to_owned(),
            slides: items(g, "slides", "RVDisplaySlide")
                .filter_map(slide_words)
                .collect(),
        })
        .collect();
    if !out.is_empty() {
        return out;
    }
    // Version 4 has no groups, only a label on a slide. A slide without one goes on with the part
    // before it; the first words of a part again are that part sung again.
    for s in items(root, "slides", "RVDisplaySlide") {
        let Some(words) = slide_words(s) else {
            continue;
        };
        let name = normalise(s.attribute("label").unwrap_or_default());
        match out.last_mut() {
            Some(g)
                if name.is_empty()
                    || (name.eq_ignore_ascii_case(&g.name) && g.slides.first() != Some(&words)) =>
            {
                g.slides.push(words);
            }
            _ => out.push(Group {
                id: String::new(),
                name,
                slides: vec![words],
            }),
        }
    }
    out
}

/// Group ids of the arrangement in use.
fn order(root: Node<'_, '_>) -> Vec<String> {
    let chosen = id(root.attribute("selectedArrangementID").unwrap_or_default());
    if chosen.is_empty() {
        return Vec::new();
    }
    items(root, "arrangements", "RVSongArrangement")
        .find(|a| a.attribute("uuid").is_some_and(|u| id(u) == chosen))
        .into_iter()
        .flat_map(|a| a.children())
        .filter(|c| named(c, "groupIDs"))
        .flat_map(|l| l.children())
        .filter(Node::is_element)
        // Version 5 keeps the text of a string in an attribute.
        .filter_map(|c| {
            c.attribute("serialization-native-value")
                .or_else(|| c.text())
        })
        .map(id)
        .collect()
}

pub fn read(
    xml: &str,
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    if xml.len() > MAX_DOCUMENT {
        return Err(SkipReason::TooLarge);
    }
    if too_deep(xml) {
        return Err(SkipReason::Unreadable("it is nested too deeply".into()));
    }
    // No DTD, so no entity can be declared.
    let xml_options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: MAX_NODES,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(xml.trim_start(), xml_options).map_err(unreadable)?;
    let root = doc.root_element();
    if !root.has_tag_name(ROOT) {
        return Err(SkipReason::UnknownFormat);
    }
    let get = |name: &str| {
        let v = normalise(root.attribute(name)?);
        (!v.is_empty() && v != "0").then_some(v)
    };
    let all = |names: &[&str]| -> Vec<String> { names.iter().filter_map(|n| get(n)).collect() };
    let publisher = get("CCLIPublisher");
    let year = get("CCLICopyrightYear").map(|y| copyright(&y, publisher.as_deref()));
    Presentation {
        titles: all(&["CCLISongTitle"]),
        writers: all(&["CCLIAuthor", "author"]),
        singers: all(&["CCLIArtistCredits", "artist"]),
        copyright: get("CCLICopyrightInfo").or(year),
        ccli_number: get("CCLISongNumber").or_else(|| get("CCLILicenseNumber")),
        publisher,
        groups: groups(root),
        order: order(root),
    }
    .add(name, options, out)
}
