use std::path::PathBuf;

use rhema_program::theme::{Background, CLASSIC_DARK, ImageFit, Rgba, Transition};

use rhema_output::Videos;

use super::*;

fn lib() -> Library<MemoryStore> {
    Library::new(MemoryStore::default(), Videos::default())
}

fn import(l: &mut Library<MemoryStore>, file: &std::path::Path) -> Result<Arc<Theme>, String> {
    let t = l.read_file(file)()?;
    l.import(t)
}

fn draft(name: &str) -> Theme {
    Theme { id: String::new(), name: name.into(), builtin: false, ..Theme::classic_dark() }
}

/// A folder of its own for one test, removed afterwards.
struct Folder(PathBuf);
impl Folder {
    fn new() -> Folder {
        let p = std::env::temp_dir().join(format!("rhema-themes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        Folder(p)
    }
    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn png(shade: u8) -> Vec<u8> {
    rune::encode_png_rgba8(8, 4, &[shade; 8 * 4 * 4]).unwrap()
}

#[test]
fn every_save_is_a_new_revision() {
    let mut l = lib();
    let a = l.save(&draft("Easter")).unwrap();
    let mut next = (*a).clone();
    next.primary.size = 90.0;
    let b = l.save(&next).unwrap();
    assert_eq!((b.id.as_str(), b.rev), (a.id.as_str(), a.rev + 1));
    assert_eq!(l.all().len(), 4, "the same theme, not another one");
    // Even from a draft opened before another save.
    assert_eq!(l.save(&next).unwrap().rev, a.rev + 2);
}

#[test]
fn built_ins_are_read_only() {
    let mut l = lib();
    let before = l.all();
    assert_eq!(l.rename(CLASSIC_DARK, "Mine").unwrap_err(), READ_ONLY);
    assert_eq!(l.remove(CLASSIC_DARK).unwrap_err(), READ_ONLY);
    let edited = Theme { name: "Mine".into(), ..Theme::classic_dark() };
    assert_eq!(l.save(&edited).unwrap_err(), READ_ONLY);
    assert_eq!(l.all(), before);
}

#[test]
fn names_stay_unique_whatever_the_case() {
    let mut l = lib();
    let a = l.save(&draft("Easter")).unwrap();
    assert!(l.save(&draft("EASTER")).unwrap_err().contains("already"));
    assert!(l.save(&draft("  ")).is_err());
    assert_eq!(l.duplicate(&a.id).unwrap().name, "Easter copy");
    assert_eq!(l.duplicate(&a.id).unwrap().name, "Easter copy 2");
    assert_eq!(l.free_name("Easter copy 2"), "Easter copy 3");
    assert_eq!(l.rename(&a.id, "easter").unwrap().name, "easter", "its own name in another case is fine");
}

#[test]
fn export_then_import_round_trips_with_its_image() {
    let dir = Folder::new();
    let mut l = lib();
    std::fs::write(dir.file("sky.png"), png(200)).unwrap();
    let asset = l.add_image(&dir.file("sky.png")).unwrap();
    let mut t = draft("Sky");
    t.background = Background::Image { asset: asset.clone(), fit: ImageFit::Contain, brightness: 0.5, tint: Some(Rgba([1, 2, 3, 4])), fallback: Rgba::BLACK };
    let t = l.save(&t).unwrap();
    l.export(&t.id, &dir.file("sky.rhematheme")).unwrap()().unwrap();

    let mut other = lib();
    let back = import(&mut other, &dir.file("sky.rhematheme")).unwrap();
    assert_eq!(Theme { id: t.id.clone(), ..(*back).clone() }, *t);
    assert!(other.image(&asset).is_some());
    // The same file again is another theme beside the first.
    let twice = import(&mut other, &dir.file("sky.rhematheme")).unwrap();
    assert!(twice.id != back.id && twice.name == "Sky 2");
    // Built-ins can be shared too, and arrive as the operator's own.
    l.export(CLASSIC_DARK, &dir.file("c.rhematheme")).unwrap()().unwrap();
    let c = import(&mut other, &dir.file("c.rhematheme")).unwrap();
    assert!(!c.builtin && c.name == "Classic Dark 2");
}

#[test]
fn a_bad_file_says_so_and_changes_nothing() {
    let dir = Folder::new();
    let mut l = lib();
    let good = l.save(&draft("Good")).unwrap();
    let f = dir.file("x.rhematheme");
    l.export(&good.id, &f).unwrap()().unwrap();
    let whole = std::fs::read(&f).unwrap();
    let doc = |json: &str| zip::small(&[("theme.json", json.as_bytes())]);
    let picture = serde_json::to_string(&Theme {
        background: Background::Image { asset: "../../etc/passwd".into(), fit: ImageFit::Cover, brightness: 1.0, tint: None, fallback: Rgba::BLACK },
        ..draft("P")
    })
    .unwrap();
    for (bytes, says) in [
        (b"hello".to_vec(), "isn't a Rhema theme"),
        (Vec::new(), "isn't a Rhema theme"),
        (whole[..whole.len() / 2].to_vec(), "damaged"),
        (doc("not json"), "damaged"),
        (doc("{}"), "isn't a Rhema theme"),
        (doc(r#"{"schema_version":99}"#), "newer version"),
        (doc(r#"{"schema_version":1,"name":"Half"}"#), "damaged"),
        (doc(&picture), "missing its background image"),
    ] {
        std::fs::write(&f, bytes).unwrap();
        let before = l.all();
        let err = import(&mut l, &f).unwrap_err();
        assert!(err.contains(says), "{err}");
        assert_eq!(l.all(), before);
    }
    assert!(import(&mut l, &dir.file("missing")).is_err());
    std::fs::write(&f, b"GIF89a nonsense").unwrap();
    assert!(l.add_image(&f).unwrap_err().contains("can't be used"));
}

#[test]
fn an_imported_theme_is_made_safe() {
    let dir = Folder::new();
    let mut l = lib();
    let mut json = serde_json::to_value(draft("Wild")).unwrap();
    json["primary"]["size"] = 99999.0.into();
    json["safe_area"]["left"] = 5.0.into();
    json["background"]["stops"] = serde_json::json!([]);
    let f = dir.file("wild.rhematheme");
    std::fs::write(&f, zip::small(&[("theme.json", json.to_string().as_bytes())])).unwrap();
    let t = import(&mut l, &f).unwrap();
    assert_eq!(*t, (*t).clone().sanitized());
    assert!(t.primary.size <= 400.0 && t.safe_area.left <= 0.4);
}

/// A theme file from before there were fades cuts, and one that fades still opens in that Rhema.
#[test]
fn old_theme_files_cut_and_new_ones_keep_their_fade() {
    let dir = Folder::new();
    let mut l = lib();
    let mut json = serde_json::to_value(draft("Old")).unwrap();
    assert!(json.as_object_mut().unwrap().remove("transition").is_none(), "a cut is not even written");
    let f = dir.file("old.rhematheme");
    std::fs::write(&f, zip::small(&[("theme.json", json.to_string().as_bytes())])).unwrap();
    assert_eq!(import(&mut l, &f).unwrap().transition, Transition::Cut);
    let t = l.save(&Theme { transition: Transition::Fade { ms: 400 }, ..draft("New") }).unwrap();
    assert_eq!(t.schema_version, 1);
    l.export(&t.id, &f).unwrap()().unwrap();
    assert_eq!(import(&mut lib(), &f).unwrap().transition, Transition::Fade { ms: 400 });
}

#[test]
fn themes_survive_in_the_store() {
    let mut store = MemoryStore::default();
    store.save(&[Arc::new(Theme { id: "a".into(), rev: 7, ..draft("Kept") }), Arc::new(Theme { id: "a".into(), ..draft("kept") })]).unwrap();
    let l = Library::new(store, Videos::default());
    let own: Vec<_> = l.all().into_iter().filter(|t| !t.builtin).collect();
    assert_eq!((own[0].id.as_str(), own[0].rev), ("a", 7));
    assert!(own[1].id != "a" && own[1].name == "kept 2", "a clash is repaired, not dropped");
}

fn fixture(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../rhema-output/tests/fixtures").join(name)
}

fn with_video(name: &str, v: &rhema_ui::themes::ChosenVideo) -> Theme {
    let background = Background::Video { asset: v.asset.clone(), fit: ImageFit::Cover, brightness: 0.6, tint: None, fallback: Rgba::rgb(0x203040), source: v.source.clone() };
    Theme { background, ..draft(name) }
}

#[test]
fn a_video_is_kept_by_what_is_in_it_and_travels_with_its_theme() {
    let dir = Folder::new();
    for file in ["bar.mp4", "bar.gif", "bar-with-sound.mov"] {
        let mut l = lib();
        let v = l.add_video(&fixture(file))().unwrap();
        assert_eq!((v.asset.len(), &v.source), (64, &None));
        let kept = l.video(&v.asset).unwrap();
        assert!(kept.file_stem().unwrap() == v.asset.as_str() && kept.extension() == fixture(file).extension());
        assert_eq!(std::fs::read(&kept).unwrap(), std::fs::read(fixture(file)).unwrap());
        assert!(l.image(&v.asset).is_some(), "its first picture, for the gallery");
        // As if the file had been used where it was: that place must not leave this computer.
        let t = l.save(&with_video("Sea", &rhema_ui::themes::ChosenVideo { source: Some("/Users/me/sea.mp4".into()), ..v.clone() })).unwrap();
        assert_eq!(t.schema_version, 2, "an older Rhema leaves it alone");
        let f = dir.file("sea.rhematheme");
        l.export(&t.id, &f).unwrap()().unwrap();
        assert!(!std::fs::read(&f).unwrap().windows(9).any(|w| w == b"/Users/me"));

        let mut other = lib();
        let back = import(&mut other, &f).unwrap();
        assert_eq!(back.background, with_video("", &v).background);
        assert_eq!(std::fs::read(other.video(&v.asset).unwrap()).unwrap(), std::fs::read(fixture(file)).unwrap());
        assert!(other.image(&v.asset).is_some());

        // Damaged on the way: nothing is kept.
        let mut bytes = std::fs::read(&f).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0xff;
        std::fs::write(&f, bytes).unwrap();
        let mut third = lib();
        assert!(import(&mut third, &f).unwrap_err().contains("damaged"));
        let left = std::fs::read_dir(third.store.assets().folder()).map_or(0, |d| d.count());
        assert_eq!((third.video(&v.asset), left), (None, 0));

        // Gone from this computer: it says so and leaves no file behind.
        std::fs::remove_file(kept).unwrap();
        let f = dir.file("gone.rhematheme");
        assert!(l.export(&t.id, &f).unwrap()().unwrap_err().contains("missing"));
        assert!(!f.exists());
    }
}

#[test]
fn a_file_that_is_no_video_is_refused_in_plain_words() {
    let (dir, l) = (Folder::new(), lib());
    std::fs::write(dir.file("a.mp4"), b"nonsense").unwrap();
    assert!(l.add_video(&dir.file("a.mp4"))().unwrap_err().contains("can't be played"));
    assert!(l.add_video(&dir.file("none.mp4"))().unwrap_err().contains("could not be opened"));
    // Sparse, so they take no room.
    for (name, len, says) in [("big.mp4", films::MAX_BYTES + 1, "over 2 GB"), ("big.gif", 50 * 1024 * 1024 + 1, "over 50 MB")] {
        std::fs::write(dir.file(name), b"GIF89a").unwrap();
        std::fs::File::options().write(true).open(dir.file(name)).unwrap().set_len(len).unwrap();
        assert!(l.add_video(&dir.file(name))().unwrap_err().contains(says), "{name}");
    }
    assert!(!l.store.assets().folder().exists(), "nothing was copied");
}

#[test]
fn only_themes_with_a_video_need_this_version() {
    let mut l = lib();
    assert_eq!(l.save(&draft("Plain")).unwrap().schema_version, 1);
}
