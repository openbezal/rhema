//! Bibles and hymnals: what is on this computer, and the button that keeps it up to date.

use rune::{El, Tx, col, row, text};

use super::super::setup::{bar, line as progress};
use super::super::widgets::{Size, Variant, button, disabled, zone, zone_header};
use super::parts::{body, group, half, note, setting};
use crate::AppState;
use crate::setup::{self, Stage};
use crate::songs;
use crate::theme::{NAVE, h, sp, ty};

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let w = half(room);
    row().gap(sp::S2).child(books(s).w(w).h(hgt)).child(updates(s, w).w(w).h(hgt))
}

fn line(key: String, name: &str, about: String, code: String) -> El {
    let t = &*NAVE;
    row()
        .key(key)
        .role("listitem")
        .label(name.to_owned())
        .min_h(h::STATE_ITEM)
        .gap(sp::S4)
        .items_center()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(name.to_owned()).font(ty::BASE_MEDIUM).color(t.ink).truncate())
                .child(note(about)),
        )
        .child(text(code).font(ty::META).color(t.mute))
}

fn books(s: &AppState) -> El {
    let bibles = s.bible().translations().into_iter().map(|c| {
        let about = s.bible().about(&c);
        let name = about.as_ref().map_or_else(|| c.as_str().to_owned(), |a| a.title.clone());
        line(format!("bible-{c}"), &name, about.map(|a| a.licence).unwrap_or_default(), c.as_str().to_owned())
    });
    let all = &s.songs.library.books;
    let mut hymnals: Vec<El> = all
        .iter()
        .map(|b| {
            let code = b.code.clone().unwrap_or_default();
            line(format!("hymnal-{code}"), &b.name, format!("{} hymns", b.songs), code)
        })
        .collect();
    if all.is_empty() {
        hymnals.push(note("No hymnals yet."));
    }
    zone("settings-hymnals")
        .child(zone_header("On this computer", None))
        .child(body("hymnal-books").child(group("Bibles", bibles)).child(group("Hymnals", hymnals)))
}

/// Everything Rhema provides, with one button.
fn from_rhema(s: &AppState, w: f32) -> El {
    let u = &s.setup;
    let mut get = button(Some(if u.busy() { "Updating…" } else { "Update" }), None, Variant::Neutral, Size::Small).key("library-update");
    get = if u.busy() { disabled(get) } else { get.on_press(setup::update) };
    let have = match &u.version {
        Some((v, date)) => format!("You have version {v}, from {}.", day(date)),
        None => "Not everything is here yet.".into(),
    };
    let mut rows = vec![setting("Bibles and hymnals", &have, get)];
    if u.stage != Stage::Rest {
        if u.total().all > 0 {
            rows.push(bar(u.total(), w - 2.0 * sp::S4));
        }
        rows.push(note(progress(u)));
    }
    rows.push(note("Brings in new Bibles, new hymns and corrections. Hymns you edited, your songs and your playlists stay as they are."));
    group("From Rhema", rows)
}

/// The hymnals alone, from a folder, when this Rhema has no library on the internet.
fn from_folder(s: &AppState) -> El {
    let u = &s.songs;
    let none = u.library.books.is_empty();
    let label = match (u.pulling, none) {
        (true, _) => "Getting them…",
        (false, true) => "Get all hymnals",
        (false, false) => "Update",
    };
    let mut get = button(Some(label), None, if none { Variant::Primary } else { Variant::Neutral }, Size::Small).key("hymnals-update");
    get = if u.pulling || !u.loaded || u.problem.is_some() { disabled(get) } else { get.on_press(songs::pull) };
    let have = match &u.library.hymnals {
        Some(v) => format!("You have version {}, from {}.", v.version, day(&v.date)),
        None => "You have not got them yet.".into(),
    };
    group(
        "From Rhema",
        [
            setting("Latest hymnals", &have, get),
            note("Brings in new hymnals, new hymns and corrections. Hymns you edited, your songs and your playlists stay as they are."),
        ],
    )
}

fn updates(s: &AppState, w: f32) -> El {
    let import = button(Some("Import…"), None, Variant::Neutral, Size::Small).key("hymnals-import").on_press(|_: &mut AppState, tx: &mut Tx| songs::choose_files(tx));
    let rhema = if s.setup.stage == Stage::Off { from_folder(s) } else { from_rhema(s, w) };
    zone("settings-hymnal-updates")
        .child(zone_header("Updates", None))
        .child(body("hymnal-updates").child(rhema).child(group("Your own", [setting("A hymn book from a file", "For a book that Rhema does not have.", import)])))
}

/// "2026-12-31" as "31 December 2026".
fn day(date: &str) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let read = || {
        let mut parts = date.splitn(3, '-');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        let month = MONTHS.get(m.parse::<usize>().ok()?.checked_sub(1)?)?;
        Some(format!("{} {month} {y}", d.parse::<u8>().ok()?))
    };
    read().unwrap_or_else(|| date.to_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates_in_words() {
        assert_eq!(super::day("2026-12-31"), "31 December 2026");
        assert_eq!(super::day("2027-01-05"), "5 January 2027");
        assert_eq!(super::day("soon"), "soon");
    }
}
