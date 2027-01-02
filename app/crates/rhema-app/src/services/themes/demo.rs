//! Example themes and scenes for `--demo` and for pictures of the Themes screen.

use rhema_core::OutputKind;
use rhema_program::Theme;
use rhema_program::theme::{ImageFit, Background, DualArrangement, FracRect, FreeBoxes, Insets, LayoutKind, Plate, RefPosition, Rgba, TextAlign, TextShadow, VAlign, Transition};
use rhema_ui::AppState;
use rhema_ui::themes::{self, Part, Sample};

fn themes() -> Vec<Theme> {
    let from = |t: Theme, name: &str| Theme { id: String::new(), name: name.into(), builtin: false, ..t };
    let linear = |angle_deg: f32, stops: &[(f32, u32)]| Background::Linear { angle_deg, stops: stops.iter().map(|s| (s.0, Rgba::rgb(s.1))).collect() };

    let mut morning = from(Theme::classic_dark(), "Sunday Morning");
    morning.background = linear(160.0, &[(0.0, 0x1d4e5f), (0.55, 0x17344f), (1.0, 0x0d1a2e)]);
    morning.primary.size = 80.0;
    morning.primary.weight = 600.0;
    morning.reference.color = Rgba::rgb(0xffd9a0);

    let mut evening = from(Theme::classic_dark(), "Evening Service");
    evening.background = Background::Radial { stops: vec![(0.0, Rgba::rgb(0x4a2545)), (1.0, Rgba::rgb(0x150d1c))] };
    evening.primary.family = Some("Newsreader".into());
    evening.primary.weight = 400.0;
    evening.primary.size = 84.0;
    evening.reference.color = Rgba::rgb(0xe9b7c8);
    evening.reference_position = RefPosition::Below;

    let mut easter = from(Theme::modern_light(), "Easter");
    easter.background = linear(180.0, &[(0.0, 0xfdf3df), (1.0, 0xf3d9b8)]);
    easter.primary.color = Rgba::rgb(0x4b2e1c);
    easter.primary.family = Some("Newsreader".into());
    easter.primary.size = 84.0;
    easter.reference.color = Rgba::rgb(0xa8571f);

    // Placed by hand: a panel on the left, the picture side left clear.
    let mut youth = from(Theme::classic_dark(), "Youth");
    youth.background = linear(120.0, &[(0.0, 0x2b1b6b), (0.6, 0x5b2a8c), (1.0, 0xc2456f)]);
    youth.layout = LayoutKind::Free(FreeBoxes {
        text_box: FracRect::new(0.05, 0.12, 0.62, 0.76),
        reference: FracRect::new(0.09, 0.19, 0.54, 0.07),
        verse: FracRect::new(0.09, 0.3, 0.54, 0.51),
        second: None,
    });
    youth.plate = Some(Plate { color: Rgba([0x12, 0x0a, 0x2e, 0xb8]), radius: 28.0, padding: 0.0 });
    youth.primary.align = TextAlign::Left;
    youth.primary.valign = VAlign::Top;
    youth.primary.weight = 800.0;
    youth.primary.size = 84.0;
    youth.primary.line_height = 1.15;
    youth.primary.shadow = None;
    youth.reference.align = TextAlign::Left;
    youth.reference.color = Rgba::rgb(0xffd166);

    let mut stream = from(Theme::lower_thirds(), "Stream");
    stream.safe_area = Insets { left: 0.05, top: 0.05, right: 0.05, bottom: 0.07 };
    stream.layout = LayoutKind::LowerThird { band_height: 0.34 };
    stream.plate = Some(Plate { color: Rgba([0x0d, 0x1a, 0x2e, 0xe6]), radius: 14.0, padding: 32.0 });
    stream.reference_plate = Some(Plate { color: Rgba::rgb(0x8fd3ff), radius: 10.0, padding: 20.0 });
    stream.dual.arrangement = DualArrangement::SideBySide;

    let mut plain = from(Theme::classic_dark(), "Prayer Meeting");
    plain.background = Background::Solid { color: Rgba::rgb(0x16211c) };
    plain.primary.color = Rgba::rgb(0xe9f0e6);
    plain.primary.shadow = Some(TextShadow { dx: 0.0, dy: 2.0, blur: 4.0, color: Rgba([0, 0, 0, 0x66]) });
    plain.reference.color = Rgba::rgb(0x9fc9a8);
    plain.primary.size = 68.0;

    vec![morning, evening, easter, youth, stream, plain]
}

/// Add the example themes; Sunday Morning is on the main output and Stream on the stream.
pub fn seed(s: &mut AppState) {
    let mut stream = None;
    for t in themes() {
        // The names are new, so this only fails when themes can't be kept at all.
        if let Ok(kept) = s.services.themes.save(&t) {
            match kept.name.as_str() {
                "Stream" => stream = Some(kept.id.clone()),
                "Sunday Morning" => s.themes.selected = Some(kept.id.clone()),
                _ => {}
            }
        }
    }
    themes::publish(s, None);
    if let Some(theme) = stream {
        let mut settings = s.outputs.settings.clone();
        let id = settings.outputs.iter().find(|o| o.name == "Livestream").map(|o| o.id);
        let id = id.unwrap_or_else(|| settings.add(OutputKind::Ndi));
        if let Some(o) = settings.get_mut(id) {
            o.name = "Livestream".into();
            o.theme = theme;
        }
        rhema_ui::outputs::load(s, settings);
    }
    if let Some(id) = s.themes.selected.clone() {
        themes::use_on_main(s, &id);
    }
}

fn id_of(s: &AppState, name: &str) -> String {
    s.services.themes.all().iter().find(|t| t.name == name).map(|t| t.id.clone()).unwrap_or_default()
}

/// The demo desk with the gallery open.
pub fn gallery(s: &mut AppState) {
    crate::demo::seed(s);
    themes::open_gallery(s);
}

/// The demo desk with a theme being edited.
pub fn builder(s: &mut AppState) {
    gallery(s);
    let id = id_of(s, "Youth");
    themes::edit(s, &id);
    if let Some(b) = &mut s.themes.builder {
        b.part = Part::Verse;
        b.sample = Sample::Short;
        b.edit("", |t| t.primary.size = 88.0);
    }
}

/// How a theme changes from one verse to the next, in the builder.
pub fn builder_fade(s: &mut AppState) {
    builder(s);
    if let Some(b) = &mut s.themes.builder {
        b.part = Part::Layout;
        b.edit("", |t| t.transition = Transition::Fade { ms: 300 });
    }
}

/// Sunday Morning over the video named by `RHEMA_DEMO_VIDEO`. Without one, no file is chosen yet.
fn with_video(s: &mut AppState) -> Option<Theme> {
    crate::demo::seed(s);
    let mut t = (*themes::find(s, &id_of(s, "Sunday Morning"))?).clone();
    let file = std::env::var_os("RHEMA_DEMO_VIDEO");
    let video = file.and_then(|f| s.services.themes.add_video(std::path::Path::new(&f))().ok());
    let (asset, source) = video.map(|v| (v.asset, v.source)).unwrap_or_default();
    t.background = Background::Video { asset, fit: ImageFit::Cover, brightness: 0.7, tint: None, fallback: Rgba::rgb(0x101a3a), source };
    let kept = s.services.themes.save(&t).ok()?;
    themes::publish(s, None);
    Some((*kept).clone())
}

/// The demo desk with a video behind the main output.
pub fn desk_video(s: &mut AppState) {
    with_video(s);
}

pub fn gallery_video(s: &mut AppState) {
    with_video(s);
    themes::open_gallery(s);
}

/// A theme's video in the builder.
pub fn builder_video(s: &mut AppState) {
    let Some(t) = with_video(s) else { return };
    themes::open_gallery(s);
    themes::edit(s, &t.id);
    if let Some(b) = &mut s.themes.builder {
        b.part = Part::Background;
        b.sample = Sample::Short;
    }
}
