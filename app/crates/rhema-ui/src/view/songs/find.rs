//! Find a song online, by its name or from a singer's list: results on the left, the chosen song's
//! words on the right.

use rhema_songs::online::FindError;
use rhema_songs::singers::GENRES;
use rune::{El, ScrollSpec, col, icon, row, text, text_input};

use super::super::widgets::{Size, Variant, button, disabled, grow, segments, zone, zone_header};
use super::{note, part_colour, show, small};
use crate::songs::{self, FIND_KEY, Find, FindState, Hit, Mode, SINGER_KEY, Singers};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

pub fn panel(s: &AppState, f: &Find, width: f32) -> El {
    let way = segments("find-by", "How to look", &["By name", "By singer"], Some(f.singers.is_some() as usize), songs::find_by).w(180.0);
    let header = zone_header("Find a song online", None).child(way).child(grow()).child(show::quiet("cancel-find", "Cancel").on_press(songs::close_find));
    let z = zone("find-song").grow(1.0).child(header);
    match &f.singers {
        Some(b) if b.wanted.is_none() => z.child(filter(b)).child(genres(b)).child(letters(b)).child(singers(s, b, width)),
        Some(b) => z.child(back(b)).child(answer(s, f, width)).child(foot(f)),
        None => z.child(search(f)).child(answer(s, f, width)).child(foot(f)),
    }
}

fn field(input: El) -> El {
    let t = &*NAVE;
    row().h(h::BUTTON).mx(sp::S4).mb(sp::S3).px(sp::S3).gap(sp::S2).radius(r::MD).fill(t.well).items_center().child(icon(&icons::SEARCH, sp::ICON).color(t.mute)).child(input)
}

fn search(f: &Find) -> El {
    let t = &*NAVE;
    field(
        text_input(&f.search, ty::BASE_MEDIUM)
            .key(FIND_KEY)
            .label("Song or artist")
            .single_line()
            .placeholder("Song name, with the artist if you know it", t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| match &mut s.songs.mode {
                Mode::Find(f) => &mut f.search,
                _ => &mut s.songs.spare,
            })
            .on_submit(|s: &mut AppState, _: &mut rune::Tx| songs::search_online(s)),
    )
}

fn filter(b: &Singers) -> El {
    let t = &*NAVE;
    field(
        text_input(&b.filter, ty::BASE_MEDIUM)
            .key(SINGER_KEY)
            .label("Singer or song")
            .single_line()
            .placeholder("Singer or song", t.mute)
            .color(t.ink)
            .grow(1.0)
            .shrink()
            .on_edit(|s: &mut AppState| match &mut s.songs.mode {
                Mode::Find(f) => f.singers.as_mut().map_or(&mut s.songs.spare, |b| &mut b.filter),
                _ => &mut s.songs.spare,
            }),
    )
}

/// One of a row of choices that narrow the list.
fn pick(key: String, label: &str, on: bool) -> El {
    let t = &*NAVE;
    let words = text(label.to_owned()).font(ty::META_STRONG).color(if on { t.ink } else { t.mute });
    let one = row().key(key).role("radio").label(label.to_owned()).focusable(true).h(28.0).px(sp::S2).radius(r::SM).items_center().justify_center().child(words);
    if on { one.fill(t.sel) } else { one.hover_fill(t.zone2) }
}

fn genres(b: &Singers) -> El {
    let all = pick("genre-all".into(), "All", b.genre.is_none()).on_press(|s: &mut AppState| songs::pick_genre(s, None));
    // "Contemporary" is enough beside "Gospel", and keeps them all on one line.
    let short = |g: &'static str| if g.starts_with("Afro") { g } else { g.strip_suffix(" gospel").unwrap_or(g) };
    let each = GENRES.iter().enumerate().map(|(i, g)| pick(format!("genre-{i}"), short(g), b.genre == Some(i)).label(*g).on_press(move |s: &mut AppState| songs::pick_genre(s, Some(i))));
    row().key("genres").role("radiogroup").label("Genre").px(sp::S2).flex_wrap().child(all).children(each)
}

fn letters(b: &Singers) -> El {
    let each = ('A'..='Z').chain(['#']).map(|l| {
        let one = pick(format!("letter-{l}"), &l.to_string(), b.letter == Some(l)).px(0.0).grow(1.0).flex_basis(0.0);
        if b.has_letter(l) { one.on_press(move |s: &mut AppState| songs::pick_letter(s, l)) } else { disabled(one) }
    });
    row().key("letters").role("radiogroup").label("First letter").px(sp::S2).pb(sp::S2).children(each)
}

/// The song being looked for; a click goes back to the singer's songs.
fn back(b: &Singers) -> El {
    let t = &*NAVE;
    let name = b.singer().map(|s| s.name.clone()).unwrap_or_default();
    row()
        .key("back-to-singer")
        .role("button")
        .label(format!("Back to {name}"))
        .focusable(true)
        .mx(sp::S2)
        .mb(sp::S3)
        .px(sp::S2)
        .h(h::BUTTON)
        .gap(sp::S1)
        .radius(r::SM)
        .items_center()
        .hover_fill(t.zone2)
        .child(icon(&icons::LEFT, sp::ICON).color(t.mute))
        .child(text(name).font(ty::BASE_STRONG).color(t.soft).shrink().truncate())
        .on_press(songs::back_to_singer)
}

fn say(words: &str) -> El {
    col().grow(1.0).px(sp::S4).gap(sp::S3).items_start().child(note(words))
}

fn answer(s: &AppState, f: &Find, width: f32) -> El {
    match &f.state {
        FindState::Empty => say("Type a song name. The words come from a free lyrics site, so check them before you use them."),
        FindState::Searching => say("Searching…"),
        FindState::Done(hits) if hits.is_empty() => match f.singers.as_ref().and_then(|b| b.wanted.as_ref()) {
            Some(w) => say(&format!("No words found for \u{201c}{}\u{201d}. If you have them, paste them in.", w.title))
                .child(small("find-paste", "Paste words").on_press(|s: &mut AppState, tx: &mut rune::Tx| songs::paste_for_singer(s, tx))),
            None => say("Nothing found. Try fewer words, or use Paste words."),
        },
        FindState::Failed(FindError::EmptySearch) => say("Type a song name first."),
        FindState::Failed(e) => say(&e.to_string()).child(small("find-again", "Try again").on_press(songs::search_online)),
        FindState::Done(hits) => results(s, f, hits, width),
    }
}

/// Singers on the left, the songs of the one picked on the right.
fn singers(s: &AppState, b: &Singers, width: f32) -> El {
    let t = &*NAVE;
    if b.singer().is_none() {
        return say("Nobody here matches that. Try another genre, or By name, which searches every song on the lyrics site.");
    }
    let mut left = col().key("singer-list").w((width * 0.4).floor() - sp::S2).min_h(0.0).pl(sp::S2).pb(sp::S4).scroll(ScrollSpec::default());
    for (i, one) in b.shown() {
        let line = row()
            .key(format!("singer-{i}"))
            .role("listitem")
            .label(one.name.clone())
            .focusable(true)
            .gap(sp::S2)
            .px(sp::S2)
            .h(h::BUTTON)
            .radius(r::MD)
            .items_center()
            .child(text(one.name.clone()).font(ty::BASE_STRONG).color(t.ink).grow(1.0).shrink().min_w(0.0).truncate())
            .child(text(one.songs.len().to_string()).font(ty::META).color(t.mute))
            .on_press(move |s: &mut AppState| songs::pick_singer(s, i));
        left = left.child(if i == b.singer { line.fill(t.sel) } else { line.hover_fill(t.zone2) });
    }
    let all = b.songs();
    let mut list = col().key(format!("titles-{}", b.singer)).grow(1.0).shrink().flex_basis(0.0).min_w(0.0).min_h(0.0).pr(sp::S2).pb(sp::S4).scroll(ScrollSpec::default());
    for (n, &song) in all.iter().take(b.listed).enumerate() {
        let have = !s.songs.library.index.with_title(&song.title).is_empty();
        let side = if have { Some("In your songs") } else { song.by.as_deref() };
        let mut line = row()
            .key(format!("title-{n}"))
            .role("listitem")
            .label(song.title.clone())
            .focusable(true)
            .gap(sp::S2)
            .px(sp::S2)
            .h(h::BUTTON)
            .radius(r::MD)
            .items_center()
            .hover_fill(t.zone2)
            .child(text(song.title.clone()).font(ty::BASE).color(t.ink).grow(1.0).shrink().min_w(0.0).truncate())
            .on_press(move |s: &mut AppState| songs::pick_title(s, song));
        if let Some(side) = side {
            line = line.child(text(side.to_owned()).font(ty::META).color(t.mute));
        }
        list = list.child(line);
    }
    if all.len() > b.listed {
        list = list.child(row().px(sp::S2).py(sp::S2).child(small("more-titles", "Show more").on_press(songs::more_titles)));
    }
    row().grow(1.0).min_h(0.0).gap(sp::S4).child(left).child(list)
}

fn foot(f: &Find) -> El {
    let t = &*NAVE;
    let mut edit = button(Some("Edit first"), None, Variant::Neutral, Size::Regular).key("find-edit").on_press(songs::edit_found);
    let mut add = button(Some("Add to songs"), None, Variant::Primary, Size::Regular).key("find-add").on_press(songs::add_found);
    if f.chosen().is_none() {
        (edit, add) = (disabled(edit), disabled(add));
    }
    row()
        .px(sp::S4)
        .py(sp::S4)
        .gap(sp::S2)
        .items_center()
        .child(text("Check the words before you use them. Your church needs permission to show them, such as a CCLI licence.").font(ty::META).color(t.mute).wrap().grow(1.0).shrink().min_w(0.0).mr(sp::S4))
        .child(edit)
        .child(add)
}

fn results(s: &AppState, f: &Find, hits: &[Hit], width: f32) -> El {
    let t = &*NAVE;
    let left = (width * 0.4).floor();
    let rows = hits.iter().enumerate().map(|(i, h)| {
        let have = !s.songs.library.index.with_title(&h.found.title).is_empty();
        let n = h.found.parts;
        let side = if have { "In your songs".to_owned() } else { format!("{n} {}", if n == 1 { "part" } else { "parts" }) };
        let line = row()
            .key(format!("found-{i}"))
            .role("listitem")
            .label(h.found.title.clone())
            .gap(sp::S2)
            .px(sp::S2)
            .py(sp::S2)
            .radius(r::MD)
            .items_center()
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(text(h.found.title.clone()).font(ty::BASE_STRONG).color(t.ink).truncate())
                    .child(text(h.found.artist.clone()).font(ty::META).color(t.mute).truncate()),
            )
            .child(text(side).font(ty::META).color(t.mute))
            .on_press(move |s: &mut AppState| {
                if let Mode::Find(f) = &mut s.songs.mode {
                    f.chosen = i;
                }
            });
        if f.chosen == i { line.fill(t.sel) } else { line.hover_fill(t.zone2) }
    });
    let list = col().key("found-list").w(left - sp::S2).min_h(0.0).pl(sp::S2).scroll(ScrollSpec::default()).children(rows);
    let mut out = row().grow(1.0).min_h(0.0).gap(sp::S4).pr(sp::S4).child(list);
    if let Some(h) = f.chosen() {
        let mut words = col().key(format!("found-words-{}", f.chosen)).grow(1.0).min_h(0.0).padding(sp::S4).gap(sp::S2).radius(r::MD).fill(t.well).scroll(ScrollSpec::default());
        for g in h.song.groups() {
            words = words.child(text(g.name.clone()).font(ty::BASE_STRONG).color(part_colour(Some(g.kind))).pt(sp::S1));
            words = words.children(g.slides.iter().map(|sl| text(sl.lines.join("\n")).font(ty::BASE).color(t.ink).wrap()));
        }
        let title = row()
            .gap(sp::S2)
            .h(28.0)
            .items_center()
            .child(text(h.found.title.clone()).font(ty::BASE_STRONG).color(t.ink).shrink().truncate())
            .child(text(h.found.artist.clone()).font(ty::META).color(t.mute).shrink().truncate())
            .child(grow())
            .child(text(format!("From {}", h.found.site.name())).font(ty::META).color(t.mute));
        out = out.child(col().grow(1.0).shrink().flex_basis(0.0).min_w(0.0).min_h(0.0).gap(sp::S2).child(title).child(words));
    }
    out
}
