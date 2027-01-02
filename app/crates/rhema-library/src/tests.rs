use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

/// A server on this computer that sends the files of a folder, understands "from byte N", and can
/// be told to hang up after so many bytes.
struct Server {
    site: Site,
    asked: Arc<Mutex<Vec<String>>>,
    hang_up_after: Arc<Mutex<Option<usize>>>,
}

async fn serve(folder: PathBuf, knows_ranges: bool) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site = Site::parse(&format!("http://127.0.0.1:{}/lib", listener.local_addr().unwrap().port())).unwrap();
    let (asked, hang_up_after) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(None)));
    let (log, limit) = (asked.clone(), hang_up_after.clone());
    tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut req = Vec::new();
            while !req.ends_with(b"\r\n\r\n") {
                req.push(s.read_u8().await.unwrap());
            }
            let req = String::from_utf8(req).unwrap().to_lowercase();
            let file = req.split(' ').nth(1).unwrap().rsplit('/').next().unwrap().to_owned();
            let from = req.split("range: bytes=").nth(1).and_then(|r| r.split('-').next()).map(|n| n.parse::<usize>().unwrap());
            log.lock().unwrap().push(format!("{file} {}", from.unwrap_or(0)));
            let Ok(body) = fs::read_dir(&folder).unwrap().flatten().find(|f| f.file_name().to_string_lossy().to_lowercase() == file).map(|f| fs::read(f.path()).unwrap()).ok_or(()) else {
                s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await.unwrap();
                continue;
            };
            let from = from.filter(|_| knows_ranges);
            let rest = &body[from.unwrap_or(0)..];
            let head = match from {
                Some(n) => format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {n}-{}/{}\r\n", body.len() - 1, body.len()),
                None => "HTTP/1.1 200 OK\r\n".into(),
            };
            s.write_all(format!("{head}Content-Length: {}\r\n\r\n", rest.len()).as_bytes()).await.unwrap();
            let cut = limit.lock().unwrap().take().unwrap_or(rest.len()).min(rest.len());
            s.write_all(&rest[..cut]).await.unwrap();
        }
    });
    Server { site, asked, hang_up_after }
}

fn item(kind: Kind, name: &str, file: &str, bytes: Vec<u8>) -> Item {
    Item { kind, name: name.into(), file: file.into(), bytes }
}

fn big() -> Vec<u8> {
    (0..300_000u32).map(|n| (n * 7 % 251) as u8).collect()
}

#[tokio::test]
async fn a_download_that_was_cut_off_goes_on_where_it_stopped() {
    for knows_ranges in [true, false] {
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        publish(from.path(), "2026-12-31", &[item(Kind::Model, "leaf", "leaf.bin", big())], None).unwrap();
        let server = serve(from.path().into(), knows_ranges).await;
        let lib = Library::new(to.path().into(), server.site.clone(), "test").unwrap();
        let e = lib.latest().await.unwrap().files.remove(0);
        *server.hang_up_after.lock().unwrap() = Some(100_000);
        assert!(matches!(lib.fetch(&e, &mut |_| {}).await, Err(LibraryError::Unreachable(_))));
        assert!(!lib.has(&e).unwrap());
        let mut seen = Vec::new();
        let path = lib.fetch(&e, &mut |n| seen.push(n)).await.unwrap();
        assert_eq!(fs::read(path).unwrap(), big());
        assert_eq!(seen[0], 100_000);
        assert_eq!(*seen.last().unwrap(), e.bytes);
        assert!(server.asked.lock().unwrap().last().unwrap().ends_with(" 100000"));
        assert!(lib.has(&e).unwrap());
    }
}

#[tokio::test]
async fn a_damaged_file_is_refused_and_fetched_anew() {
    let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let n = publish(from.path(), "2026-12-31", &[item(Kind::Bible, "NIV", "bible-NIV.rhbible", big())], None).unwrap();
    let e = &n.files[0];
    let server = serve(from.path().into(), true).await;
    let lib = Library::new(to.path().into(), server.site.clone(), "test").unwrap();
    let mut wrong = big();
    wrong[5] ^= 1;
    fs::write(from.path().join(&e.file), &wrong).unwrap();
    assert!(matches!(lib.fetch(e, &mut |_| {}).await, Err(LibraryError::Damaged(_))));
    assert_eq!(fs::read_dir(to.path()).unwrap().count(), 0);
    fs::write(from.path().join(&e.file), big()).unwrap();
    lib.fetch(e, &mut |_| {}).await.unwrap();
    assert!(lib.has(e).unwrap());
}

#[tokio::test]
async fn nobody_there_is_worth_another_try() {
    let to = tempfile::tempdir().unwrap();
    let lib = Library::new(to.path().into(), Site::parse("http://127.0.0.1:9/lib").unwrap(), "test").unwrap();
    assert!(matches!(lib.latest().await, Err(LibraryError::Unreachable(_))));
}

#[test]
fn an_update_keeps_what_has_not_changed() {
    let dir = tempfile::tempdir().unwrap();
    let kjv = || item(Kind::Bible, "KJV", "bible-KJV.rhbible", vec![1; 50]);
    let one = publish(dir.path(), "2026-12-31", &[item(Kind::Index, "index", "i.bin", vec![3]), kjv()], None).unwrap();
    assert_eq!(one.files[0].kind, Kind::Bible, "Bibles first");
    let two = publish(dir.path(), "2027-01-31", &[kjv(), item(Kind::Index, "index", "i.bin", vec![4])], None).unwrap();
    assert_eq!((two.version, &two.files[0]), (2, &one.files[0]));
    assert_ne!(two.files[1].file, one.files[1].file);
}

#[test]
fn a_notice_cannot_name_a_file_outside_its_folder() {
    let notice = |file: &str| {
        let e = Entry { kind: Kind::Bible, name: "x".into(), file: file.into(), bytes: 1, sha256: "a".repeat(64) };
        serde_json::to_vec(&Notice { format: 1, version: 1, date: String::new(), files: vec![e], hymnals: None, singers: None }).unwrap()
    };
    assert!(read_notice(&notice("bible-NIV.rhbible")).is_ok());
    for file in ["../x", "a/b", "a\\b", ".x", "", "c:x", "latest.json", "a b"] {
        assert!(read_notice(&notice(file)).is_err(), "{file}");
    }
    assert!(matches!(read_notice(br#"{"format":2}"#), Err(LibraryError::TooNew)));
}

#[test]
fn what_an_older_rhema_does_not_know_does_not_stop_its_updates() {
    let dir = tempfile::tempdir().unwrap();
    let items = [item(Kind::Bible, "KJV", "bible-KJV.rhbible", vec![1; 50]), item(Kind::Singers, "singers.txt", "singers.xz", vec![2; 9])];
    let n = publish(dir.path(), "2027-01-01", &items, None).unwrap();
    // The first Rhemas read only `files`, and refuse a kind they do not know.
    assert_eq!((n.files.len(), n.singers.as_ref().unwrap().kind, n.all().count()), (1, Kind::Singers, 2));
    let mut v = serde_json::to_value(&n).unwrap();
    let mut strange = v["files"][0].clone();
    strange["kind"] = "pictures".into();
    v["files"].as_array_mut().unwrap().insert(0, strange);
    v["weather"] = "fine".into();
    assert_eq!(read_notice(&serde_json::to_vec(&v).unwrap()).unwrap(), n);
    // But the list of singers is checked like everything else.
    v["singers"]["file"] = "../x".into();
    assert!(read_notice(&serde_json::to_vec(&v).unwrap()).is_err());
}
