//! Column 3: the Bible (UI-67–81): translation picker, Keyword | AI search, reference field,
//! chapter stepping and the verse list.

use rhema_core::{Action, OperatorVia, Passage, PassageRef, QueueOrigin, TranslationCode};
use rune::{El, ScrollSpec, col, el, icon, row, text, text_input};

use super::widgets::{Size, Variant, button, disabled, grow, switch, zone, zone_header};
use crate::keymap::SEARCH_KEY;
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{
    AppState, SearchMode, browse_chapter, dispatch, icons, pick, present, queue_passage,
    shown_chapter, submit_search,
};

pub const LIST_KEY: &str = "bible-list";

pub fn verse_key(r: PassageRef) -> String {
    format!("verse-{}-{}-{}", r.book, r.chapter, r.verse)
}

pub fn panel(s: &AppState, width: f32) -> El {
    let t = &*NAVE;
    let codes = match &s.core.secondary {
        Some(sec) => format!("{} · {sec}", s.core.primary),
        None => s.core.primary.to_string(),
    };
    let header = zone_header("Bible", None)
        .child(grow())
        .child(
            switch("follow", "Follow", s.core.follow)
                .help("Detections move the Bible and Preview, never the screen (F)")
                .on_press(|s: &mut AppState| {
                    dispatch(s, Action::FollowToggle, OperatorVia::Ui);
                }),
        )
        .child(
            row()
                .key("translation")
                .role("button")
                .label(format!("Translation {codes}"))
                .focusable(true)
                .h(h::BUTTON_SMALL)
                .px(10.0)
                .gap(7.0)
                .radius(r::SM)
                .items_center()
                .hover_group()
                .hover_fill(t.well)
                .child(
                    text(codes)
                        .font(ty::SMALL_BUTTON)
                        .color(t.soft)
                        .group_color(t.ink),
                )
                .child(
                    icon(&icons::DOWN, sp::ICON)
                        .color(t.soft)
                        .group_color(t.ink),
                )
                .on_press(|s: &mut AppState| s.ui.picker_open = !s.ui.picker_open),
        );

    let (book, chapter) = shown_chapter(s);
    let last = rhema_core::canon::book(book).map_or(1, |b| b.chapters);
    let mode_seg = |label: &'static str, glyph: &'static rune::Icon, m: SearchMode| {
        let on = s.ui.search_mode == m;
        let mut it = row()
            .key(format!("mode-{}", label.to_lowercase().replace(' ', "-")))
            .role("tab")
            .checked(on)
            .label(label)
            .h(h::SEGMENT)
            .px(11.0)
            .gap(6.0)
            .radius(r::SM)
            .items_center()
            .hover_group()
            .child(
                icon(glyph, sp::ICON)
                    .color(if on { t.ink } else { t.mute })
                    .group_color(if on { t.ink } else { t.soft }),
            )
            .child(
                text(label)
                    .font(ty::SMALL_BUTTON)
                    .color(if on { t.ink } else { t.mute })
                    .group_color(if on { t.ink } else { t.soft }),
            )
            .on_press(move |s: &mut AppState| s.ui.search_mode = m);
        if on {
            it = it.fill(t.raise).box_shadow(rune::Shadow {
                x: 0.0,
                y: 1.0,
                blur: 2.0,
                spread: 0.0,
                color: t.seg_shadow,
                inset: false,
            });
        }
        if m == SearchMode::Ai {
            // No meaning index on this computer yet (UI table: AI search unavailable).
            it = disabled(it).help("AI search isn't set up on this computer");
        }
        it
    };
    let field = text_input(&s.ui.search, ty::BASE_MEDIUM)
        .key(SEARCH_KEY)
        .label("Reference or words")
        .single_line()
        .placeholder(
            placeholder(s),
            if s.core.preview.is_some() {
                t.ink
            } else {
                t.mute
            },
        )
        .color(t.ink)
        .grow(1.0)
        .shrink()
        .on_edit(|s: &mut AppState| &mut s.ui.search)
        .on_submit(|s: &mut AppState, tx: &mut rune::Tx| {
            submit_search(s);
            if let Some(p) = s.core.preview {
                s.ui.reveal = Some(crate::Reveal::if_hidden(verse_key(p.first())));
            }
            tx.blur();
        });
    let search = row()
        .key("bible-search-box")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(h::BUTTON)
        .radius(r::MD)
        .fill(t.well)
        .items_center()
        .gap(sp::S2)
        .px(12.0)
        .child(icon(&icons::SEARCH, sp::ICON).color(t.mute))
        .child(field)
        .child(text("⌘K").font(ty::META).color(t.mute));
    let step = |glyph: &'static rune::Icon,
                key: &'static str,
                label: &'static str,
                delta: i32,
                enabled: bool| {
        let b = button(None, Some(glyph), Variant::Neutral, Size::Regular)
            .key(key)
            .label(label)
            .help(label)
            .on_press(move |s: &mut AppState| browse_chapter(s, delta));
        if enabled { b } else { disabled(b) }
    };
    let bar = row()
        .items_center()
        .gap(6.0)
        .px(sp::S4)
        .pb(sp::S2)
        .child(
            row()
                .padding(3.0)
                .radius(r::MD)
                .fill(t.well)
                .child(mode_seg("Keyword", &icons::TEXT, SearchMode::Keyword))
                .child(mode_seg("AI search", &icons::SPARK, SearchMode::Ai)),
        )
        .child(search)
        .child(step(
            &icons::LEFT,
            "chapter-prev",
            "Previous chapter",
            -1,
            chapter > 1,
        ))
        .child(step(
            &icons::RIGHT,
            "chapter-next",
            "Next chapter",
            1,
            chapter < last,
        ));

    let body = match &s.ui.results {
        Some(hits) => results(s, hits),
        None => chapter_list(s, book, chapter),
    };
    let mut z = zone("bible").grow(1.0).child(header).child(bar).child(body);
    if s.ui.picker_open {
        z = z.child(picker(s, width));
    }
    z
}

/// The field shows the staged reference when empty, as the mockup does.
fn placeholder(s: &AppState) -> String {
    match s.core.preview {
        Some(p) => s.label(p),
        None => "Find a verse".to_owned(),
    }
}

fn chapter_list(s: &AppState, book: u8, chapter: u16) -> El {
    let t = &*NAVE;
    let bible = s.bible();
    let Some(max) = bible.max_verse(book, chapter) else {
        let msg = format!(
            "{} {chapter} isn't in this Bible yet.",
            bible.book_name(&s.core.primary, book)
        );
        return col()
            .px(sp::S4)
            .child(text(msg).font(ty::BASE).color(t.mute).wrap());
    };
    let live = if s.core.on_air || s.core.live.rev.0 > 0 {
        s.core.live_passage()
    } else {
        None
    };
    let preview = s.core.preview;
    let queued: Vec<Passage> = s.core.queue.iter().map(|q| q.passage).collect();
    let rows = (1..=max)
        .filter_map(|v| PassageRef::new(book, chapter, v))
        .map(|r| {
            let v = r.verse;
            let p = Passage::verse(r);
            let text_opt = bible.text(&s.core.primary, r);
            let is_live = live.is_some_and(|l| {
                l.book == book && l.chapter == chapter && (l.start..=l.end).contains(&v)
            });
            let is_preview = preview.is_some_and(|l| {
                l.book == book && l.chapter == chapter && (l.start..=l.end).contains(&v)
            });
            let key = verse_key(r);
            let hovered = s.ui.hovered.as_deref() == Some(key.as_str());
            let in_queue = queued.iter().any(|q| q.same_as(&p));
            let (num_c, body_c) = if is_live {
                (t.live_text, t.ink)
            } else if is_preview {
                (t.accent, t.ink)
            } else {
                (t.mute, t.soft)
            };
            let body = match &text_opt {
                Some(v) => text(v.to_string())
                    .font(ty::SCRIPTURE_LIST)
                    .color(body_c)
                    .wrap(),
                None => text(format!("Not in {}", s.core.primary))
                    .font(ty::BASE)
                    .color(t.mute),
            };
            let mut row_el = row()
                .key(key.clone())
                .role("listitem")
                .label(format!("Verse {v}"))
                .gap(sp::S2)
                .py(sp::S2)
                .pr(sp::S2)
                .radius(r::MD)
                .items_start()
                .child(
                    text(v.to_string())
                        .font(ty::VERSE_NUMBER)
                        .color(num_c)
                        .w(sp::GUTTER)
                        .align(rune::Align::End)
                        .shrink(),
                )
                .child(body.grow(1.0).shrink());
            if hovered || in_queue {
                let b = if in_queue {
                    button(None, Some(&icons::CHECK), Variant::Quiet, Size::Small)
                        .label("In the Queue")
                        .help("In the Queue")
                } else {
                    button(None, Some(&icons::PLUS), Variant::Quiet, Size::Small)
                        .label("Add to the Queue")
                        .help("Add to the Queue (Q)")
                        .on_press(move |s: &mut AppState| queue_passage(s, p, QueueOrigin::Manual))
                };
                row_el = row_el.child(b.key(format!("{key}-queue")).mt(-2.0).mr(-4.0));
            }
            if is_preview && !is_live {
                row_el = row_el.fill(t.sel);
            } else {
                row_el = row_el.hover_fill(t.zone2);
            }
            if text_opt.is_some() {
                let hk = key.clone();
                row_el = row_el
                    .on_press(move |s: &mut AppState| pick(s, p))
                    .on_double_press(move |s: &mut AppState| present(s, p))
                    .on_hover_change(move |s: &mut AppState, on: bool, _: &mut rune::Tx| {
                        super::set_hover(s, &hk, on)
                    });
            }
            row_el
        });
    col()
        .key(LIST_KEY)
        .grow(1.0)
        .min_h(0.0)
        .px(sp::S2)
        .pb(sp::S2)
        .clip_fade(0.0, 0.0, 0.0, 16.0)
        .scroll(ScrollSpec::default())
        .children(rows)
}

fn results(s: &AppState, hits: &[PassageRef]) -> El {
    let t = &*NAVE;
    if hits.is_empty() {
        let q = s.ui.search.text.trim().to_owned();
        return col().px(sp::S4).child(
            text(format!(
                "No verses match \u{201c}{q}\u{201d}. Try fewer words or switch to AI search."
            ))
            .font(ty::BASE)
            .color(t.mute)
            .wrap(),
        );
    }
    let rows = hits.iter().map(|&r| {
        let p = Passage::verse(r);
        let v = s
            .bible()
            .text(&s.core.primary, r)
            .map(|v| v.to_string())
            .unwrap_or_default();
        col()
            .key(format!("hit-{}", verse_key(r)))
            .role("listitem")
            .gap(2.0)
            .py(sp::S2)
            .px(sp::S2)
            .radius(r::MD)
            .hover_fill(t.zone2)
            .child(
                row()
                    .gap(sp::S2)
                    .child(text(s.label(p)).font(ty::BASE_STRONG).color(t.ink))
                    .child(text("Keyword").font(ty::META).color(t.mute)),
            )
            .child(text(v).font(ty::SCRIPTURE_LIST).color(t.soft).wrap())
            .on_press(move |s: &mut AppState| {
                s.ui.browse = Some((p.book, p.chapter));
                pick(s, p);
            })
            .on_double_press(move |s: &mut AppState| present(s, p))
    });
    col()
        .key("bible-results")
        .grow(1.0)
        .min_h(0.0)
        .px(sp::S2)
        .pb(sp::S2)
        .scroll(ScrollSpec::default())
        .children(rows)
}

/// Translation picker with a Second language section (UI-79).
fn picker(s: &AppState, width: f32) -> El {
    let t = &*NAVE;
    let codes = s.bible().translations();
    let item = |label: String, on: bool, key: String| {
        row()
            .key(key)
            .role("menuitemradio")
            .checked(on)
            .h(h::BUTTON_SMALL + 2.0)
            .px(sp::S2)
            .gap(sp::S2)
            .radius(r::SM)
            .items_center()
            .hover_fill(t.well)
            .child(el().w(sp::ICON).child(if on {
                icon(&icons::CHECK, sp::ICON).color(t.accent)
            } else {
                el()
            }))
            .child(text(label).font(ty::BASE_MEDIUM).color(t.ink))
    };
    let mut menu = col()
        .key("translation-menu")
        .role("menu")
        .w(220.0)
        .padding(6.0)
        .gap(2.0)
        .radius(r::MD)
        .fill(t.raise)
        .box_shadow(rune::Shadow {
            x: 0.0,
            y: 8.0,
            blur: 24.0,
            spread: 0.0,
            color: t.drop,
            inset: false,
        });
    for c in &codes {
        let code: TranslationCode = c.clone();
        let on = *c == s.core.primary;
        menu = menu.child(
            item(c.to_string(), on, format!("translation-{c}")).on_press(
                move |s: &mut AppState| {
                    dispatch(s, Action::TranslationSet(code.clone()), OperatorVia::Ui);
                    s.ui.picker_open = false;
                },
            ),
        );
    }
    menu = menu.child(
        text("Second language")
            .font(ty::META)
            .color(t.mute)
            .px(sp::S2)
            .pt(sp::S2)
            .pb(sp::S1),
    );
    menu = menu.child(
        item(
            "None".to_owned(),
            s.core.secondary.is_none(),
            "secondary-none".to_owned(),
        )
        .on_press(|s: &mut AppState| {
            dispatch(s, Action::SecondarySet(None), OperatorVia::Ui);
            s.ui.picker_open = false;
        }),
    );
    for c in codes.iter().filter(|c| **c != s.core.primary) {
        let code = c.clone();
        let on = s.core.secondary.as_ref() == Some(c);
        menu = menu.child(item(c.to_string(), on, format!("secondary-{c}")).on_press(
            move |s: &mut AppState| {
                dispatch(s, Action::SecondarySet(Some(code.clone())), OperatorVia::Ui);
                s.ui.picker_open = false;
            },
        ));
    }
    menu.absolute((width - 220.0 - 6.0).max(0.0), sp::ZONE_HEADER - 4.0)
        .on_escape(|s: &mut AppState, _: &mut rune::Tx| s.ui.picker_open = false)
}
