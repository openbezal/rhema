//! The builder's right column: the parts of a theme and the selected part's properties.

use rhema_program::theme::{Background, DualArrangement, ImageFit, LayoutKind, OverflowPolicy, RefPosition, Rgba, TextAlign, TextOverride, Transition, VAlign};
use rhema_program::{FracRect, Theme};
use rune::{El, Icon, ScrollSpec, Tx, col, icon, row, text};

use super::super::widgets::{Size, Variant, button, close_button, disabled, grow, zone, zone_header};
use super::fields::{Num, choice, color_row, commit, glyph, labelled, num, number, numbers, segments, toggle};
use super::place::{self, Part, rect_of, set_rect};
use super::sample::Sample;
use super::state::{Builder, ColorField, Menu, TextPart, ThemesState, default_outline, default_plate, default_reference_plate, default_shadow, stops, stops_mut};
use super::library::ChosenVideo;
use super::{ask_image, ask_video, by_hand, canvas, edit_draft};
use crate::theme::{NAVE, h, r, sp, ty};
use crate::{AppState, icons};

pub(super) fn view(s: &AppState, b: &Builder, w: f32, hgt: f32) -> El {
    let inner = w - 2.0 * sp::S4;
    let parts = zone("theme-parts")
        .child(zone_header("Parts", None).pr(sp::S4).child(grow()).child(close_button("themes-close").on_press(super::close)))
        .child(col().px(sp::S2).pb(sp::S2).gap(2.0).children(Part::ALL.map(|p| part_row(b, p))));
    let props = zone("theme-properties").grow(1.0).child(zone_header(b.part.label(), None)).child(
        col()
            .key(format!("properties-{}", b.part.key()))
            .grow(1.0)
            .min_h(0.0)
            .px(sp::S4)
            .pb(sp::S4)
            .clip_fade(0.0, 0.0, 0.0, 16.0)
            .scroll(ScrollSpec::default())
            .children(properties(&s.themes, b, inner)),
    );
    col().w(w).h(hgt).gap(sp::S2).min_h(0.0).child(parts).child(props)
}

fn part_icon(p: Part) -> &'static Icon {
    match p {
        Part::Layout => &icons::LAYOUT,
        Part::Background => &icons::IMAGE,
        Part::TextBox => &icons::BOX,
        Part::Reference => &icons::BOOKMARK,
        Part::Verse => &icons::TEXT,
        Part::Second => &icons::LANGUAGES,
    }
}

/// What a part is set to, in a word or two.
pub(super) fn summary(t: &Theme, p: Part) -> String {
    let font = |f: &Option<String>, size: f32| format!("{} {}", f.as_deref().unwrap_or(rhema_program::fonts::DEFAULT), size.round());
    match p {
        Part::Layout => match t.layout {
            LayoutKind::FullScreen => "Full screen".into(),
            LayoutKind::LowerThird { .. } => "Lower third".into(),
            LayoutKind::Free(_) => "By hand".into(),
        },
        Part::Background => match &t.background {
            Background::Transparent => "None".into(),
            Background::Solid { .. } => "Colour".into(),
            Background::Linear { .. } | Background::Radial { .. } => "Gradient".into(),
            Background::Image { .. } => "Image".into(),
            Background::Video { .. } => "Video".into(),
        },
        Part::TextBox => if t.plate.is_some() { "On" } else { "Off" }.into(),
        Part::Reference => font(&t.reference.family, t.reference.size),
        Part::Verse => font(&t.primary.family, t.primary.size),
        Part::Second if t.secondary == TextOverride::default() => "Same as the verse".into(),
        Part::Second => {
            let s = t.secondary_spec();
            font(&s.family, s.size)
        }
    }
}

fn part_row(b: &Builder, p: Part) -> El {
    let t = &*NAVE;
    let on = b.part == p;
    let mut it = row()
        .key(format!("part-{}", p.key()))
        .role("tab")
        .checked(on)
        .label(p.label())
        .focusable(true)
        .h(h::STATE_ITEM)
        .px(sp::S2)
        .gap(sp::S2)
        .radius(r::SM)
        .items_center()
        .hover_group()
        .child(icon(part_icon(p), sp::ICON).color(if on { t.accent } else { t.mute }))
        .child(text(p.label()).font(ty::BASE_MEDIUM).color(if on { t.ink } else { t.soft }).group_color(t.ink))
        .child(grow())
        .child(text(summary(b.draft(), p)).font(ty::META).color(if on { t.soft } else { t.mute }).truncate())
        .on_press(move |s: &mut AppState| {
            commit(s);
            select(s, p);
        });
    it = if on { it.fill(t.sel) } else { it.hover_fill(t.well) };
    it
}

/// Select a part, and show sample text it appears in.
pub(super) fn select(s: &mut AppState, p: Part) {
    if let Some(b) = &mut s.themes.builder {
        b.part = p;
        let shown = match (p, b.sample) {
            (Part::Second, sample) if !sample.dual() => Sample::Two,
            (Part::Verse | Part::Reference, Sample::Empty) => Sample::Short,
            (_, same) => same,
        };
        if shown != b.sample {
            b.sample = shown;
            b.page = 0;
        }
    }
    s.themes.menu = None;
}

/// A heading inside the properties.
fn group(name: &str) -> El {
    text(name.to_owned()).font(ty::META_STRONG).color(NAVE.mute).pt(sp::S4).pb(sp::S1)
}

fn note(s: &str) -> El {
    text(s.to_owned()).font(ty::META).color(NAVE.mute).wrap().pt(sp::S1).pb(sp::S1)
}

fn properties(s: &ThemesState, b: &Builder, w: f32) -> Vec<El> {
    match b.part {
        Part::Layout => layout(b, w),
        Part::Background => background(s, b),
        Part::TextBox => text_box(s, b, w),
        Part::Reference => reference(s, b, w),
        Part::Verse => verse(s, b, w),
        Part::Second => second(s, b, w),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Full,
    Band,
    Hand,
}

fn layout(b: &Builder, w: f32) -> Vec<El> {
    let t = b.draft();
    let kind = match t.layout {
        LayoutKind::FullScreen => Kind::Full,
        LayoutKind::LowerThird { .. } => Kind::Band,
        LayoutKind::Free(_) => Kind::Hand,
    };
    let mut out = vec![row().h(h::STATE_ITEM).items_center().child(segments(
        "layout",
        Some(kind),
        vec![choice(Kind::Full, "full", "Full screen"), choice(Kind::Band, "band", "Lower third"), choice(Kind::Hand, "hand", "By hand")],
        |s, k| match k {
            Kind::Hand => canvas::place_by_hand(s),
            _ => edit_draft(s, "", |t| {
                t.layout = match k {
                    Kind::Band => LayoutKind::LowerThird { band_height: 0.32 },
                    _ => LayoutKind::FullScreen,
                }
            }),
        },
    ))];
    match t.layout {
        LayoutKind::LowerThird { band_height } => out.push(number(
            b,
            num("band", "Height", band_height * 100.0, (10.0, 100.0, 1.0), "%", |t, v| {
                if let LayoutKind::LowerThird { band_height } = &mut t.layout {
                    *band_height = v / 100.0;
                }
            }),
        )),
        LayoutKind::Free(_) => out.push(note("Drag the verse, reference and text box on the picture to place them.")),
        LayoutKind::FullScreen => {}
    }
    let a = t.safe_area;
    let side = |id: &'static str, name: &'static str, v: f32, set: fn(&mut Theme, f32)| num(id, name, v * 100.0, (0.0, 40.0, 0.5), "%", move |t, v| set(t, v / 100.0));
    out.push(group("Keep clear of the edges"));
    out.push(numbers(
        b,
        w,
        vec![
            side("safe-left", "Left", a.left, |t, v| t.safe_area.left = v),
            side("safe-top", "Top", a.top, |t, v| t.safe_area.top = v),
            side("safe-right", "Right", a.right, |t, v| t.safe_area.right = v),
            side("safe-bottom", "Bottom", a.bottom, |t, v| t.safe_area.bottom = v),
        ],
    ));
    out.push(group("Long verses"));
    out.push(row().h(h::STATE_ITEM).items_center().child(segments(
        "overflow",
        Some(t.overflow),
        vec![choice(OverflowPolicy::Page, "pages", "Split into pages"), choice(OverflowPolicy::Shrink, "shrink", "Fit on one page")],
        |s, v| edit_draft(s, "", |t| t.overflow = v),
    )));
    out.push(number(b, num("min-size", "Shrink down to", t.min_font_pct * 100.0, (20.0, 100.0, 1.0), "%", |t, v| t.min_font_pct = v / 100.0)));
    out.push(number(b, num("floor", "Never below", t.floor_px, (8.0, 100.0, 1.0), "px", |t, v| t.floor_px = v)));
    change(b, &mut out);
    out
}

/// How one verse gives way to the next.
fn change(b: &Builder, out: &mut Vec<El>) {
    let now = b.draft().transition;
    out.push(group("When the screen changes"));
    out.push(row().h(h::STATE_ITEM).items_center().child(segments(
        "change",
        Some(now.is_cut()),
        vec![choice(true, "cut", "Cut"), choice(false, "fade", "Fade")],
        |s, cut| edit_draft(s, "", |t| {
            if cut != t.transition.is_cut() {
                t.transition = if cut { Transition::Cut } else { DEFAULT_FADE };
            }
        }),
    )));
    if let Transition::Fade { ms } = now {
        out.push(number(b, num("fade-length", "Length", ms as f32 / 1000.0, (0.05, 1.0, 0.05), "s", |t, v| t.transition = Transition::Fade { ms: (v * 1000.0).round() as u32 })));
        out.push(note("Verses, parts, Clear and Black all fade."));
    }
}

const DEFAULT_FADE: Transition = Transition::Fade { ms: 300 };

#[derive(Clone, Copy, PartialEq)]
enum Fill {
    None,
    Color,
    Gradient,
    Image,
    Video,
}

/// Switch the background's kind, carrying its colours over.
fn set_fill(t: &mut Theme, f: Fill) {
    let base = match t.background.base_color() {
        c if c.0[3] == 0 => Rgba::rgb(0x101a3a),
        c => c,
    };
    // An image and a video are shown alike, so going between them keeps how.
    let (fit, brightness, tint, fallback) = t.background.media().map_or((ImageFit::Cover, 0.7, None, base), |m| (m.fit, m.brightness, m.tint, m.fallback));
    t.background = match f {
        Fill::None => Background::Transparent,
        Fill::Color => Background::Solid { color: base },
        Fill::Gradient => Background::Linear { angle_deg: 180.0, stops: vec![(0.0, base), (1.0, Rgba::rgb(0x060912))] },
        Fill::Image => Background::Image { asset: String::new(), fit, brightness, tint, fallback },
        Fill::Video => Background::Video { asset: String::new(), fit, brightness, tint, fallback, source: None },
    };
}

/// Put `asset` behind the text, keeping how an earlier image was shown.
pub(super) fn set_image(t: &mut Theme, new: String) {
    if !matches!(t.background, Background::Image { .. }) {
        set_fill(t, Fill::Image);
    }
    if let Background::Image { asset, .. } = &mut t.background {
        *asset = new;
    }
}

/// Put this video behind the text, keeping how an earlier one was shown.
pub(super) fn set_video(t: &mut Theme, new: ChosenVideo) {
    if t.background.video().is_none() {
        set_fill(t, Fill::Video);
    }
    if let Background::Video { asset, source, .. } = &mut t.background {
        (*asset, *source) = (new.asset, new.source);
    }
}

fn background(s: &ThemesState, b: &Builder) -> Vec<El> {
    let t = b.draft();
    let fill = match &t.background {
        Background::Transparent => Fill::None,
        Background::Solid { .. } => Fill::Color,
        Background::Linear { .. } | Background::Radial { .. } => Fill::Gradient,
        Background::Image { .. } => Fill::Image,
        Background::Video { .. } => Fill::Video,
    };
    let mut out = vec![row().h(h::STATE_ITEM).items_center().child(segments(
        "background",
        Some(fill),
        vec![choice(Fill::None, "none", "None"), choice(Fill::Color, "color", "Colour"), choice(Fill::Gradient, "gradient", "Gradient"), choice(Fill::Image, "image", "Image"), choice(Fill::Video, "video", "Video")],
        |s, f| edit_draft(s, "", |t| {
            if !same_kind(&t.background, f) {
                set_fill(t, f);
            }
        }),
    ))];
    match &t.background {
        Background::Transparent => out.push(note("Only the text is sent, so it can sit over a camera picture. The squares show where it is see-through.")),
        Background::Solid { .. } => out.push(color_row(s, b, "Colour", ColorField::Background)),
        Background::Linear { .. } | Background::Radial { .. } => gradient(s, b, &mut out),
        Background::Video { asset, fit, brightness, tint, .. } => {
            let copying = b.copying.is_some();
            let name = if copying {
                "Copying the video…"
            } else if asset.is_empty() {
                "Choose a video"
            } else {
                "Change the video"
            };
            let choose = button(Some(name), Some(&icons::VIDEO), Variant::Neutral, Size::Small)
                .key("choose-video")
                .grow(1.0)
                .justify_center()
                .on_press(|_: &mut AppState, tx: &mut Tx| ask_video(tx));
            out.push(row().h(h::BUTTON + sp::S2).items_center().child(if copying { disabled(choose) } else { choose }));
            match &s.video_problem {
                Some(why) if !asset.is_empty() => out.push(note(&format!("{why} The colour behind it is shown instead.")).key("video-problem").role("alert").color(NAVE.danger)),
                _ => out.push(note("Loops without sound. MP4, MOV or GIF.")),
            }
            shown_as(s, b, (*fit, *brightness, tint.is_some()), "Colour over the video", &mut out);
        }
        Background::Image { asset, fit, brightness, tint, .. } => {
            let name = if asset.is_empty() { "Choose an image" } else { "Change the image" };
            out.push(
                row().h(h::BUTTON + sp::S2).items_center().child(
                    button(Some(name), Some(&icons::IMAGE), Variant::Neutral, Size::Small)
                        .key("choose-image")
                        .grow(1.0)
                        .justify_center()
                        .on_press(|_: &mut AppState, tx: &mut Tx| ask_image(tx)),
                ),
            );
            shown_as(s, b, (*fit, *brightness, tint.is_some()), "Colour over the image", &mut out);
        }
    }
    out
}

/// How an image or a video is shown: `fit`, brightness, and whether a colour lies over it.
fn shown_as(s: &ThemesState, b: &Builder, (fit, brightness, tinted): (ImageFit, f32, bool), over: &'static str, out: &mut Vec<El>) {
    out.push(labelled(
        "Size",
        segments(
            "image-fit",
            Some(fit),
            vec![choice(ImageFit::Cover, "cover", "Fill"), choice(ImageFit::Contain, "contain", "Whole"), choice(ImageFit::Stretch, "stretch", "Stretch")],
            |s, v| edit_draft(s, "", |t| {
                if let Some(m) = t.background.media_mut() {
                    *m.fit = v;
                }
            }),
        ),
    ));
    out.push(number(
        b,
        num("brightness", "Brightness", brightness * 100.0, (0.0, 100.0, 1.0), "%", |t, v| {
            if let Some(m) = t.background.media_mut() {
                *m.brightness = v / 100.0;
            }
        }),
    ));
    out.push(toggle("tint", over, tinted, |t, on| {
        if let Some(m) = t.background.media_mut() {
            *m.tint = on.then_some(Rgba([0x10, 0x1a, 0x3a, 0x80]));
        }
    }));
    if tinted {
        out.push(color_row(s, b, "Colour", ColorField::ImageTint));
    }
    out.push(color_row(s, b, "Behind it", ColorField::ImageFallback));
}

fn same_kind(b: &Background, f: Fill) -> bool {
    matches!(
        (b, f),
        (Background::Transparent, Fill::None)
            | (Background::Solid { .. }, Fill::Color)
            | (Background::Linear { .. } | Background::Radial { .. }, Fill::Gradient)
            | (Background::Image { .. }, Fill::Image)
            | (Background::Video { .. }, Fill::Video)
    )
}

fn gradient(s: &ThemesState, b: &Builder, out: &mut Vec<El>) {
    let t = b.draft();
    let round = matches!(t.background, Background::Radial { .. });
    out.push(labelled(
        "Shape",
        segments("gradient", Some(round), vec![choice(false, "straight", "Straight"), choice(true, "round", "Round")], |s, round| {
            edit_draft(s, "", |t| {
                let stops = stops(&t.background).cloned().unwrap_or_default();
                t.background = if round { Background::Radial { stops } } else { Background::Linear { angle_deg: 180.0, stops } };
            });
        }),
    ));
    if let Background::Linear { angle_deg, .. } = t.background {
        out.push(number(
            b,
            num("angle", "Direction", angle_deg, (0.0, 359.0, 1.0), "°", |t, v| {
                if let Background::Linear { angle_deg, .. } = &mut t.background {
                    *angle_deg = v;
                }
            }),
        ));
    }
    out.push(group("Colours"));
    let list = stops(&t.background).cloned().unwrap_or_default();
    const NAMES: [&str; 8] = ["1st", "2nd", "3rd", "4th", "5th", "6th", "7th", "8th"];
    for (i, (at, _)) in list.iter().enumerate().take(NAMES.len()) {
        let mut line = color_row(s, b, NAMES[i], ColorField::Stop(i));
        if list.len() > 2 {
            line = line.child(
                button(None, Some(&icons::X), Variant::Quiet, Size::Small)
                    .key(format!("stop-remove-{i}"))
                    .label("Remove this colour")
                    .on_press(move |s: &mut AppState| {
                        s.themes.menu = None;
                        edit_draft(s, "", |t| {
                            if let Some(st) = stops_mut(&mut t.background) {
                                st.remove(i);
                            }
                        });
                    }),
            );
        }
        out.push(line);
        // A stop stays between its neighbours, so dragging one never swaps two colours.
        let lo = i.checked_sub(1).map_or(0.0, |p| list[p].0);
        let hi = list.get(i + 1).map_or(1.0, |n| n.0);
        out.push(number(
            b,
            num(format!("stop-{i}"), "Starts at", at * 100.0, (0.0, 100.0, 1.0), "%", move |t, v| {
                if let Some(s) = stops_mut(&mut t.background).and_then(|s| s.get_mut(i)) {
                    s.0 = (v / 100.0).clamp(lo, hi);
                }
            }),
        ));
    }
    if list.len() < rhema_program::sanitize::MAX_STOPS {
        out.push(
            row().h(h::BUTTON + sp::S2).items_center().child(
                button(Some("Add a colour"), Some(&icons::PLUS), Variant::Quiet, Size::Small).key("stop-add").ml(-10.0).on_press(|s: &mut AppState| {
                    edit_draft(s, "", |t| {
                        if let Some(st) = stops_mut(&mut t.background)
                            && let [.., a, z] = st.as_slice()
                        {
                            let mid = ((a.0 + z.0) / 2.0, mix(a.1, z.1));
                            st.insert(st.len() - 1, mid);
                        }
                    });
                }),
            ),
        );
    }
}

fn mix(a: Rgba, b: Rgba) -> Rgba {
    Rgba(std::array::from_fn(|i| ((a.0[i] as u16 + b.0[i] as u16) / 2) as u8))
}

fn text_box(s: &ThemesState, b: &Builder, w: f32) -> Vec<El> {
    let t = b.draft();
    let mut out = vec![toggle("plate", "Show a box behind the text", t.plate.is_some(), |t, on| t.plate = on.then(default_plate))];
    if let Some(p) = t.plate {
        out.push(color_row(s, b, "Colour", ColorField::TextBox));
        out.push(number(b, num("plate-radius", "Round corners", p.radius, (0.0, 80.0, 1.0), "px", |t, v| {
            if let Some(p) = &mut t.plate {
                p.radius = v;
            }
        })));
        if !by_hand(t) {
            out.push(number(b, num("plate-padding", "Space inside", p.padding, (0.0, 120.0, 1.0), "px", |t, v| {
                if let Some(p) = &mut t.plate {
                    p.padding = v;
                }
            })));
        }
    }
    position(b, Part::TextBox, w, &mut out);
    out
}

/// Exact numbers for a part placed by hand.
fn position(b: &Builder, part: Part, w: f32, out: &mut Vec<El>) {
    let LayoutKind::Free(boxes) = b.draft().layout else { return };
    let dual = b.sample.dual();
    if part == Part::Second && boxes.second.is_none() {
        return;
    }
    let at = rect_of(&boxes, part, dual);
    let field = |id: &str, name: &'static str, v: f32, set: fn(&mut FracRect, f32)| -> Num {
        num(format!("{}-{id}", part.key()), name, v * 100.0, (0.0, 100.0, 0.1), "%", move |t: &mut Theme, v| {
            if let LayoutKind::Free(b) = &mut t.layout {
                let mut to = rect_of(b, part, dual);
                set(&mut to, v / 100.0);
                *b = set_rect(b, part, dual, to.in_frame());
            }
        })
    };
    out.push(group("Position"));
    out.push(numbers(
        b,
        w,
        vec![
            field("x", "From left", at.x, |r, v| r.x = v),
            field("y", "From top", at.y, |r, v| r.y = v),
            field("w", "Width", at.w, |r, v| r.w = v),
            field("h", "Height", at.h, |r, v| r.h = v),
        ],
    ));
}

fn reference(s: &ThemesState, b: &Builder, w: f32) -> Vec<El> {
    let t = b.draft();
    let mut out = Vec::new();
    if !by_hand(t) {
        out.push(labelled(
            "Place",
            segments(
                "ref-place",
                Some(t.reference_position),
                vec![choice(RefPosition::Above, "above", "Above"), choice(RefPosition::Below, "below", "Below")],
                |s, v| edit_draft(s, "", |t| t.reference_position = v),
            ),
        ));
        out.push(number(b, num("ref-gap", "Space between", t.reference_gap, (0.0, 200.0, 1.0), "px", |t, v| t.reference_gap = v)));
    }
    out.push(toggle("ref-box", "Put it in its own box", t.reference_plate.is_some(), |t, on| t.reference_plate = on.then(default_reference_plate)));
    if let Some(p) = t.reference_plate {
        out.push(color_row(s, b, "Box colour", ColorField::ReferenceBox));
        out.push(number(b, num("ref-box-radius", "Round corners", p.radius, (0.0, 80.0, 1.0), "px", |t, v| {
            if let Some(p) = &mut t.reference_plate {
                p.radius = v;
            }
        })));
        out.push(number(b, num("ref-box-padding", "Space inside", p.padding, (0.0, 120.0, 1.0), "px", |t, v| {
            if let Some(p) = &mut t.reference_plate {
                p.padding = v;
            }
        })));
    }
    out.push(toggle("ref-translation", "Show the translation", t.show_translation, |t, on| t.show_translation = on));
    out.push(toggle("ref-verse", "Show the verse number", !t.hide_verse, |t, on| t.hide_verse = !on));
    style(s, b, TextPart::Reference, &mut out);
    position(b, Part::Reference, w, &mut out);
    out
}

fn verse(s: &ThemesState, b: &Builder, w: f32) -> Vec<El> {
    let t = b.draft();
    let mut out = Vec::new();
    style(s, b, TextPart::Verse, &mut out);
    position(b, Part::Verse, w, &mut out);
    out.push(group("Verse numbers"));
    let n = t.verse_numbers;
    out.push(toggle("numbers", "Show when there is more than one verse", n.show, |t, on| t.verse_numbers.show = on));
    if n.show {
        out.push(number(b, num("numbers-size", "Size", n.scale * 100.0, (20.0, 150.0, 1.0), "%", |t, v| t.verse_numbers.scale = v / 100.0)));
        out.push(color_row(s, b, "Colour", ColorField::VerseNumbers));
    }
    out
}

fn second(s: &ThemesState, b: &Builder, w: f32) -> Vec<El> {
    let t = b.draft();
    let same = t.secondary == TextOverride::default();
    let mut out = Vec::new();
    let own_box = matches!(t.layout, LayoutKind::Free(f) if f.second.is_some());
    if own_box {
        position(b, Part::Second, w, &mut out);
    } else {
        out.push(labelled(
            "Place",
            segments(
                "dual",
                Some(t.dual.arrangement),
                vec![choice(DualArrangement::Stacked, "stacked", "Below"), choice(DualArrangement::SideBySide, "side", "Beside")],
                |s, v| edit_draft(s, "", |t| t.dual.arrangement = v),
            ),
        ));
        out.push(number(b, num("dual-share", "Verse takes", t.dual.primary_share * 100.0, (10.0, 90.0, 1.0), "%", |t, v| t.dual.primary_share = v / 100.0)));
        out.push(number(b, num("dual-gap", "Space between", t.dual.gap, (0.0, 200.0, 1.0), "px", |t, v| t.dual.gap = v)));
    }
    out.push(toggle("second-same", "Same style as the verse", same, |t, same| {
        if same {
            t.secondary = TextOverride::default();
        } else {
            // Something must differ for the switch to stay off; a little smaller is the usual wish.
            t.secondary.size = Some((t.primary.size * 0.85).round());
        }
    }));
    if !same {
        style(s, b, TextPart::Second, &mut out);
    }
    out
}

/// Every text style control (OUT-71).
fn style(s: &ThemesState, b: &Builder, p: TextPart, out: &mut Vec<El>) {
    let t = &*NAVE;
    let v = p.get(b.draft());
    let id = p.key();
    let open = s.menu == Some(Menu::Font(p));
    let family = v.family.clone().unwrap_or_else(|| rhema_program::fonts::DEFAULT.to_owned());
    if !out.is_empty() {
        out.push(group("Text"));
    }
    out.push(labelled(
        "Font",
        row()
            .key(format!("font-{id}"))
            .role("button")
            .label(format!("Font: {family}"))
            .focusable(true)
            .grow(1.0)
            .min_w(0.0)
            .h(h::BUTTON_SMALL)
            .px(sp::S2)
            .gap(sp::S2)
            .radius(r::SM)
            .items_center()
            .fill(if open { t.hover } else { t.well })
            .hover_fill(t.hover)
            .child(text(family).font(ty::SMALL_BUTTON).color(t.ink).truncate())
            .child(grow())
            .child(icon(&icons::DOWN, 14.0).color(t.mute))
            .on_press(move |s: &mut AppState| {
                commit(s);
                s.themes.menu = (!open).then_some(Menu::Font(p));
            }),
    ));
    let n = |name: &str, label: &'static str, value: f32, range: (f32, f32, f32), unit: &'static str, set: fn(&mut rhema_program::theme::TextSpec, f32)| {
        number(b, num(format!("{id}-{name}"), label, value, range, unit, move |t, v| p.edit(t, |s| set(s, v))))
    };
    out.push(n("size", "Largest size", v.size, (12.0, 200.0, 1.0), "px", |s, v| s.size = v));
    out.push(n("weight", "Thickness", v.weight, (100.0, 900.0, 100.0), "", |s, v| s.weight = v));
    out.push(color_row(s, b, "Colour", ColorField::Text(p)));
    out.push(labelled(
        "Line up",
        segments(
            &format!("{id}-align"),
            Some(v.align),
            vec![
                glyph(TextAlign::Left, "left", "Left", &icons::ALIGN_LEFT),
                glyph(TextAlign::Center, "center", "Centre", &icons::ALIGN_CENTER),
                glyph(TextAlign::Right, "right", "Right", &icons::ALIGN_RIGHT),
                glyph(TextAlign::Justify, "justify", "Both edges", &icons::ALIGN_JUSTIFY),
            ],
            move |s, v| edit_draft(s, "", |t| p.edit(t, |s| s.align = v)),
        ),
    ));
    if p != TextPart::Reference || by_hand(b.draft()) {
        out.push(labelled(
            "Up and down",
            segments(
                &format!("{id}-valign"),
                Some(v.valign),
                vec![
                    glyph(VAlign::Top, "top", "Top", &icons::VALIGN_TOP),
                    glyph(VAlign::Center, "middle", "Middle", &icons::VALIGN_CENTER),
                    glyph(VAlign::Bottom, "bottom", "Bottom", &icons::VALIGN_BOTTOM),
                ],
                move |s, v| edit_draft(s, "", |t| p.edit(t, |s| s.valign = v)),
            ),
        ));
    }
    let line = if v.line_height == 0.0 { 1.25 } else { v.line_height };
    out.push(n("line", "Line spacing", line, (0.8, 2.5, 0.05), "", |s, v| s.line_height = v));
    out.push(n("tracking", "Letter spacing", v.tracking, (-5.0, 20.0, 0.5), "px", |s, v| s.tracking = v));
    out.push(toggle(&format!("{id}-italic"), "Italic", v.italic, move |t, on| p.edit(t, |s| s.italic = on)));
    out.push(toggle(&format!("{id}-caps"), "Capital letters", v.uppercase, move |t, on| p.edit(t, |s| s.uppercase = on)));
    out.push(toggle(&format!("{id}-shadow"), "Shadow", v.shadow.is_some(), move |t, on| p.edit(t, |s| s.shadow = on.then(default_shadow))));
    if let Some(sh) = v.shadow {
        out.push(color_row(s, b, "Colour", ColorField::Shadow(p)));
        out.push(n("shadow-blur", "Softness", sh.blur, (0.0, 60.0, 1.0), "px", |s, v| {
            if let Some(x) = &mut s.shadow {
                x.blur = v;
            }
        }));
        out.push(n("shadow-x", "Across", sh.dx, (-30.0, 30.0, 1.0), "px", |s, v| {
            if let Some(x) = &mut s.shadow {
                x.dx = v;
            }
        }));
        out.push(n("shadow-y", "Down", sh.dy, (-30.0, 30.0, 1.0), "px", |s, v| {
            if let Some(x) = &mut s.shadow {
                x.dy = v;
            }
        }));
    }
    out.push(toggle(&format!("{id}-outline"), "Outline", v.outline.is_some(), move |t, on| p.edit(t, |s| s.outline = on.then(default_outline))));
    if let Some(o) = v.outline {
        out.push(color_row(s, b, "Colour", ColorField::Outline(p)));
        out.push(n("outline-width", "Width", o.width, (0.5, 20.0, 0.5), "px", |s, v| {
            if let Some(x) = &mut s.outline {
                x.width = v;
            }
        }));
    }
}

/// The boxes a drag starts from.
pub(super) fn boxes_now(b: &Builder, part: Part) -> rhema_program::FreeBoxes {
    let (scene, _) = b.sample.scene(b.draft(), b.page, None);
    let boxes = place::boxes(b.draft(), &scene);
    // With two languages on screen each can have its own box; moving anything else leaves
    // them sharing one.
    if b.sample.dual() && matches!(part, Part::Verse | Part::Second) { place::split_second(b.draft(), boxes, &scene) } else { boxes }
}
