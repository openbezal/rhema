//! The song library (10-songs §15). One thread owns the database; the desk sends it requests and
//! gets a whole new picture of the library after every change. Searching the internet has a thread
//! of its own, so a slow site never holds up a playlist.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::time::{Duration, SystemTime};

use rhema_songs::exchange::{self, ReadError, ReadOptions, SkipReason, Skipped};
use rhema_songs::hymnals::{self, HymnalError};
use rhema_songs::model::{EntryItem, PlaylistId, SongId};
use rhema_songs::online::{Finder, LrcLib, Wanted};
use rhema_songs::store::{Choices, RemovedEntry, SONGS_FILE, SongStore, Standing, StoreError};
use rhema_ui::songs::{Library, Pulled, SongEvent, SongRequest};

pub type Emit = Arc<dyn Fn(SongEvent) + Send + Sync>;

/// How long the app waits at quit for the last save.
const QUIT_WAIT: Duration = Duration::from_secs(2);
/// Problems listed after an import; the rest are counted.
const LISTED: usize = 200;
/// Where the hymnals come from until they have a home on the internet: a folder in the app's data.
pub const HYMNALS_FOLDER: &str = "hymnal-library";

/// What to look for online.
enum Look {
    Words(String),
    Song(Wanted),
    Stop,
}

enum Msg {
    Do(SongRequest),
    Quit(SyncSender<()>),
}

/// The UI thread's end.
pub struct Songs {
    tx: Sender<Msg>,
    online: tokio::sync::mpsc::UnboundedSender<Look>,
}

impl Songs {
    pub fn start(dir: PathBuf, emit: Emit) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (online, asked) = tokio::sync::mpsc::unbounded_channel();
        let found = emit.clone();
        std::thread::Builder::new().name("songs".into()).spawn(move || run(&dir, &emit, &rx))?;
        std::thread::Builder::new().name("songs-online".into()).spawn(move || find(asked, &found))?;
        Ok(Self { tx, online })
    }

    pub fn ask(&self, req: SongRequest) {
        // Either thread only ends at quit or on a panic, which is in the log.
        match req {
            SongRequest::Find(words) => drop(self.online.send(Look::Words(words))),
            SongRequest::FindSong(w) => drop(self.online.send(Look::Song(w))),
            SongRequest::StopFinding => drop(self.online.send(Look::Stop)),
            req => drop(self.tx.send(Msg::Do(req))),
        }
    }

    /// Waits for what was asked before to be saved.
    pub fn close(&self) {
        let (done, wait) = mpsc::sync_channel(1);
        if self.tx.send(Msg::Quit(done)).is_ok() && wait.recv_timeout(QUIT_WAIT) == Err(mpsc::RecvTimeoutError::Timeout) {
            tracing::warn!(target: "rhema::songs", "still saving at quit");
        }
    }
}

/// A new look abandons the one in progress.
fn find(mut asked: tokio::sync::mpsc::UnboundedReceiver<Look>, emit: &Emit) {
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => return tracing::error!(target: "rhema::songs", "Find online is off: {e}"),
    };
    let finder = Arc::new(Finder::new(Arc::new(LrcLib::new(env!("CARGO_PKG_VERSION")))));
    rt.block_on(async {
        while let Some(look) = asked.recv().await {
            let (finder, emit) = (finder.clone(), emit.clone());
            match look {
                Look::Stop => finder.cancel(),
                Look::Words(w) => drop(tokio::spawn(async move { emit(SongEvent::Found(finder.search(&w).await)) })),
                Look::Song(w) => drop(tokio::spawn(async move { emit(SongEvent::Found(finder.song(&w).await)) })),
            }
        }
    });
}

struct Desk {
    dir: PathBuf,
    store: SongStore,
    shown: Option<PlaylistId>,
    removed: Option<RemovedEntry>,
}

fn run(dir: &Path, emit: &Emit, rx: &Receiver<Msg>) {
    let mut desk = match SongStore::open(&dir.join(SONGS_FILE)) {
        Ok(opened) => {
            for d in &opened.damaged {
                tracing::warn!(target: "rhema::songs", "song {} can't be read: {}", d.id, d.reason);
            }
            if !opened.damaged.is_empty() {
                let n = opened.damaged.len();
                emit(SongEvent::Failed(format!("{n} {} could not be read and {} left out", if n == 1 { "song" } else { "songs" }, if n == 1 { "was" } else { "were" })));
            }
            if !opened.created
                && let Err(e) = opened.store.backup_daily(&dir.join("song-backups"), SystemTime::now(), 0)
            {
                tracing::warn!(target: "rhema::songs", "no backup today: {e}");
            }
            let shown = opened.store.playlists(None).ok().and_then(|p| p.last().map(|p| p.id));
            Desk { dir: dir.to_path_buf(), store: opened.store, shown, removed: None }
        }
        Err(e) => {
            tracing::error!(target: "rhema::songs", "{e}");
            emit(SongEvent::Unavailable(e.to_string()));
            // Nothing can be done with the library, but quitting must not wait for it.
            for m in rx {
                match m {
                    Msg::Quit(done) => {
                        let _ = done.send(());
                        return;
                    }
                    Msg::Do(_) => emit(SongEvent::Failed(e.to_string())),
                }
            }
            return;
        }
    };
    desk.tell(emit);
    for m in rx {
        match m {
            Msg::Quit(done) => {
                let _ = done.send(());
                return;
            }
            Msg::Do(req) => {
                if let Err(e) = desk.handle(req, emit) {
                    tracing::warn!(target: "rhema::songs", "{e}");
                    emit(SongEvent::Failed(e.to_string()));
                }
            }
        }
    }
}

impl Desk {
    fn library(&self) -> Result<Library, StoreError> {
        let playlists = self.store.playlists(None)?;
        let shown = self.shown.filter(|id| playlists.iter().any(|p| p.id == *id)).or_else(|| playlists.last().map(|p| p.id));
        let playlist = shown.map(|id| self.store.playlist(id)).transpose()?;
        let mut songs = HashMap::new();
        for e in playlist.iter().flat_map(|p| &p.entries) {
            if let EntryItem::Song { song, .. } = &e.item
                && !songs.contains_key(song)
            {
                songs.insert(*song, Arc::new(self.store.song(*song)?));
            }
        }
        let mut books = self.store.libraries()?;
        books.retain(|b| b.code.is_some());
        Ok(Library { index: self.store.index(), playlists, playlist, songs, templates: self.store.templates()?, books, hymnals: hymnals::have(&self.dir.join(hymnals::LOCAL)) })
    }

    fn tell(&self, emit: &Emit) {
        emit(match self.library() {
            Ok(l) => SongEvent::Library(l),
            Err(e) => SongEvent::Failed(e.to_string()),
        });
    }

    fn title(&self, id: SongId) -> Result<String, StoreError> {
        Ok(self.store.song(id)?.song.title)
    }

    /// The playlist shown; a first one is made when there is none.
    fn playlist(&mut self) -> Result<PlaylistId, StoreError> {
        if let Some(p) = self.library()?.playlist {
            return Ok(p.info.id);
        }
        let id = self.store.create_playlist("My playlist", None)?;
        self.shown = Some(id);
        Ok(id)
    }

    /// Every hymnal is matched by its hymn numbers, so doing this twice, or again after it was
    /// interrupted, changes nothing that is already right.
    fn pull(&mut self) -> Result<Pulled, PullError> {
        let from = self.dir.join(HYMNALS_FOLDER);
        let local = self.dir.join(hymnals::LOCAL);
        let latest = hymnals::latest(&from)?;
        match hymnals::have(&local).map(|h| h.version) {
            // An older library must never undo corrections.
            Some(have) if have > latest.version => return Ok(Pulled::default()),
            Some(have) if have == latest.version => {}
            _ => hymnals::fetch(&from, &latest, &local)?,
        }
        let mut out = Pulled::default();
        for book in hymnals::read(&local)? {
            let r = self.store.import(book, &Choices::default())?;
            out.books += 1;
            out.added += r.added.len();
            out.corrected += r.updated.len();
            out.kept += r.skipped.iter().filter(|s| s.reason == SkipReason::NeedsAnswer).count();
            for s in r.skipped.iter().filter(|s| s.reason != SkipReason::NeedsAnswer) {
                tracing::warn!(target: "rhema::songs", "a hymn was left out: {}", s.reason);
            }
        }
        Ok(out)
    }

    fn handle(&mut self, req: SongRequest, emit: &Emit) -> Result<(), StoreError> {
        match req {
            SongRequest::Open(id) => {
                emit(SongEvent::Opened(Arc::new(self.store.song(id)?)));
                return Ok(());
            }
            SongRequest::Save { song, revision } => {
                let saved = self.store.save_song(&song, revision)?;
                // The library goes first, so that the desk has the new words when it leaves Edit.
                self.tell(emit);
                emit(SongEvent::Saved(Arc::new(self.store.song(saved.id)?)));
                return Ok(());
            }
            SongRequest::Delete { song, on_air } => {
                let gone = self.store.delete_song(song, on_air)?;
                emit(SongEvent::Deleted { song, title: gone.title });
            }
            SongRequest::ShowPlaylist(id) => self.shown = Some(id),
            SongRequest::NewPlaylist(name) => self.shown = Some(self.store.create_playlist(&name, None)?),
            SongRequest::RenamePlaylist(id, name) => self.store.rename_playlist(id, &name)?,
            SongRequest::DeletePlaylist(id) => {
                self.store.delete_playlist(id)?;
                self.shown = None;
            }
            SongRequest::AddSong(song, arrangement) => {
                let list = self.playlist()?;
                self.store.add_song_entry(list, song, arrangement, None)?;
                emit(SongEvent::Added { title: self.title(song)? });
            }
            SongRequest::AddText(text) => {
                let list = self.playlist()?;
                let title = text.words.lines().next().unwrap_or_default().to_owned();
                self.store.add_text_entry(list, text, None)?;
                emit(SongEvent::Added { title });
            }
            SongRequest::KeepTemplate(name, text) => {
                self.store.add_template(&name, &text)?;
            }
            SongRequest::ForgetTemplate(id) => self.store.delete_template(id)?,
            SongRequest::RemoveEntry(entry) => {
                let list = self.playlist()?;
                let gone = self.store.remove_entry(list, entry)?;
                let title = match &gone.entry.item {
                    EntryItem::Song { song, .. } => self.title(*song)?,
                    EntryItem::Text(t) => t.words.lines().next().unwrap_or_default().to_owned(),
                };
                self.removed = Some(gone);
                emit(SongEvent::Removed { title });
            }
            SongRequest::UndoRemove => {
                if let Some(gone) = self.removed.take() {
                    self.store.restore_entry(gone)?;
                }
            }
            SongRequest::MoveEntry(entry, to) => {
                let list = self.playlist()?;
                self.store.move_entry(list, entry, to)?;
            }
            SongRequest::SetArrangement(entry, arrangement) => {
                let list = self.playlist()?;
                self.store.set_entry_arrangement(list, entry, arrangement)?;
            }
            SongRequest::Import { paths, book, same } => {
                let options = ReadOptions { book: book.clone(), ..ReadOptions::default() };
                let incoming = match exchange::read_files(&exchange::load_paths(&paths), &options) {
                    Ok(i) => i,
                    Err(ReadError::NeedsBook(_)) => {
                        emit(SongEvent::NeedsBook(paths));
                        return Ok(());
                    }
                };
                if same.is_none() {
                    let asks = self.store.review(&incoming)?.iter().filter(|s| matches!(s, Standing::Ask(_))).count();
                    if asks > 0 {
                        emit(SongEvent::NeedsAnswer { paths, book, same: asks, total: incoming.songs.len() });
                        return Ok(());
                    }
                }
                let choices = same.map(Choices::all).unwrap_or_default();
                let report = self.store.import(incoming, &choices)?;
                self.tell(emit);
                let mut landed = report.added.iter().chain(&report.updated).map(|a| a.saved.id);
                let only = landed.next().filter(|_| landed.next().is_none());
                emit(SongEvent::Imported { summary: report.summary(), skipped: left_out(&report.skipped), only });
                return Ok(());
            }
            SongRequest::PullHymnals => {
                let r = self.pull().map_err(|e| {
                    tracing::warn!(target: "rhema::songs", "hymnals: {e:?}");
                    e.to_string()
                });
                // Books that came in before a problem are there to use.
                self.tell(emit);
                emit(SongEvent::Hymnals(r));
                return Ok(());
            }
            SongRequest::Find(_) | SongRequest::FindSong(_) | SongRequest::StopFinding => return Ok(()),
        }
        self.tell(emit);
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)]
enum PullError {
    #[error(transparent)]
    Hymnal(#[from] HymnalError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn left_out(skipped: &[Skipped]) -> Vec<String> {
    let line = |s: &Skipped| format!("{}: {}", s.title.as_ref().unwrap_or(&s.source), s.reason);
    let mut out: Vec<String> = skipped.iter().take(LISTED).map(line).collect();
    if skipped.len() > LISTED {
        out.push(format!("and {} more", skipped.len() - LISTED));
    }
    out
}
