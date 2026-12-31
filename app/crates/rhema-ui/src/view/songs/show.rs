//! Show: the slides of the song in focus and what follows it, three across.

use rhema_core::{Action, OperatorVia};
use rhema_songs::following::State;
use rune::{El, ScrollSpec, col, icon, row, text};

use super::super::widgets::{Size, Variant, button, choice, dot, grow, menu, segments, switch, zone, zone_header};
use super::{note, part_colour, small};
use crate::songs::{self, Follow, GRID_KEY, Item, Menu};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, dispatch, icons};

/// A longer playlist shows the song in focus and the next one (SONG-49).
const WHOLE: usize = 30;
const CARD_MIN: f32 = 220.0;
/// Room for the longest [`following`] text, so the parts beside it never move.
const FOLLOWING: f32 = 128.0;

pub(super) fn mode_switch(s: &AppState) -> El {
    segments("song-mode", "Show or edit", &["Show", "Edit"], Some(s.songs.editing().is_some() as usize), |s, i| if i == 0 { songs::cancel_edit(s) } else { songs::edit_open(s) }).w(116.0)
}

pub fn panel(s: &AppState, width: f32) -> El {
    let t = &*NAVE;
    let u = &s.songs;
    let Some(at) = songs::focus(s) else {
        let words = if u.total() == 0 { "Your songs will show here, slide by slide." } else { "Pick a song or a playlist on the left. Press / to search." };
        let quick = button(Some("Quick text"), None, Variant::Quiet, Size::Small).key("quick-open").on_press(songs::open_quick);
        let header = zone_header("", None).child(grow()).child(quick);
        return zone("show-empty").grow(1.0).child(header).child(col().grow(1.0).items_center().justify_center().pb(sp::ZONE_HEADER).child(note(words)));
    };
    let item = &u.items[at];
    let mut header = zone_header("", None).child(text(item.title.clone()).font(ty::ZONE_TITLE).color(t.ink).role("heading").shrink().truncate());
    if let Some(name) = &item.arrangement {
        header = header.child(
            row()
                .key("arrangement-picker")
                .role("button")
                .label(format!("Arrangement {name}"))
                .focusable(true)
                .h(h::BUTTON_SMALL)
                .px(6.0)
                .gap(sp::S1)
                .radius(r::SM)
                .items_center()
                .hover_fill(t.well)
                .child(text(name.clone()).font(ty::META).color(t.mute))
                .child(icon(&icons::DOWN, sp::ICON).color(t.mute))
                .on_press(|s: &mut AppState| s.songs.menu = if s.songs.menu == Some(Menu::Arrangements) { None } else { Some(Menu::Arrangements) }),
        );
    }
    header = header.child(grow());
    if u.text.is_some() {
        header = header.child(small("quick-add-open", "Add to playlist").on_press(songs::add_quick)).child(small("quick-change", "Change words").on_press(songs::open_quick));
    } else {
        header = header.child(button(Some("Quick text"), None, Variant::Quiet, Size::Small).key("quick-open").on_press(songs::open_quick));
    }
    if let Some(o) = &u.open {
        header = if o.saved {
            let id = o.stored.song.id;
            header.child(small("add-open", "Add to playlist").help("Add to the playlist (Q)").on_press(move |s: &mut AppState| songs::add_to_playlist(s, id)))
        } else {
            header.child(text("Not saved").font(ty::META).color(t.warn)).child(small("save-open", "Save to songs").on_press(songs::edit_open))
        };
    }
    if item.song.is_some() {
        header = header.child(mode_switch(s));
    }
    let live = songs::live_key(s).and_then(|k| s.core.songs.run.iter().position(|c| c.key == *k));
    let staged = s.core.songs.preview.as_ref().and_then(|k| s.core.songs.run.iter().position(|c| c.key == *k));
    let live_here = live.is_some_and(|l| (item.first..item.first + item.len).contains(&l));
    let chips = row().grow(1.0).shrink().min_w(0.0).gap(6.0).flex_wrap().children(item.chips.iter().enumerate().map(|(i, c)| {
        let holds = |at: Option<usize>| at.is_some_and(|at| (c.first..c.first + c.len).contains(&at));
        let on = if live_here { holds(live) } else { holds(staged) };
        let colour = part_colour(c.kind);
        let first = c.first;
        let mut chip = row().key(format!("jump-{i}")).role("button").label(format!("Jump to {}", c.name)).focusable(true).h(30.0).px(sp::S3).gap(6.0).radius(r::SM).items_center();
        if c.kind.is_some() && i < 9 {
            chip = chip.child(text((i + 1).to_string()).font(ty::META_STRONG).color(colour.alpha(0.7)));
        }
        chip.child(text(c.name.clone()).font(ty::SMALL_BUTTON).color(if on { t.ink } else { colour }))
            .fill(colour.alpha(if on { 0.32 } else { 0.12 }))
            .hover_fill(colour.alpha(if on { 0.36 } else { 0.2 }))
            .on_press(move |s: &mut AppState| songs::jump(s, first))
            .on_double_press(move |s: &mut AppState| songs::present(s, first))
    }));
    let chips = row().px(sp::S4).pb(sp::S2).gap(sp::S3).child(chips).child(following(s));
    let shown = if u.items.len() <= WHOLE { 0..u.items.len() } else { at..(at + 2).min(u.items.len()) };
    let mut grid = col().key(GRID_KEY).grow(1.0).min_h(0.0).px(sp::S4).pt(sp::S1).pb(sp::S4).gap(sp::S2).scroll(ScrollSpec::default());
    for i in shown {
        let it = &u.items[i];
        // The panel's own title already names the song in focus at the top.
        if i > 0 || at > 0 {
            grid = grid.child(heading(it, i == at + 1, i == 0).key(format!("heading-{i}")));
        }
        grid = grid.children(cards(s, it, width - 2.0 * sp::S4, live, staged));
    }
    let z = zone("show").grow(1.0).child(header).child(chips).child(grid);
    if u.menu == Some(Menu::Arrangements) { z.child(arrangements(s, item)) } else { z }
}

/// The Follow switch, and how it is going (SONG-145).
fn following(s: &AppState) -> El {
    let t = &*NAVE;
    let how = songs::following(s);
    let (words, about, colour) = match how {
        Follow::Off => ("", "", t.mute),
        Follow::NoSong => ("No song on screen", "Put a slide on screen and it is followed from there", t.mute),
        Follow::Stopped => ("Paused", "Slides move again when the words are back on screen", t.mute),
        Follow::NotListening => ("Not listening", "Start listening (S) to follow the singing", t.warn),
        Follow::On(State::Waiting) => ("Waiting for singing", "The slide stays until words are heard", t.mute),
        Follow::On(State::Following) => ("Following", "Slides move along with the singing", t.accent),
        Follow::On(State::Unsure) => ("Not sure", "What is heard does not fit the song well. The slide stays.", t.warn),
        Follow::On(State::Lost) => ("Lost the place", "Go to the right slide, or wait until the singing fits the song again", t.warn),
    };
    let mut line = row().h(30.0).gap(sp::S2).items_center();
    if how != Follow::Off {
        let state = row().key("song-following").role("status").w(FOLLOWING).gap(6.0).items_center().justify_end().help(about).child(dot(7.0, colour)).child(text(words).font(ty::META).color(if colour == t.mute { t.mute } else { t.soft }).truncate());
        line = line.child(state);
    }
    line.child(switch("song-follow", "Follow", s.core.songs.follow).help("Move the slides along with the singing (F)").on_press(|s: &mut AppState| {
        dispatch(s, Action::SongFollowToggle, OperatorVia::Ui);
    }))
}

fn heading(i: &Item, next: bool, first: bool) -> El {
    let t = &*NAVE;
    let about = match (&i.arrangement, next) {
        (Some(a), true) => format!("{a} · next in the playlist"),
        (Some(a), false) => a.clone(),
        (None, true) => "Text · next in the playlist".into(),
        (None, false) => "Text".into(),
    };
    row()
        .gap(sp::S2)
        .items_center()
        .pt(if first { 0.0 } else { sp::S4 })
        .pb(sp::S1)
        .child(text(i.title.clone()).font(ty::BASE_STRONG).color(t.ink).shrink().truncate())
        .child(text(about).font(ty::META).color(t.mute))
}

fn cards(s: &AppState, it: &Item, width: f32, live: Option<usize>, staged: Option<usize>) -> Vec<El> {
    let across = (((width + sp::S2) / (CARD_MIN + sp::S2)).floor() as usize).max(1);
    let w = ((width - sp::S2 * (across - 1) as f32) / across as f32).floor();
    let all: Vec<usize> = (it.first..it.first + it.len).collect();
    all.chunks(across).map(|line| row().key(format!("line-{}", line[0])).gap(sp::S2).children(line.iter().map(|&at| card(s, at, w, live == Some(at), staged == Some(at))))).collect()
}

fn card(s: &AppState, at: usize, w: f32, live: bool, staged: bool) -> El {
    let t = &*NAVE;
    let (slide, cue) = (&s.songs.run[at], &s.core.songs.run[at]);
    let colour = part_colour(slide.kind);
    // A part's later slides are quieter, so its start stands out.
    let starts = at == 0 || s.core.songs.run[at - 1].chip != cue.chip || slide.number == 1;
    let mut top = row()
        .gap(sp::S2)
        .items_center()
        .child(text(slide.number.to_string()).font(ty::META_STRONG).color(t.mute).min_w(sp::S3))
        .child(text(slide.group.clone()).font(ty::SMALL_BUTTON).color(if slide.kind.is_none() { t.mute } else { colour.alpha(if starts { 1.0 } else { 0.55 }) }).shrink().truncate())
        .child(grow());
    if live {
        top = top.child(text("On air").font(ty::BADGE).color(t.live_text));
    } else if staged {
        top = top.child(text("Preview").font(ty::BADGE).color(t.accent));
    }
    let empty = slide.words.is_empty();
    let words = if empty { "No words, just the background".to_owned() } else { slide.words.clone() };
    let mut c = col()
        .key(songs::card_key(&cue.key))
        .role("button")
        .label(format!("{} {}, {}", slide.number, slide.group, songs::first_line(&words)))
        .w(w)
        .min_h(88.0)
        .px(sp::S3)
        .py(sp::S2)
        .gap(sp::S1)
        .radius(r::MD)
        .child(top)
        .child(text(words).font(ty::BASE_MEDIUM).color(if empty { t.mute } else { t.ink }).wrap().max_lines(4));
    if let Some(cap) = &slide.caption {
        c = c.child(text(cap.clone()).font(ty::META).color(t.soft).wrap().max_lines(2));
    }
    c = if live {
        c.fill(t.live_tint).outline(2.0, 0.0, t.live)
    } else if staged {
        c.fill(t.sel).outline(2.0, 0.0, t.accent)
    } else {
        c.fill(t.well).hover_fill(t.hover)
    };
    c.on_press(move |s: &mut AppState| songs::pick(s, at)).on_double_press(move |s: &mut AppState| songs::present(s, at))
}

fn arrangements(s: &AppState, item: &Item) -> El {
    let u = &s.songs;
    let mut m = menu("arrangement-menu").absolute(sp::S4, sp::ZONE_HEADER - sp::S1).w(240.0);
    let song = match (&u.open, item.song) {
        (Some(o), _) => Some(&o.stored.song),
        (None, Some(id)) => u.library.songs.get(&id).map(|s| &s.song),
        _ => None,
    };
    for a in song.into_iter().flat_map(|s| s.arrangements()) {
        let id = a.id;
        m = m.child(choice(format!("arrangement-{id}"), "menuitemradio", &a.name, None, item.arrangement.as_ref() == Some(&a.name)).on_press(move |s: &mut AppState| songs::set_arrangement(s, id)));
    }
    m.on_escape(|s: &mut AppState, _: &mut rune::Tx| s.songs.menu = None)
}

pub(super) fn quiet(key: &str, label: &str) -> El {
    button(Some(label), None, Variant::Quiet, Size::Regular).key(key.to_owned())
}
