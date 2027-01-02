//! Column 1: the Playlist and the Songs list.

use rhema_songs::model::Library;
use rhema_songs::search::{Hit, Marked, Matched, PAGE, Shelf};
use rune::{El, ScrollSpec, Span, col, icon, rich, row, text, text_input};

use super::super::set_hover;
use super::super::widgets::{Size, Variant, button, field_end, choice, disabled, grow, menu, segments, zone, zone_header};
use super::{field, note, small};
use crate::songs::{self, Menu, NAME_KEY, Row, SEARCH_KEY, SongRequest, ask};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

fn tool(key: String, glyph: &'static rune::Icon, label: &'static str) -> El {
    button(None, Some(glyph), Variant::Quiet, Size::Small).key(key).label(label).help(label)
}

pub fn playlist(s: &AppState, width: f32) -> El {
    let t = &*NAVE;
    let u = &s.songs;
    let list = u.library.playlist.as_ref();
    let mut header = zone_header("Playlist", None);
    if let Some(p) = list {
        header = header.child(
            row()
                .key("playlist-picker")
                .role("button")
                .label(format!("Showing {}. Choose playlist", p.info.name))
                .focusable(true)
                .h(h::BUTTON_SMALL)
                .px(6.0)
                .gap(sp::S1)
                .radius(r::SM)
                .shrink()
                .min_w(0.0)
                .items_center()
                .hover_fill(t.well)
                .child(text(p.info.name.clone()).font(ty::META).color(t.mute).shrink().truncate())
                .child(icon(&icons::DOWN, sp::ICON).color(t.mute))
                .on_press(|s: &mut AppState| toggle(s, Menu::Playlists)),
        );
    }
    let mut new = tool("new-playlist".into(), &icons::PLUS, "New playlist").on_press(|s: &mut AppState, tx: &mut rune::Tx| songs::start_naming(s, None, tx));
    if u.problem.is_some() || !u.loaded {
        new = disabled(new);
    }
    let mut z = zone("playlist").grow(1.0).flex_basis(0.0).child(header.child(grow()).child(new));
    if let Some(n) = &u.naming {
        let hint = if n.id.is_some() { "New name" } else { "Name, like Sunday 9am" };
        z = z.child(
            field(
                NAME_KEY,
                "Playlist name",
                &n.edit,
                hint,
                |s| match &mut s.songs.naming {
                    Some(n) => &mut n.edit,
                    None => &mut s.songs.spare,
                },
                songs::finish_naming,
            )
            .mx(sp::S4)
            .mb(sp::S2),
        );
    }
    z = if u.rows.is_empty() {
        let words = if list.is_some() { "Add songs with the + beside them in the Songs list." } else { "Line up today's songs in a playlist." };
        let mut empty = col().px(sp::S4).gap(sp::S3).items_start().child(note(words));
        if list.is_none() && u.naming.is_none() && u.problem.is_none() && u.loaded {
            empty = empty.child(small("first-playlist", "New playlist").on_press(|s: &mut AppState, tx: &mut rune::Tx| songs::start_naming(s, None, tx)));
        }
        z.child(empty)
    } else {
        let last = u.rows.len() - 1;
        z.child(
            col()
                .key("playlist-rows")
                .grow(1.0)
                .min_h(0.0)
                .px(sp::S2)
                .pb(sp::S2)
                .scroll(ScrollSpec::default())
                .children(u.rows.iter().enumerate().map(|(i, r)| entry(s, i, r, i == last))),
        )
    };
    if u.menu == Some(Menu::Playlists) { z.child(playlists(s, width)) } else { z }
}

fn toggle(s: &mut AppState, m: Menu) {
    s.songs.menu = if s.songs.menu == Some(m) { None } else { Some(m) };
}

fn playlists(s: &AppState, width: f32) -> El {
    let shown = s.songs.library.playlist.as_ref().map(|p| p.info.id);
    let mut m = menu("playlist-menu").absolute(sp::S2, sp::ZONE_HEADER - sp::S1).w(width - 2.0 * sp::S2);
    for p in &s.songs.library.playlists {
        let id = p.id;
        m = m.child(choice(format!("playlist-{id}"), "menuitemradio", &p.name, None, shown == Some(id)).on_press(move |s: &mut AppState| {
            s.songs.menu = None;
            if songs::may_leave(s) {
                s.songs.open = None;
                s.songs.text = None;
                s.songs.mode = songs::Mode::Show;
                ask(s, SongRequest::ShowPlaylist(id));
            }
        }));
    }
    m = m.child(choice("playlist-new".into(), "menuitem", "New playlist…", None, false).on_press(|s: &mut AppState, tx: &mut rune::Tx| songs::start_naming(s, None, tx)));
    if let Some(id) = shown {
        m = m
            .child(choice("playlist-rename".into(), "menuitem", "Rename…", None, false).on_press(move |s: &mut AppState, tx: &mut rune::Tx| songs::start_naming(s, Some(id), tx)))
            .child(choice("playlist-delete".into(), "menuitem", "Delete this playlist…", None, false).on_press(move |s: &mut AppState| {
                s.songs.menu = None;
                s.songs.ask = Some(songs::Ask::DeletePlaylist(id));
            }));
    }
    m.on_escape(|s: &mut AppState, _: &mut rune::Tx| s.songs.menu = None)
}

fn entry(s: &AppState, at: usize, r: &Row, last: bool) -> El {
    let t = &*NAVE;
    let id = r.entry;
    let key = format!("entry-{id}");
    let live = songs::live_key(s).is_some_and(|k| songs::is_in(k, id));
    let staged = s.core.songs.preview.as_ref().is_some_and(|k| songs::is_in(k, id));
    let hovered = s.ui.hovered.as_deref() == Some(key.as_str());
    let mut line = row()
        .key(key.clone())
        .role("listitem")
        .label(format!("{}. {}", at + 1, r.title))
        .gap(sp::S2)
        .px(sp::S2)
        .py(sp::S2)
        .radius(r::MD)
        .items_center()
        .child(text((at + 1).to_string()).font(ty::META).color(t.mute).w(16.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(r.title.clone()).font(ty::BASE_STRONG).color(t.ink).truncate())
                .child(text(r.detail.clone()).font(ty::META).color(t.mute).truncate()),
        );
    if hovered {
        // Moving never changes what is on screen, and Next follows the new order (SONG-48).
        let mv = |key: &str, glyph, label, to: Option<usize>| {
            let b = tool(format!("{key}-{id}"), glyph, label);
            match to {
                Some(to) => b.on_press(move |s: &mut AppState| ask(s, SongRequest::MoveEntry(id, to))),
                None => disabled(b),
            }
        };
        line = line.child(
            row()
                .child(mv("entry-up", &icons::UP, "Move up", at.checked_sub(1)))
                .child(mv("entry-down", &icons::DOWN, "Move down", (!last).then_some(at + 1)))
                .child(tool(format!("entry-remove-{id}"), &icons::X, "Remove from the playlist").on_press(move |s: &mut AppState| ask(s, SongRequest::RemoveEntry(id)))),
        );
    } else if live {
        line = line.child(if s.core.on_air { text("On air").color(t.live_text) } else { text("LIVE is off").color(t.mute) }.font(ty::META_STRONG));
    } else if let Some(n) = &r.hymn {
        line = line.child(text(n.clone()).font(ty::META).color(t.mute));
    }
    line = if live && s.core.on_air {
        line.fill(t.live_tint)
    } else if live || staged {
        line.fill(t.sel)
    } else {
        line.hover_fill(t.zone2)
    };
    line.on_press(move |s: &mut AppState| {
        songs::pick_row(s, id);
    })
    .on_double_press(move |s: &mut AppState| songs::present_row(s, id))
    .on_hover_change(move |s: &mut AppState, on: bool, _: &mut rune::Tx| set_hover(s, &key, on))
}

pub fn songs(s: &AppState) -> El {
    let t = &*NAVE;
    let u = &s.songs;
    let z = zone("songs").grow(1.2).flex_basis(0.0);
    if let Some(why) = &u.problem {
        return z.child(zone_header("Songs", None)).child(col().px(sp::S4).child(text(why.clone()).font(ty::BASE).color(t.warn).wrap()));
    }
    let hymnals = u.shelf() == Shelf::Hymnals;
    let switch = segments("song-shelf", "Songs or hymnals", &["Songs", "Hymnals"], Some(hymnals as usize), |s, i| songs::show_shelf(s, if i == 0 { Shelf::Songs } else { Shelf::Hymnals })).w(156.0);
    let count = u.library.index.count(u.shelf());
    let mut header = zone_header("", None).child(switch);
    if count > 0 {
        header = header.child(text(count.to_string()).font(ty::BASE_MEDIUM).color(t.mute));
    }
    header = header.child(grow());
    if !hymnals {
        header = header.child(tool("new-song".into(), &icons::PLUS, "New song").on_press(songs::paste_words));
    }
    let search = row().h(h::BUTTON).mx(sp::S4).mb(sp::S2).px(sp::S3).gap(sp::S2).radius(r::MD).fill(t.well).items_center().child(icon(&icons::SEARCH, sp::ICON).color(t.mute)).child(
        text_input(&u.search, ty::BASE_MEDIUM)
            .key(SEARCH_KEY)
            .label(if hymnals { "Search hymnals" } else { "Search songs" })
            .single_line()
            .placeholder("Title, number or words", t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| &mut s.songs.search)
            .on_submit(|s: &mut AppState, tx: &mut rune::Tx| {
                // Enter opens the best match, even before the list has caught up.
                songs::search_now(s);
                if songs::shows_books(s) {
                    return;
                }
                if let Some(id) = s.songs.page.hits.first().map(|h| h.song) {
                    songs::open(s, id);
                    tx.blur();
                }
            }),
    ).child(field_end("song-search-clear", !u.search.text.is_empty(), "/", |s: &mut AppState, tx: &mut rune::Tx| {
        s.songs.search.clear();
        tx.focus(SEARCH_KEY, true);
    }));
    let hits = &u.page.hits;
    let list = if songs::shows_books(s) && !u.library.books.is_empty() {
        col().key("book-list").grow(1.0).min_h(0.0).px(sp::S2).scroll(ScrollSpec::default()).children(u.library.books.iter().map(book))
    } else if hymnals && count == 0 {
        let words = if u.loaded { "Get every hymnal Rhema has with one click. Updates are in Settings, under Bibles and hymnals." } else { "Opening your hymnals…" };
        col().grow(1.0).px(sp::S4).child(note(words))
    } else if count == 0 && u.search.text.trim().is_empty() {
        let words = if u.loaded { "Find a song online, paste its words, or import files to start your library." } else { "Opening your songs…" };
        col().grow(1.0).px(sp::S4).child(note(words))
    } else if hits.is_empty() {
        let typed = u.search.text.trim();
        let mut none = col().grow(1.0).px(sp::S4).gap(sp::S3).items_start();
        none = if hymnals {
            none.child(note(format!("No hymns match \u{201c}{typed}\u{201d}. Try the number, or fewer words.")))
        } else {
            none.child(note(format!("No songs match \u{201c}{typed}\u{201d}. Try fewer words, or Find online.")))
        };
        if !hymnals && !u.library.books.is_empty() {
            none = none.child(small("look-in-hymnals", "Look in Hymnals").on_press(|s: &mut AppState| songs::show_shelf(s, Shelf::Hymnals)));
        }
        none
    } else {
        let mut l = col().key("song-list").grow(1.0).min_h(0.0).px(sp::S2).scroll(ScrollSpec::default()).children(hits.iter().map(|h| hit(s, h)));
        if u.page.total > hits.len() {
            l = l.child(row().px(sp::S2).py(sp::S2).child(
                button(Some("Show more"), None, Variant::Quiet, Size::Small).key("more-songs").on_press(|s: &mut AppState| s.songs.listed = s.songs.listed.max(PAGE) + 2 * PAGE),
            ));
        }
        l
    };
    let mut foot = row().px(sp::S4).pt(sp::S2).pb(sp::S4).gap(sp::S1);
    if hymnals {
        let mut z = z.child(header).child(search);
        if let Some(b) = u.book.and_then(|id| u.library.books.iter().find(|b| b.id == id)) {
            z = z.child(back(b));
        }
        // Updating is in Settings; before the first time the button is here, where they are missed.
        if count == 0 {
            let get = button(Some(if u.pulling { "Getting hymnals…" } else { "Get all hymnals" }), None, Variant::Primary, Size::Small).key("pull-hymnals").grow(1.0).justify_center();
            foot = foot.child(if u.pulling || !u.loaded { disabled(get) } else { get.on_press(songs::pull) });
            return z.child(list).child(foot);
        }
        return z.child(list.mb(sp::S2));
    }
    foot = foot
        .child(foot_button("find-online-open", "Find online").on_press(songs::open_find))
        .child(foot_button("paste-words", "Paste words").on_press(songs::paste_words))
        .child(foot_button("import-songs", "Import").on_press(songs::open_import));
    z.child(header).child(search).child(list).child(foot)
}

/// One hymnal in the list of books.
fn book(b: &Library) -> El {
    let t = &*NAVE;
    let id = b.id;
    let mut line = row()
        .key(format!("book-{}", b.code.as_deref().unwrap_or_default()))
        .role("listitem")
        .label(b.name.clone())
        .focusable(true)
        .gap(sp::S2)
        .px(sp::S2)
        .py(6.0)
        .min_h(48.0)
        .radius(r::MD)
        .items_center()
        .hover_fill(t.zone2)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(text(b.name.clone()).font(ty::BASE_STRONG).color(t.ink).truncate())
                .child(text(format!("{} hymns", b.songs)).font(ty::META).color(t.mute).truncate()),
        );
    if let Some(code) = &b.code {
        line = line.child(text(code.clone()).font(ty::META).color(t.mute));
    }
    line.on_press(move |s: &mut AppState| songs::open_book(s, Some(id)))
}

/// The hymnal that is open; a click goes back to all of them.
fn back(b: &Library) -> El {
    let t = &*NAVE;
    row()
        .key("all-hymnals")
        .role("button")
        .label("All hymnals")
        .help("All hymnals")
        .focusable(true)
        .mx(sp::S2)
        .px(sp::S2)
        .h(h::BUTTON_SMALL)
        .gap(sp::S1)
        .radius(r::SM)
        .items_center()
        .hover_fill(t.zone2)
        .child(icon(&icons::LEFT, sp::ICON).color(t.mute))
        .child(text(b.name.clone()).font(ty::META_STRONG).color(t.soft).shrink().truncate())
        .on_press(|s: &mut AppState| songs::open_book(s, None))
}

/// The three share the width, so that all of them fit the narrowest window.
fn foot_button(key: &str, label: &str) -> El {
    small(key, label).px(5.0).grow(1.0).justify_center()
}

fn marked(m: &Marked, font: rune::tok::TextStyle, colour: rune::Color) -> El {
    let spans = m.ranges.iter().map(|r| Span::new(r.start, r.end).color(NAVE.ink).bg(NAVE.mark, 2.0)).collect();
    rich(m.text.clone(), spans).font(font).color(colour).truncate()
}

fn hit(s: &AppState, h: &Hit) -> El {
    let t = &*NAVE;
    let id = h.song;
    let key = format!("song-{id}");
    let hovered = s.ui.hovered.as_deref() == Some(key.as_str());
    let opened = s.songs.open.as_ref().is_some_and(|o| o.stored.song.id == id);
    let sung = h.line.as_ref().filter(|_| matches!(h.matched, Matched::Lyrics | Matched::Words));
    // Who sings and wrote it, on every row: songs often share a title. Without a name, the book when several
    // are listed, or how the song begins.
    let book = h.book.as_ref().filter(|_| s.songs.book.is_none());
    let plain = |words: &String| text(words.clone()).font(ty::META).color(t.mute).truncate();
    let by = match (&h.by, book) {
        (Some(a), _) => Some(marked(a, ty::META, t.soft)),
        (None, Some(b)) => Some(plain(b)),
        (None, None) if sung.is_none() => h.opening.as_ref().map(plain),
        (None, None) => None,
    };
    let title = marked(&Marked { text: h.title.text.clone(), ranges: Vec::new() }, ty::BASE_STRONG, t.ink);
    let mut words = col().grow(1.0).shrink().min_w(0.0).child(title);
    words = words.children(by).children(sung.map(|l| marked(l, ty::META, t.mute)));
    let mut line = row().key(key.clone()).role("listitem").label(h.title.text.clone()).gap(sp::S2).px(sp::S2).py(6.0).min_h(48.0).radius(r::MD).items_center().child(words);
    if hovered {
        // A hymn is the hymnal's: it would be back at the next update.
        if h.hymn.is_none() {
            let title = h.title.text.clone();
            line = line.child(tool(format!("delete-{id}"), &icons::TRASH, "Delete song").on_press(move |s: &mut AppState| s.songs.ask = Some(songs::Ask::DeleteSong { song: id, title: title.clone() })));
        }
        line = line.child(tool(format!("add-{id}"), &icons::PLUS, "Add to the playlist").on_press(move |s: &mut AppState| songs::add_to_playlist(s, id)));
    } else if let Some(n) = &h.hymn {
        line = line.child(text(n.label()).font(ty::META).color(t.mute));
    }
    line = if opened { line.fill(t.sel) } else { line.hover_fill(t.zone2) };
    line.on_press(move |s: &mut AppState| songs::open(s, id)).on_hover_change(move |s: &mut AppState, on: bool, _: &mut rune::Tx| set_hover(s, &key, on))
}
