use std::path::PathBuf;

use rhema_program::theme::{Background, CLASSIC_DARK, ImageFit, Rgba};

use super::*;

fn lib() -> Library<MemoryStore> {
    Library::new(MemoryStore::default())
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
    l.export(&t.id, &dir.file("sky.rhematheme")).unwrap();

    let mut other = lib();
    let back = other.import(&dir.file("sky.rhematheme")).unwrap();
    assert_eq!(Theme { id: t.id.clone(), ..(*back).clone() }, *t);
    assert!(other.image(&asset).is_some());
    // The same file again is another theme beside the first.
    let twice = other.import(&dir.file("sky.rhematheme")).unwrap();
    assert!(twice.id != back.id && twice.name == "Sky 2");
    // Built-ins can be shared too, and arrive as the operator's own.
    l.export(CLASSIC_DARK, &dir.file("c.rhematheme")).unwrap();
    let c = other.import(&dir.file("c.rhematheme")).unwrap();
    assert!(!c.builtin && c.name == "Classic Dark 2");
}

#[test]
fn a_bad_file_says_so_and_changes_nothing() {
    let dir = Folder::new();
    let mut l = lib();
    let good = l.save(&draft("Good")).unwrap();
    let f = dir.file("x.rhematheme");
    l.export(&good.id, &f).unwrap();
    let whole = std::fs::read(&f).unwrap();
    let doc = |json: &str| zip::write(&[zip::Entry { name: "theme.json".into(), bytes: json.as_bytes().to_vec() }]);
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
        let err = l.import(&f).unwrap_err();
        assert!(err.contains(says), "{err}");
        assert_eq!(l.all(), before);
    }
    assert!(l.import(&dir.file("missing")).is_err());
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
    std::fs::write(&f, zip::write(&[zip::Entry { name: "theme.json".into(), bytes: json.to_string().into_bytes() }])).unwrap();
    let t = l.import(&f).unwrap();
    assert_eq!(*t, (*t).clone().sanitized());
    assert!(t.primary.size <= 400.0 && t.safe_area.left <= 0.4);
}

#[test]
fn themes_survive_in_the_store() {
    let mut store = MemoryStore::default();
    store.save(&[Arc::new(Theme { id: "a".into(), rev: 7, ..draft("Kept") }), Arc::new(Theme { id: "a".into(), ..draft("kept") })]).unwrap();
    let l = Library::new(store);
    let own: Vec<_> = l.all().into_iter().filter(|t| !t.builtin).collect();
    assert_eq!((own[0].id.as_str(), own[0].rev), ("a", 7));
    assert!(own[1].id != "a" && own[1].name == "kept 2", "a clash is repaired, not dropped");
}
