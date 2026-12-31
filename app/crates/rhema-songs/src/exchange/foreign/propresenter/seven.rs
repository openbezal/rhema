//! ProPresenter 7 and later: one `rv.data.Presentation` protocol buffer message. Field numbers are
//! from github.com/greyshirtguy/ProPresenter7-Proto (MIT). Only the fields named here are read.

use std::collections::HashMap;

use super::{
    Group, Incoming, MAX_DOCUMENT, MAX_WORDS, Presentation, ReadOptions, SkipReason, copyright, id,
    rtf, slide,
};

// Fields of `Presentation`.
const NAME: u32 = 3;
const SELECTED_ARRANGEMENT: u32 = 10;
const ARRANGEMENTS: u32 = 11;
const CUE_GROUPS: u32 = 12;
const CUES: u32 = 13;
const CCLI: u32 = 14;
/// From a `Cue` through action, slide, presentation slide, base slide, element, graphics element
/// and text to its Rich Text.
const RICH_TEXT: [u32; 8] = [10, 23, 2, 1, 1, 1, 13, 5];

#[derive(Clone, Copy)]
enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
    /// Four or eight bytes; none of them is needed here.
    Fixed,
}

/// The message is cut off or is not a protocol buffer.
struct Broken;

impl From<Broken> for SkipReason {
    fn from(_: Broken) -> Self {
        Self::Unreadable("the ProPresenter file is damaged".into())
    }
}

fn varint(rest: &mut &[u8]) -> Result<u64, Broken> {
    let mut value = 0_u64;
    for shift in (0..64).step_by(7) {
        let (&b, after) = rest.split_first().ok_or(Broken)?;
        *rest = after;
        value |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Ok(value);
        }
    }
    Err(Broken)
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], Broken> {
    let (head, after) = rest.split_at_checked(n).ok_or(Broken)?;
    *rest = after;
    Ok(head)
}

fn field<'a>(rest: &mut &'a [u8]) -> Result<(u32, Value<'a>), Broken> {
    let key = u32::try_from(varint(rest)?).map_err(|_| Broken)?;
    let value = match key & 7 {
        0 => Value::Number(varint(rest)?),
        1 => take(rest, 8).map(|_| Value::Fixed)?,
        2 => {
            let n = usize::try_from(varint(rest)?).map_err(|_| Broken)?;
            Value::Bytes(take(rest, n)?)
        }
        5 => take(rest, 4).map(|_| Value::Fixed)?,
        _ => return Err(Broken),
    };
    match key >> 3 {
        0 => Err(Broken),
        number => Ok((number, value)),
    }
}

/// The fields of one message, ending after the first broken one.
fn fields(message: &[u8]) -> impl Iterator<Item = Result<(u32, Value<'_>), Broken>> {
    let mut rest = message;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let f = field(&mut rest);
        if f.is_err() {
            rest = &[];
        }
        Some(f)
    })
}

/// Every value at the end of `path`, in order.
fn at<'a>(message: &'a [u8], path: &[u32]) -> Result<Vec<&'a [u8]>, Broken> {
    let mut found = vec![message];
    for number in path {
        let mut deeper = Vec::new();
        for m in found {
            for f in fields(m) {
                if let (n, Value::Bytes(b)) = f?
                    && n == *number
                {
                    deeper.push(b);
                }
            }
        }
        found = deeper;
    }
    Ok(found)
}

fn string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The last one wins, as in every protocol buffer reader.
fn text(message: &[u8], path: &[u32]) -> Result<String, Broken> {
    Ok(string(at(message, path)?.pop().unwrap_or_default()))
}

/// Whether field 1 of `message` is a `UUID` message.
fn has_id(message: &[u8]) -> bool {
    at(message, &[1, 1]).is_ok_and(|ids| match ids.as_slice() {
        [u] => u.len() <= 64 && u.contains(&b'-') && u.iter().all(u8::is_ascii_graphic),
        _ => false,
    })
}

/// Whether bytes that are not text are a ProPresenter 7 document: all of it reads, every field known
/// here has its own type, and there are groups and cues, each with an id.
pub fn is_seven(bytes: &[u8]) -> bool {
    let (mut groups, mut cues) = (false, false);
    for f in fields(bytes) {
        let Ok((number, value)) = f else {
            return false;
        };
        let fits = match (number, value) {
            (NAME | 6 | 7 | 22, Value::Bytes(b)) => std::str::from_utf8(b).is_ok(),
            (CUE_GROUPS, Value::Bytes(b)) => {
                groups = true;
                at(b, &[1]).is_ok_and(|g| matches!(g.as_slice(), [g] if has_id(g)))
            }
            (CUES, Value::Bytes(b)) => {
                cues = true;
                has_id(b)
            }
            (1..=15 | 17 | 18 | 21 | 23, Value::Bytes(_))
            | (19, Value::Number(_))
            | (20, Value::Fixed) => true,
            (1..=15 | 17..=23, _) => false,
            // Left for fields of later versions.
            (n, _) => n < 1_000,
        };
        if !fits {
            return false;
        }
    }
    groups && cues
}

fn credits(ccli: &[u8], p: &mut Presentation) -> Result<(), Broken> {
    let mut year = 0;
    for f in fields(ccli) {
        match f? {
            (1, Value::Bytes(b)) => p.writers = vec![string(b)],
            (2, Value::Bytes(b)) => p.singers = vec![string(b)],
            (3, Value::Bytes(b)) => p.titles.insert(0, string(b)),
            (4, Value::Bytes(b)) => p.publisher = Some(string(b)).filter(|s| !s.trim().is_empty()),
            (5, Value::Number(n)) => year = n,
            (6, Value::Number(n)) => p.ccli_number = Some(n.to_string()),
            _ => {}
        }
    }
    p.copyright = (year != 0).then(|| copyright(&year.to_string(), p.publisher.as_deref()));
    Ok(())
}

pub fn read(
    bytes: &[u8],
    name: &str,
    options: &ReadOptions,
    out: &mut Incoming,
) -> Result<(), SkipReason> {
    if bytes.len() > MAX_DOCUMENT {
        return Err(SkipReason::TooLarge);
    }
    let mut p = Presentation {
        titles: vec![text(bytes, &[NAME])?],
        ..Presentation::default()
    };
    if let Some(ccli) = at(bytes, &[CCLI])?.pop() {
        credits(ccli, &mut p)?;
    }
    let mut cues: HashMap<String, String> = HashMap::new();
    for cue in at(bytes, &[CUES])? {
        let boxes = at(cue, &RICH_TEXT)?;
        if let Some(words) = slide(boxes.into_iter().filter_map(rtf::words)) {
            cues.insert(id(&text(cue, &[1, 1])?), words);
        }
    }
    // Many groups may point at one long cue.
    let mut size = 0;
    for g in at(bytes, &[CUE_GROUPS])? {
        let mut group = Group {
            id: id(&text(g, &[1, 1, 1])?),
            name: text(g, &[1, 2])?,
            slides: Vec::new(),
        };
        for cue in at(g, &[2, 1])? {
            let Some(words) = cues.get(&id(&string(cue))) else {
                continue;
            };
            size += words.len();
            if size > MAX_WORDS {
                return Err(SkipReason::TooLarge);
            }
            group.slides.push(words.clone());
        }
        p.groups.push(group);
    }
    let chosen = id(&text(bytes, &[SELECTED_ARRANGEMENT, 1])?);
    if !chosen.is_empty() {
        for a in at(bytes, &[ARRANGEMENTS])? {
            if id(&text(a, &[1, 1])?) == chosen {
                let groups = at(a, &[3, 1])?;
                p.order = groups.into_iter().map(|g| id(&string(g))).collect();
                break;
            }
        }
    }
    p.add(name, options, out)
}
