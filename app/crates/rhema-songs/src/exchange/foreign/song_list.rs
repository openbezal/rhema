//! A plain JSON list of songs, as lyric collections are often shared:
//! `[{"title": "…", "author": "…", "sections": [{"label": "Verse 1", "lyrics": "…"}]}]`.

use serde_json::Value;

use super::super::{Incoming, ReadOptions};
use super::{Draft, MAX_SONGS, Part};

fn text(v: &Value, key: &str) -> Option<String> {
    match v.get(key)? {
        Value::String(s) if !s.trim().is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn sections(song: &Value) -> Option<&Vec<Value>> {
    song.get("sections")?.as_array()
}

pub fn is_list(v: &Value) -> bool {
    let first = v.as_array().and_then(|a| a.first());
    first.is_some_and(|s| {
        let part = |p: &Value| p.get("lyrics").is_some_and(Value::is_string);
        text(s, "title").is_some() && sections(s).is_some_and(|p| p.iter().all(part))
    })
}

/// A list, or a list written out as text.
fn topics(song: &Value) -> Vec<String> {
    let read = |v: &Value| -> Vec<String> {
        let all = v.as_array().into_iter().flatten();
        all.filter_map(|t| t.as_str().map(str::to_owned)).collect()
    };
    match song.get("tags") {
        Some(Value::String(s)) => serde_json::from_str(s)
            .map(|v| read(&v))
            .unwrap_or_default(),
        Some(v) => read(v),
        None => Vec::new(),
    }
}

pub fn read(list: &Value, name: &str, options: &ReadOptions, out: &mut Incoming) {
    for song in list.as_array().into_iter().flatten().take(MAX_SONGS) {
        let mut parts: Vec<&Value> = sections(song).into_iter().flatten().collect();
        parts.sort_by_key(|p| p.get("sort_order").and_then(Value::as_i64).unwrap_or(0));
        let draft = Draft {
            title: text(song, "title").unwrap_or_default(),
            topics: topics(song),
            authors: text(song, "author").into_iter().collect(),
            copyright: text(song, "copyright"),
            ccli_number: text(song, "ccli_number"),
            parts: parts
                .into_iter()
                .map(|p| Part {
                    label: text(p, "label").or_else(|| text(p, "type")),
                    words: text(p, "lyrics").unwrap_or_default(),
                })
                .collect(),
            ..Draft::default()
        };
        draft.add(name, options, out);
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::{Format, SourceFile, Sources, read_files, recognise};
    use super::*;

    #[test]
    fn reads_a_list_of_songs() {
        let json = r#"[
          {"id": 1, "title": "River Song", "author": "Ada Obi", "ccli_number": "", "tags": "[\"Joy\"]", "song_key": null,
           "sections": [{"type": "chorus", "label": "Chorus", "lyrics": "Sing it over", "sort_order": 1},
                        {"type": "verse", "label": "Verse 1", "lyrics": "The river runs\nbeside the road", "sort_order": 0}]},
          {"id": 2, "title": "Empty", "sections": []}, 7]"#;
        let f = SourceFile {
            name: "lyrics.json".into(),
            bytes: json.into(),
        };
        assert_eq!(recognise(&f), Some(Format::SongListJson));
        let files = Sources {
            files: vec![f],
            ..Sources::default()
        };
        let i = read_files(&files, &ReadOptions::default()).unwrap();
        assert_eq!((i.songs.len(), i.skipped.len()), (1, 2));
        let s = &i.songs[0].song;
        let parts: Vec<_> = s.groups().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(parts, ["Verse 1", "Chorus"]);
        assert_eq!(s.credits.authors, ["Ada Obi"]);
        assert_eq!(s.topics, ["Joy"]);
    }

    /// `RHEMA_SONG_LIST=/path/lyrics.json`: a real list, counted without printing any words.
    #[test]
    #[ignore = "needs a file of your own"]
    fn a_real_list() {
        use std::collections::BTreeMap;
        let path = std::env::var_os("RHEMA_SONG_LIST").expect("RHEMA_SONG_LIST");
        let began = std::time::Instant::now();
        let files = super::super::super::load_paths(&[path.into()]);
        let i = read_files(&files, &ReadOptions::default()).unwrap();
        let mut why: BTreeMap<String, usize> = BTreeMap::new();
        for s in &i.skipped {
            *why.entry(s.reason.to_string()).or_default() += 1;
        }
        let writers = i
            .songs
            .iter()
            .filter(|s| !s.song.credits.authors.is_empty());
        let mut titles: BTreeMap<String, usize> = BTreeMap::new();
        for s in &i.songs {
            *titles.entry(s.song.title.to_lowercase()).or_default() += 1;
        }
        println!(
            "{} songs, {} with writers, left out {why:?}, {:?}",
            i.songs.len(),
            writers.count(),
            began.elapsed()
        );
        println!(
            "{} titles used more than once",
            titles.values().filter(|n| **n > 1).count()
        );
        let home = tempfile::tempdir().unwrap();
        let mut store = crate::store::SongStore::open(&home.path().join("songs.sqlite3"))
            .unwrap()
            .store;
        let began = std::time::Instant::now();
        let r = store.import(i, &crate::store::Choices::default()).unwrap();
        println!("{} in {:?}", r.summary(), began.elapsed());
    }
}
