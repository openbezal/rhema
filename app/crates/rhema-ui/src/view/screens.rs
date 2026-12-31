//! Column 4: what is on screen (UI-82–94): Main output, Preview and Live display.
//!
//! The monitors show the compositor's own frames: Main output is the very picture the chosen
//! output sends, and Preview is the staged verse drawn the same way.

use rhema_core::{Action, ClearMode, LiveContent, OperatorVia, OutputState};
use rhema_songs::following::State;
use rune::{El, Pixels, ScrollSpec, col, el, icon, row, text};

use super::outputs::{picture, status_colour};
use super::widgets::{Size, Variant, button, choice, disabled, dot, grow, header_sub, menu, switch, zone, zone_header};
use crate::songs::Follow;
use crate::theme::{NAVE, r, sp, ty};
use crate::{AppState, Product, dispatch, icons, outputs, songs};

/// A monitor: a real picture, 16:9, letterboxed on black, with a badge when the verse is split
/// (UI-97).
fn monitor(key: &str, px: Option<&Pixels>, col_w: f32, badge: Option<String>, over: Option<El>) -> El {
    let t = &*NAVE;
    let w = (col_w - 2.0 * sp::S4).max(0.0);
    let hgt = (w * 9.0 / 16.0).round();
    let mut m = picture(px, w, hgt).key(key.to_owned()).role("img");
    if let Some(words) = badge {
        let badge = row().key(format!("{key}-parts")).h(20.0).px(7.0).radius(r::XS).fill(t.scrim).items_center().child(text(words).font(ty::BADGE).color(t.ink));
        m = m.child(row().absolute(0.0, sp::S2).w(w).pr(sp::S2).justify_end().child(badge));
    }
    if let Some(o) = over {
        m = m.child(col().absolute(0.0, 0.0).size(w, hgt).items_center().justify_end().child(o));
    }
    // The outline sits on a wrapper so the monitor's rounded clip doesn't cut it (DS-19).
    el().radius(r::MD).child(m)
}

/// Which output the Main output panel shows (UI-82).
fn output_menu(s: &AppState) -> El {
    let shown = s.outputs.settings.monitored().map(|o| o.id);
    let mut m = menu("output-menu").absolute(sp::S2, sp::ZONE_HEADER - sp::S1).w(300.0);
    for o in &s.outputs.settings.outputs {
        let id = o.id;
        m = m.child(choice(format!("output-pick-{}", id.0), "menuitemradio", &o.name, Some(s.outputs.status_line(id)), shown == Some(id)).on_press(move |s: &mut AppState| outputs::set_monitor(s, id)));
    }
    m.child(choice("output-menu-edit".into(), "menuitem", "Set up outputs…", None, false).on_press(|s: &mut AppState| outputs::open(s, None)))
        .on_escape(|s: &mut AppState, _: &mut rune::Tx| s.outputs.menu_open = false)
}

/// Why the shown output is not on screen, with a way to fix it (UI-85).
fn not_showing(s: &AppState) -> Option<El> {
    let t = &*NAVE;
    let o = s.outputs.settings.monitored()?;
    let id = o.id;
    let state = s.outputs.report(id).state;
    if state == OutputState::Live || s.outputs.control.is_none() {
        return None;
    }
    let why = match &state {
        OutputState::Off => "it is turned off".to_owned(),
        OutputState::Opening if outputs::covers_desk(s, o) => "it is set to the screen Rhema is on".to_owned(),
        OutputState::Opening => "it is starting".to_owned(),
        _ => s.outputs.status_line(id),
    };
    Some(
        row()
            .key("not-showing")
            .role("status")
            .w_full()
            .h(32.0)
            .pl(sp::S3)
            .pr(sp::S1)
            .gap(sp::S2)
            .items_center()
            .fill(t.bg)
            .child(dot(7.0, status_colour(&state)))
            .child(text(format!("Not showing — {why}")).font(ty::META).color(t.soft).shrink().truncate())
            .child(grow())
            .child(button(Some("Fix in Outputs"), None, Variant::Quiet, Size::Small).key("fix-output").on_press(move |s: &mut AppState| outputs::open(s, Some(id)))),
    )
}

pub fn main_output(s: &AppState, col_w: f32) -> El {
    let t = &*NAVE;
    let core = &s.core;
    let cleared = matches!(core.live.content, LiveContent::Cleared(_));
    let badge = if core.black {
        row()
            .gap(6.0)
            .items_center()
            .child(text("Black").font(ty::BADGE).color(t.soft))
    } else if !core.on_air {
        row()
            .gap(6.0)
            .items_center()
            .child(text("Off air").font(ty::BADGE).color(t.mute))
    } else if cleared {
        row()
            .gap(6.0)
            .items_center()
            .child(text("Cleared").font(ty::BADGE).color(t.soft))
    } else {
        row()
            .gap(6.0)
            .items_center()
            .child(dot(7.0, t.live_text))
            .child(text("On air").font(ty::BADGE).color(t.live_text))
    };
    let shown = s.outputs.settings.monitored();
    let name = shown.map(|o| o.name.clone()).unwrap_or_default();
    let mut header = zone_header("Main output", None)
        .child(
            row()
                .key("output-picker")
                .role("button")
                .label(format!("Showing {name}. Choose output"))
                .focusable(true)
                .h(28.0)
                .px(6.0)
                .gap(sp::S1)
                .radius(r::SM)
                .shrink()
                .min_w(0.0)
                .items_center()
                .hover_fill(t.well)
                .help("Choose which output this shows")
                .child(text(name).font(ty::META).color(t.mute).shrink().truncate())
                .child(icon(&icons::DOWN, sp::ICON).color(t.mute))
                .on_press(|s: &mut AppState| s.outputs.menu_open = !s.outputs.menu_open),
        )
        .child(grow());
    if core.auto {
        header = header.child(
            row()
                .h(20.0)
                .px(7.0)
                .radius(r::XS)
                .fill(t.sel)
                .items_center()
                .child(text("Auto").font(ty::BADGE).color(t.accent))
                .help("Auto is on: detections can go on screen by themselves"),
        );
    }
    let header = header.child(badge.key("output-badge").pr(10.0));

    let (page, pages) = core.live_page();
    let live_on_screen = core.on_air && !core.black && !cleared && shown.is_some_and(|o| s.outputs.report(o.id).state == OutputState::Live || s.outputs.control.is_none());
    let px = shown.and_then(|o| s.outputs.pictures.get(&o.id));
    let over = not_showing(s);
    let cut_off: Vec<&str> = s.outputs.settings.outputs.iter().filter(|o| s.outputs.report(o.id).cut_off).map(|o| o.name.as_str()).collect();
    let on_songs = s.ui.product == Product::Songs;
    let middle = if let [name, ..] = cut_off[..] {
        text(if cut_off.len() == 1 { format!("Words cut off on {name}") } else { format!("Words cut off on {} outputs", cut_off.len()) }).color(t.warn)
    } else if let Some(cue) = core.live_song() {
        text(format!("{} of {}", cue.number, cue.total)).color(t.soft)
    } else if let Some(line) = s.outputs.part_line((page, pages)) {
        text(line).color(t.soft)
    } else {
        text("")
    };
    let middle = middle.font(ty::META).shrink().truncate().key("live-part");
    let back = if on_songs {
        "Previous slide (←)"
    } else if page > 0 { "Previous part (←)" } else { "Previous verse on screen (←)" };
    let on = if on_songs {
        "Next slide (→)"
    } else if page + 1 < pages { "Next part (→)" } else { "Next verse on screen (→)" };
    let mut controls = row().mt(sp::S3).gap(6.0).items_center().min_h(28.0);
    if !on_songs {
        controls = controls.child(
            button(Some("Lexicon"), None, Variant::Neutral, Size::Small)
                .key("lexicon")
                .on_press(|s: &mut AppState| s.toast("Lexicon is not built yet")),
        );
    }
    let controls = controls
        .child(grow())
        .child(middle)
        .child(
            button(None, Some(&icons::LEFT), Variant::Neutral, Size::Small)
                .key("live-prev")
                .label(back)
                .help(back)
                .on_press(move |s: &mut AppState| {
                    dispatch(s, if on_songs { Action::SongPrev } else { Action::VersePrev }, OperatorVia::Ui);
                }),
        )
        .child(
            button(None, Some(&icons::RIGHT), Variant::Neutral, Size::Small)
                .key("live-next")
                .label(on)
                .help(on)
                .on_press(move |s: &mut AppState| {
                    dispatch(s, if on_songs { Action::SongNext } else { Action::VerseNext }, OperatorVia::Ui);
                }),
        );
    // The big picture's own part, which stays on its last while another output goes on.
    let own = shown.filter(|_| pages > 1).and_then(|o| s.outputs.parts.at(o.id, page)).filter(|p| p.1 > 1);
    let mut pic = monitor("monitor-main", px, col_w, own.map(|(p, n)| format!("{}/{n}", p + 1)), over);
    if live_on_screen {
        pic = pic.outline(2.0, 0.0, t.live);
    }
    let z = zone("main-output").child(header).child(col().px(sp::S4).pb(sp::S4).child(pic).child(controls));
    if s.outputs.menu_open { z.child(output_menu(s)) } else { z }
}

pub fn preview(s: &AppState, col_w: f32) -> El {
    if s.ui.product == Product::Songs {
        return song_preview(s, col_w);
    }
    let t = &*NAVE;
    let mut header = zone_header("Preview", None).child(grow());
    if let Some(p) = s.core.preview {
        header = header.child(header_sub(s.label(p)));
    } else if s.ui.one_click_live {
        header = header.child(header_sub("One-click live"));
    }
    let info = &s.outputs.preview_info;
    let empty = s.core.preview.is_none().then(|| {
        row().h(28.0).mb(sp::S3).px(sp::S3).radius(r::SM).fill(t.scrim).items_center().child(text("Click a verse to stage it here.").font(ty::BASE_MEDIUM).color(t.ink))
    });
    let show = button(
        Some("Show on screen"),
        None,
        Variant::Primary,
        Size::Regular,
    )
    .key("show-on-screen")
    .help("Show on screen (Enter)")
    .on_press(|s: &mut AppState| {
        dispatch(s, Action::PresentPreview, OperatorVia::Ui);
    });
    let show = if s.core.preview.is_some() {
        show
    } else {
        disabled(show)
    };
    let mut controls = row().mt(sp::S3).gap(6.0).items_center();
    // A muted note in the controls row, so the zone height never changes (UI-81, UI-89).
    let missing_second = match (&s.core.secondary, s.core.preview) {
        (Some(sec), Some(p)) if s.bible().text(sec, p.first()).is_none() => {
            Some(format!("Not in {sec}"))
        }
        _ => None,
    };
    if s.core.preview.is_some() && info.cut_off {
        controls = controls.child(text("Some words will not fit").font(ty::META).color(t.warn).shrink().truncate());
    } else if let Some(note) = missing_second {
        controls = controls.child(text(note).font(ty::META).color(t.mute).shrink().truncate());
    } else if let Some(parts) = s.core.preview.and_then(|_| s.outputs.preview_line()) {
        controls = controls.child(text(parts).key("preview-parts").font(ty::META).color(t.mute).shrink().truncate());
    } else if !s.core.on_air && s.core.preview.is_some() {
        controls = controls.child(
            text("LIVE is off — press L to put it on air")
                .font(ty::META)
                .color(t.mute)
                .shrink()
                .truncate(),
        );
    }
    controls = controls.child(grow()).child(show);
    zone("preview").child(header).child(
        col()
            .px(sp::S4)
            .pb(sp::S4)
            .child(monitor("monitor-preview", s.outputs.preview.as_ref(), col_w, None, empty))
            .child(controls),
    )
}

/// Preview on the Songs desk: the staged slide.
fn song_preview(s: &AppState, col_w: f32) -> El {
    let t = &*NAVE;
    let cue = s.core.songs.preview_cue();
    let mut header = zone_header("Preview", None).child(grow());
    if let Some(c) = cue {
        header = header.child(header_sub(c.group.to_string()));
    }
    let empty = cue.is_none().then(|| {
        row().h(28.0).mb(sp::S3).px(sp::S3).radius(r::SM).fill(t.scrim).items_center().child(text("Click a slide to stage it here.").font(ty::BASE_MEDIUM).color(t.ink))
    });
    let show = button(Some("Show on screen"), None, Variant::Primary, Size::Regular).key("show-on-screen").help("Show on screen (Enter)").on_press(|s: &mut AppState| {
        dispatch(s, Action::PresentPreview, OperatorVia::Ui);
    });
    let note = if cue.is_some() && s.outputs.preview_info.cut_off {
        text("Some words will not fit").color(t.warn)
    } else if cue.is_some() && !s.core.on_air {
        text("LIVE is off — press L to put it on air").color(t.mute)
    } else {
        text("")
    };
    let controls = row().mt(sp::S3).gap(6.0).items_center().child(note.font(ty::META).shrink().truncate()).child(grow()).child(if cue.is_some() { show } else { disabled(show) });
    zone("preview").child(header).child(col().px(sp::S4).pb(sp::S4).child(monitor("monitor-preview", s.outputs.preview.as_ref(), col_w, None, empty)).child(controls))
}

/// The slides after the one on screen (SONG-71).
fn up_next(s: &AppState) -> El {
    let t = &*NAVE;
    let run = &s.core.songs.run;
    let place = s.core.live_song().map(|c| &c.key).or(s.core.songs.last.as_ref());
    let Some(at) = place.and_then(|k| run.iter().position(|c| c.key == *k)) else { return el() };
    let mut list = col().key("up-next").px(sp::S2).pt(sp::S2);
    if at + 1 == run.len() {
        return list.child(text("End of playlist").font(ty::META).color(t.mute).px(sp::S2).py(6.0));
    }
    for (i, c) in run.iter().enumerate().skip(at + 1).take(if songs::wants_preview(s) { 2 } else { 8 }) {
        let kind = s.songs.run.get(i).and_then(|r| r.kind);
        let words = if c.item != run[at].item { c.title.to_string() } else if c.words.is_empty() { "No words".into() } else { songs::first_line(&c.words) };
        list = list.child(
            row()
                .key(format!("next-{i}"))
                .role("button")
                .label(format!("Next: {}", c.group))
                .px(sp::S2)
                .py(6.0)
                .gap(sp::S3)
                .radius(r::SM)
                .items_center()
                .hover_fill(t.zone2)
                .child(text(if i == at + 1 { "Next" } else { "" }).font(ty::META).color(t.mute).w(28.0).min_w(28.0))
                .child(text(c.group.to_string()).font(ty::SMALL_BUTTON).color(super::songs::part_colour(kind)).w(64.0).min_w(64.0).truncate())
                .child(text(words).font(ty::BASE).color(t.soft).shrink().truncate())
                .on_press(move |s: &mut AppState| songs::pick_next(s, i))
                .on_double_press(move |s: &mut AppState| songs::present(s, i)),
        );
    }
    list
}

/// The scrolling text of Live display, and the part on air in it.
pub const LIVE_LIST_KEY: &str = "live-display-scroll";
pub const ON_AIR_PART_KEY: &str = "on-air-part";

const PART_MARK: f32 = 96.0;

/// Goes through one language's verses and tells apart the words on air from the other parts.
struct PartMarks<'a> {
    /// Where each part ends, in words; `None` = everything is on air.
    ends: Option<&'a [usize]>,
    page: usize,
    word: usize,
    keyed: bool,
}

impl<'a> PartMarks<'a> {
    fn new(ends: Option<&'a [usize]>, page: usize) -> Self {
        Self { ends, page, word: 0, keyed: false }
    }

    /// The pieces of one verse, and whether each is on air.
    fn pieces<'t>(&mut self, verse: &'t str) -> Vec<(&'t str, bool)> {
        let Some(ends) = self.ends else { return vec![(verse, true)] };
        let last = ends.len().saturating_sub(1);
        let on_air = self.page.min(last);
        let mut out: Vec<(&str, bool)> = Vec::new();
        let (mut from, mut part) = (0, None);
        for word in verse.split_whitespace() {
            // `word` is a piece of `verse`, so this is where it starts.
            let at = word.as_ptr() as usize - verse.as_ptr() as usize;
            let now = ends.iter().position(|e| self.word < *e).unwrap_or(last);
            if let Some(was) = part.filter(|p| *p != now) {
                out.push((verse[from..at].trim(), was == on_air));
                from = at;
            }
            part = Some(now);
            self.word += 1;
        }
        out.push((verse[from..].trim(), part.is_none_or(|p| p == on_air)));
        out
    }

    fn lines(&mut self, verse: &str, number: Option<u16>, color: rune::Color) -> Vec<El> {
        let pieces = self.pieces(verse);
        let line = |(i, (words, on)): (usize, (&str, bool))| {
            let words = match number.filter(|_| i == 0) {
                Some(n) => format!("{n}  {words}"),
                None => words.to_owned(),
            };
            let l = text(words).font(ty::SCRIPTURE_LIVE).color(if on { color } else { NAVE.mute }).wrap();
            if on && self.ends.is_some() && !std::mem::replace(&mut self.keyed, true) {
                // Centring this short mark, not the whole part, keeps the part's first words in
                // sight however small the panel is.
                let mark = el().key(ON_AIR_PART_KEY).absolute(0.0, 0.0).size(1.0, PART_MARK);
                col().child(l).child(mark)
            } else {
                l
            }
        };
        pieces.into_iter().enumerate().map(line).collect()
    }
}

/// The Follow switch, and how it is going (SONG-147).
fn following(s: &AppState) -> El {
    let t = &*NAVE;
    let how = songs::following(s);
    let (words, about, colour) = match how {
        Follow::Off => ("", "", t.mute),
        Follow::NoSong => ("No song on screen", "Put a slide on screen and it is followed from there", t.mute),
        Follow::Stopped => ("Paused", "Slides move again when the words are back on screen", t.mute),
        Follow::NotListening => ("Not listening", "Start listening (S) to follow the singing", t.warn),
        Follow::On(State::Waiting) => ("Waiting", "The slide stays until words are heard", t.mute),
        Follow::On(State::Following) => ("Following", "Slides move along with the singing", t.accent),
        Follow::On(State::Unsure) => ("Not sure", "What is heard does not fit the song well. The slide stays.", t.warn),
        Follow::On(State::Lost) => ("Lost the place", "Go to the right slide, or wait until the singing fits the song again", t.warn),
    };
    // The switch ends where the words below it end.
    let mut line = row().pr(sp::S1).gap(sp::S1).items_center();
    if how != Follow::Off {
        let state = row().key("song-following").role("status").gap(6.0).items_center().help(about).child(dot(7.0, colour)).child(text(words).font(ty::META).color(if colour == t.mute { t.mute } else { t.soft }).truncate());
        line = line.child(state);
    }
    line.child(switch("song-follow", "Follow", s.core.songs.follow).help("Move the slides along with the singing (F)").on_press(|s: &mut AppState| {
        dispatch(s, Action::SongFollowToggle, OperatorVia::Ui);
    }))
}

pub fn live_display(s: &AppState) -> El {
    let t = &*NAVE;
    let core = &s.core;
    let header = zone_header("Live display", None)
        .child(grow())
        .child(if s.ui.product == Product::Songs { following(s) } else { header_sub("What the screen shows now") });
    let state_line = |msg: &str| {
        col()
            .mx(sp::S2)
            .px(sp::S2)
            .child(text(msg.to_owned()).font(ty::BASE_MEDIUM).color(t.mute))
    };
    let body = if core.black {
        state_line("Black")
    } else {
        match &core.live.content {
            LiveContent::Cleared(_) if core.live.rev.0 == 0 => state_line("Nothing on screen"),
            LiveContent::Cleared(ClearMode::Black) => state_line("Cleared to black"),
            LiveContent::Cleared(_) => state_line("Cleared — background only"),
            LiveContent::Song(cue) => {
                let words = if cue.words.is_empty() { "No words — background only" } else { &*cue.words };
                let mut block = col()
                    .key("on-screen")
                    .role("status")
                    .mx(sp::S2)
                    .pt(12.0)
                    .pb(14.0)
                    .px(sp::S2)
                    .radius(r::MD)
                    .fill(t.live_tint_soft)
                    .child(
                        row()
                            .gap(sp::S2)
                            .items_center()
                            .child(dot(7.0, t.live_text))
                            .mb(sp::S1)
                            .child(text(format!("On screen · {}", cue.title)).font(ty::LIVE_HEADING).color(t.live_text).shrink().truncate())
                            .child(grow())
                            .child(text(cue.group.to_string()).font(ty::META).color(t.soft)),
                    )
                    .child(text(words.to_owned()).font(ty::LIVE_WORDS).color(if cue.words.is_empty() { t.mute } else { t.ink }).wrap());
                if let Some(c) = &cue.caption {
                    block = block.child(text(c.to_string()).font(ty::META).color(t.soft).wrap());
                }
                if !core.on_air {
                    block = block.child(text("Off air: outputs show standby until LIVE is on.").font(ty::META).color(t.mute).mt(sp::S2));
                }
                block
            }
            LiveContent::Scripture {
                passage, verses, ..
            } => {
                let many = verses.len() > 1;
                let mut block = col()
                    .key("on-screen")
                    .role("status")
                    .mx(sp::S2)
                    .pt(12.0)
                    .pb(14.0)
                    .px(sp::S2)
                    .radius(r::MD)
                    .fill(t.live_tint_soft)
                    .child(
                        row()
                            .gap(sp::S2)
                            .items_center()
                            .mb(sp::S2)
                            .child(dot(7.0, t.live_text))
                            .child(
                                text(format!("On screen · {}", s.label(*passage)))
                                    .font(ty::LIVE_HEADING)
                                    .color(t.live_text),
                            )
                            .child(grow())
                            .child(match s.outputs.part_line(core.live_page()) {
                                Some(line) => text(line).font(ty::META).color(t.soft),
                                None => el(),
                            }),
                    );
                let split = s.outputs.split_of(core.live.rev);
                let page = usize::from(core.live_page().0);
                let mut first = PartMarks::new(split.map(|e| &*e.primary), page);
                let mut second = PartMarks::new(split.and_then(|e| e.secondary.as_deref()), page);
                // One place to scroll to is enough: the first language's.
                second.keyed = true;
                for v in verses {
                    let number = many.then_some(v.verse.verse);
                    let mut line = col().gap(2.0).children(first.lines(&v.primary, number, t.ink));
                    if let Some(sec) = &v.secondary {
                        line = line.children(second.lines(sec, None, t.soft));
                    }
                    block = block.child(line.mb(if many { 6.0 } else { 0.0 }));
                }
                if !core.on_air {
                    block = block.child(
                        text("Off air: outputs show standby until LIVE is on.")
                            .font(ty::META)
                            .color(t.mute)
                            .mt(sp::S2),
                    );
                }
                block
            }
        }
    };
    let mut list = col().key(LIVE_LIST_KEY).grow(1.0).min_h(0.0).pb(sp::S2).scroll(ScrollSpec::default()).child(body);
    if s.ui.product == Product::Songs {
        list = list.child(up_next(s));
    }
    zone("live-display").grow(1.0).flex_basis(0.0).child(header).child(list)
}

#[cfg(test)]
mod tests {
    use super::PartMarks;

    #[test]
    fn the_part_on_air_is_told_apart_across_verses() {
        let ends = [3, 7];
        let of = |page| {
            let mut m = PartMarks::new(Some(&ends), page);
            [m.pieces("In the beginning God"), m.pieces("said, Let light")]
        };
        assert_eq!(of(0), [vec![("In the beginning", true), ("God", false)], vec![("said, Let light", false)]]);
        assert_eq!(of(1), [vec![("In the beginning", false), ("God", true)], vec![("said, Let light", true)]]);
        // An output with fewer parts stays on its last.
        assert_eq!(of(5), of(1));
        assert_eq!(PartMarks::new(None, 0).pieces("Jesus wept."), [("Jesus wept.", true)]);
    }
}
