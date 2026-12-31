//! Hymnals: the books Rhema provides, and the button that gets them and keeps them up to date.

use rune::{El, Tx, col, row, text};

use super::super::widgets::{Size, Variant, button, disabled, zone, zone_header};
use super::parts::{body, group, half, note, setting};
use crate::AppState;
use crate::songs;
use crate::theme::{NAVE, h, sp, ty};

pub fn view(s: &AppState, room: f32, hgt: f32) -> El {
    let w = half(room);
    row().gap(sp::S2).child(books(s).w(w).h(hgt)).child(updates(s).w(w).h(hgt))
}

fn books(s: &AppState) -> El {
    let t = &*NAVE;
    let all = &s.songs.library.books;
    let mut list = body("hymnal-books").gap(sp::S3);
    if all.is_empty() {
        list = list.child(note("No hymnals yet."));
    }
    for b in all {
        let code = b.code.clone().unwrap_or_default();
        list = list.child(
            row()
                .key(format!("hymnal-{code}"))
                .role("listitem")
                .label(b.name.clone())
                .min_h(h::STATE_ITEM)
                .gap(sp::S4)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(text(b.name.clone()).font(ty::BASE_MEDIUM).color(t.ink).truncate())
                        .child(note(format!("{} hymns", b.songs))),
                )
                .child(text(code).font(ty::META).color(t.mute)),
        );
    }
    zone("settings-hymnals").child(zone_header("Hymnals", Some(all.len()))).child(list)
}

fn updates(s: &AppState) -> El {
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
    let import = button(Some("Import…"), None, Variant::Neutral, Size::Small).key("hymnals-import").on_press(|_: &mut AppState, tx: &mut Tx| songs::choose_files(tx));
    zone("settings-hymnal-updates").child(zone_header("Updates", None)).child(
        body("hymnal-updates")
            .child(group(
                "From Rhema",
                [
                    setting("Latest hymnals", &have, get),
                    note("Brings in new hymnals, new hymns and corrections. Hymns you edited, your songs and your playlists stay as they are."),
                ],
            ))
            .child(group("Your own", [setting("A hymn book from a file", "For a book that Rhema does not have.", import)])),
    )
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
