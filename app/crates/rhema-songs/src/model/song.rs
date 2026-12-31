//! A song and its arrangements (SONG-22, SONG-29, SONG-31, SONG-40 – SONG-43).
//!
//! `lyrics` is the source of the groups and slides. Groups, slides and occurrences carry small ids
//! that are unique inside the song and survive edits: a group keeps its id by name, a slide by its
//! words, an occurrence by its place among the group's occurrences.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::{ArrangementId, Credits, Rights, SongId};
use crate::fold::mark;
use crate::parse::{GroupKind, ParseOptions, Parsed, parse};

/// SONG-29.
pub mod limits {
    pub const GROUPS: usize = 100;
    pub const SLIDE_CHARS: usize = 3_000;
    pub const CAPTION_CHARS: usize = 500;
    pub const ALIASES: usize = 30;
    pub const EXPANDED_SLIDES: usize = 1_000;
    pub const ARRANGEMENTS: usize = 50;
    pub const NAME_CHARS: usize = 80;
    pub const TITLE_CHARS: usize = 300;
}

macro_rules! local_id {
    ($($name:ident),*) => {$(
        /// Unique inside one song.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub(crate) u32);
    )*};
}
local_id!(GroupId, SlideId, OccurrenceId);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Slide {
    pub id: SlideId,
    pub lines: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: GroupId,
    pub name: String,
    pub kind: GroupKind,
    pub slides: Vec<Slide>,
}

/// One singing of a group. Two choruses share the group but not the occurrence (SONG-42).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Occurrence {
    pub id: OccurrenceId,
    pub group: GroupId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Arrangement {
    pub id: ArrangementId,
    pub name: String,
    /// Still the song's own order, so it follows the lyrics (SONG-43).
    pub automatic: bool,
    pub items: Vec<Occurrence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Song {
    pub id: SongId,
    pub title: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Hymn book categories and the operator's own tags.
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub credits: Credits,
    /// Tidy lyrics text; the groups below always match it.
    pub lyrics: String,
    /// `None` follows Settings › Songs (SONG-22).
    #[serde(default)]
    pub lines_per_slide: Option<u8>,
    /// Shown on every slide that has no caption of its own (SONG-23).
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub theme: Option<String>,
    pub(crate) groups: Vec<Group>,
    pub(crate) source_order: Vec<GroupId>,
    pub(crate) arrangements: Vec<Arrangement>,
    pub(crate) default_arrangement: ArrangementId,
    pub(crate) next_id: u32,
    /// [`Song::content_mark`] as last imported from a hymn book. A different mark now means the
    /// operator has edited the hymn (SONG-130).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) import_mark: Option<String>,
}

/// Why a song or arrangement change was refused, in words for the operator.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SongError {
    #[error("Give the song a title.")]
    NoTitle,
    #[error("{what} is too long: {actual} characters, and {limit} is the most.")]
    TooLong {
        what: String,
        actual: usize,
        limit: usize,
    },
    #[error("Too many {what}: {actual}, and {limit} is the most.")]
    TooMany {
        what: &'static str,
        actual: usize,
        limit: usize,
    },
    #[error("There is no such arrangement.")]
    NoSuchArrangement,
    #[error("There is no such part.")]
    NoSuchGroup,
    #[error("A song keeps at least one arrangement.")]
    LastArrangement,
    #[error("An arrangement keeps at least one part.")]
    LastPart,
    #[error("Another arrangement already has that name.")]
    NameTaken,
    #[error("Give it a name of 1 to 80 characters.")]
    BadName,
    #[error("The song data is damaged: {0}")]
    Damaged(&'static str),
}

fn tidy_name(name: &str) -> Result<String, SongError> {
    let name = crate::parse::normalise(name);
    if (1..=limits::NAME_CHARS).contains(&name.chars().count()) {
        Ok(name)
    } else {
        Err(SongError::BadName)
    }
}

impl Song {
    /// A new song with one automatic "Full song" arrangement (SONG-40). Credits found in the text
    /// are filled in.
    pub fn new(title: &str, parsed: &Parsed) -> Self {
        let default = ArrangementId::new();
        let mut s = Self {
            id: SongId::new(),
            title: crate::parse::normalise(title),
            aliases: Vec::new(),
            topics: Vec::new(),
            credits: Credits::default(),
            lyrics: String::new(),
            lines_per_slide: None,
            caption: None,
            theme: None,
            groups: Vec::new(),
            source_order: Vec::new(),
            arrangements: vec![Arrangement {
                id: default,
                name: "Full song".into(),
                automatic: true,
                items: Vec::new(),
            }],
            default_arrangement: default,
            next_id: 1,
            import_mark: None,
        };
        s.replace_lyrics(parsed);
        s.fill_credits(parsed);
        s
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn arrangements(&self) -> &[Arrangement] {
        &self.arrangements
    }

    pub fn arrangement(&self, id: ArrangementId) -> Option<&Arrangement> {
        self.arrangements.iter().find(|a| a.id == id)
    }

    pub fn default_arrangement(&self) -> ArrangementId {
        self.default_arrangement
    }

    /// The named arrangement, or the default when it no longer exists.
    pub fn arrangement_or_default(&self, id: Option<ArrangementId>) -> Option<&Arrangement> {
        id.and_then(|id| self.arrangement(id))
            .or_else(|| self.arrangement(self.default_arrangement))
            .or_else(|| self.arrangements.first())
    }

    /// Slides once each, without repeats or the Blank slide.
    pub fn slide_count(&self) -> usize {
        self.groups.iter().map(|g| g.slides.len()).sum()
    }

    fn take_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    /// Fills credit fields that are still empty (SONG-25).
    pub fn fill_credits(&mut self, parsed: &Parsed) {
        let (c, f) = (&mut self.credits, &parsed.credits);
        if c.authors.is_empty() {
            c.authors.clone_from(&f.authors);
        }
        let fill = |to: &mut Option<String>, from: &Option<String>| {
            if to.is_none() {
                to.clone_from(from);
            }
        };
        fill(&mut c.singer, &f.singer);
        fill(&mut c.copyright, &f.copyright);
        fill(&mut c.ccli_number, &f.ccli_number);
        fill(&mut c.publisher, &f.publisher);
        if f.public_domain && c.rights == Rights::Unknown {
            c.rights = Rights::PublicDomain;
        }
    }

    /// Options that read this song's own text: its lines per slide and its custom group names.
    pub fn parse_options(&self, default_lines: u8) -> ParseOptions {
        ParseOptions {
            lines_per_slide: self.lines_per_slide.unwrap_or(default_lines),
            extra_headings: self.groups.iter().map(|g| g.name.clone()).collect(),
        }
    }

    /// Reads edited lyrics into this song and returns what was found, for the editor to show.
    pub fn set_lyrics(&mut self, text: &str, default_lines: u8) -> Parsed {
        let parsed = parse(text, &self.parse_options(default_lines));
        self.replace_lyrics(&parsed);
        self.fill_credits(&parsed);
        parsed
    }

    /// Splits the stored lyrics again after a lines-per-slide change (SONG-22). Returns whether any
    /// slide changed.
    pub fn resplit(&mut self, default_lines: u8) -> bool {
        let before = self.groups.clone();
        let parsed = parse(&self.lyrics, &self.parse_options(default_lines));
        self.replace_lyrics(&parsed);
        before != self.groups
    }

    /// SONG-22, SONG-31 and SONG-43: groups keep their identity by name and slides by their words;
    /// automatic arrangements follow the new order, hand-made ones keep theirs minus the groups
    /// that are gone, and fall back to the source order when nothing is left.
    pub fn replace_lyrics(&mut self, parsed: &Parsed) {
        let mut old: HashMap<String, Group> = std::mem::take(&mut self.groups)
            .into_iter()
            .map(|g| (g.name.to_lowercase(), g))
            .collect();
        let mut groups = Vec::with_capacity(parsed.groups.len());
        for pg in &parsed.groups {
            let (id, old_slides) = match old.remove(&pg.name.to_lowercase()) {
                Some(g) => (g.id, g.slides),
                None => (GroupId(self.take_id()), Vec::new()),
            };
            let mut same: HashMap<Vec<String>, VecDeque<(SlideId, Option<String>)>> =
                HashMap::new();
            for s in old_slides {
                same.entry(s.lines).or_default().push_back((s.id, s.theme));
            }
            let mut slides = Vec::with_capacity(pg.slides.len());
            for s in &pg.slides {
                let kept = same.get_mut(&s.lines).and_then(VecDeque::pop_front);
                let (id, theme) = kept.unwrap_or_else(|| (SlideId(self.take_id()), None));
                slides.push(Slide {
                    id,
                    lines: s.lines.clone(),
                    caption: s.caption.clone(),
                    theme,
                });
            }
            groups.push(Group {
                id,
                name: pg.name.clone(),
                kind: pg.kind,
                slides,
            });
        }
        self.source_order = parsed
            .order
            .iter()
            .filter_map(|&i| groups.get(i).map(|g| g.id))
            .collect();
        self.groups = groups;
        self.lyrics = parsed.source_text();
        let alive: HashSet<GroupId> = self.groups.iter().map(|g| g.id).collect();
        for at in 0..self.arrangements.len() {
            let source = self.source_order.clone();
            let Some(a) = self.arrangements.get_mut(at) else {
                continue;
            };
            if !a.automatic {
                a.items.retain(|o| alive.contains(&o.group));
                if !a.items.is_empty() {
                    continue;
                }
                a.automatic = true;
            }
            let old = std::mem::take(&mut a.items);
            let items = self.occurrences(&source, old);
            if let Some(a) = self.arrangements.get_mut(at) {
                a.items = items;
            }
        }
    }

    /// Occurrences for `order`, keeping the ids of the n-th singing of each group.
    fn occurrences(&mut self, order: &[GroupId], old: Vec<Occurrence>) -> Vec<Occurrence> {
        let mut ids: HashMap<GroupId, VecDeque<OccurrenceId>> = HashMap::new();
        for o in old {
            ids.entry(o.group).or_default().push_back(o.id);
        }
        order
            .iter()
            .map(|&group| Occurrence {
                id: ids
                    .get_mut(&group)
                    .and_then(VecDeque::pop_front)
                    .unwrap_or_else(|| OccurrenceId(self.take_id())),
                group,
            })
            .collect()
    }

    // --- arrangements (SONG-40, SONG-41) ---

    fn arrangement_mut(&mut self, id: ArrangementId) -> Result<&mut Arrangement, SongError> {
        self.arrangements
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or(SongError::NoSuchArrangement)
    }

    fn free_name(&self, name: &str, except: Option<ArrangementId>) -> Result<String, SongError> {
        let name = tidy_name(name)?;
        let lower = name.to_lowercase();
        let taken = self
            .arrangements
            .iter()
            .any(|a| Some(a.id) != except && a.name.to_lowercase() == lower);
        if taken {
            return Err(SongError::NameTaken);
        }
        Ok(name)
    }

    fn push_arrangement(&mut self, a: Arrangement) -> Result<ArrangementId, SongError> {
        if self.arrangements.len() >= limits::ARRANGEMENTS {
            return Err(SongError::TooMany {
                what: "arrangements",
                actual: self.arrangements.len() + 1,
                limit: limits::ARRANGEMENTS,
            });
        }
        let id = a.id;
        self.arrangements.push(a);
        Ok(id)
    }

    /// A new arrangement in source order.
    pub fn add_arrangement(&mut self, name: &str) -> Result<ArrangementId, SongError> {
        let name = self.free_name(name, None)?;
        let source = self.source_order.clone();
        let items = self.occurrences(&source, Vec::new());
        self.push_arrangement(Arrangement {
            id: ArrangementId::new(),
            name,
            automatic: true,
            items,
        })
    }

    pub fn duplicate_arrangement(
        &mut self,
        id: ArrangementId,
        name: &str,
    ) -> Result<ArrangementId, SongError> {
        let name = self.free_name(name, None)?;
        let from = self
            .arrangement(id)
            .ok_or(SongError::NoSuchArrangement)?
            .clone();
        let order: Vec<GroupId> = from.items.iter().map(|o| o.group).collect();
        let items = self.occurrences(&order, Vec::new());
        self.push_arrangement(Arrangement {
            id: ArrangementId::new(),
            name,
            automatic: from.automatic,
            items,
        })
    }

    pub fn rename_arrangement(&mut self, id: ArrangementId, name: &str) -> Result<(), SongError> {
        let name = self.free_name(name, Some(id))?;
        self.arrangement_mut(id)?.name = name;
        Ok(())
    }

    /// The last arrangement stays. Deleting the default makes the first one the default.
    pub fn delete_arrangement(&mut self, id: ArrangementId) -> Result<(), SongError> {
        self.arrangement(id).ok_or(SongError::NoSuchArrangement)?;
        if self.arrangements.len() == 1 {
            return Err(SongError::LastArrangement);
        }
        self.arrangements.retain(|a| a.id != id);
        if self.default_arrangement == id
            && let Some(a) = self.arrangements.first()
        {
            self.default_arrangement = a.id;
        }
        Ok(())
    }

    pub fn set_default_arrangement(&mut self, id: ArrangementId) -> Result<(), SongError> {
        self.arrangement(id).ok_or(SongError::NoSuchArrangement)?;
        self.default_arrangement = id;
        Ok(())
    }

    /// Adds a singing of `group` at `index` (the end when it is past the end).
    pub fn insert_occurrence(
        &mut self,
        id: ArrangementId,
        group: GroupId,
        index: usize,
    ) -> Result<OccurrenceId, SongError> {
        self.group(group).ok_or(SongError::NoSuchGroup)?;
        let new = OccurrenceId(self.take_id());
        let a = self.arrangement_mut(id)?;
        let index = index.min(a.items.len());
        a.items.insert(index, Occurrence { id: new, group });
        self.refresh_automatic(id);
        Ok(new)
    }

    pub fn append_occurrence(
        &mut self,
        id: ArrangementId,
        group: GroupId,
    ) -> Result<OccurrenceId, SongError> {
        self.insert_occurrence(id, group, usize::MAX)
    }

    pub fn move_occurrence(
        &mut self,
        id: ArrangementId,
        occurrence: OccurrenceId,
        to: usize,
    ) -> Result<(), SongError> {
        let a = self.arrangement_mut(id)?;
        let at = a.items.iter().position(|o| o.id == occurrence);
        let item = a.items.remove(at.ok_or(SongError::NoSuchGroup)?);
        a.items.insert(to.min(a.items.len()), item);
        self.refresh_automatic(id);
        Ok(())
    }

    pub fn remove_occurrence(
        &mut self,
        id: ArrangementId,
        occurrence: OccurrenceId,
    ) -> Result<(), SongError> {
        let a = self.arrangement_mut(id)?;
        let at = a.items.iter().position(|o| o.id == occurrence);
        let at = at.ok_or(SongError::NoSuchGroup)?;
        if a.items.len() == 1 {
            return Err(SongError::LastPart);
        }
        a.items.remove(at);
        self.refresh_automatic(id);
        Ok(())
    }

    /// Sets a whole order at once (imports that bring their own).
    pub fn set_order(&mut self, id: ArrangementId, order: &[GroupId]) -> Result<(), SongError> {
        if order.is_empty() {
            return Err(SongError::LastPart);
        }
        if order.iter().any(|g| self.group(*g).is_none()) {
            return Err(SongError::NoSuchGroup);
        }
        let old = self.arrangement_mut(id)?.items.clone();
        let items = self.occurrences(order, old);
        self.arrangement_mut(id)?.items = items;
        self.refresh_automatic(id);
        Ok(())
    }

    /// An arrangement put back into the source order follows the lyrics again.
    fn refresh_automatic(&mut self, id: ArrangementId) {
        let source = std::mem::take(&mut self.source_order);
        if let Ok(a) = self.arrangement_mut(id) {
            a.automatic = a.items.iter().map(|o| o.group).eq(source.iter().copied());
        }
        self.source_order = source;
    }

    /// A stable mark of everything an operator can edit. Slide splitting is left out, so changing
    /// lines per slide for all songs does not count as an edit.
    pub fn content_mark(&self) -> String {
        let name = |g: &GroupId| self.group(*g).map(|g| g.name.as_str());
        let arrangements: Vec<_> = self
            .arrangements
            .iter()
            .map(|a| {
                let order: Vec<_> = a.items.iter().map(|o| name(&o.group)).collect();
                (&a.name, order, a.id == self.default_arrangement)
            })
            .collect();
        let themes: Vec<_> = self
            .groups
            .iter()
            .flat_map(|g| g.slides.iter().filter_map(|s| s.theme.as_ref()))
            .collect();
        let parts = (
            (&self.title, &self.aliases, &self.topics, &self.credits),
            (&self.lyrics, &self.lines_per_slide, &self.caption),
            (&self.theme, themes, arrangements),
        );
        mark(&serde_json::to_vec(&parts).unwrap_or_default())
    }

    /// Whether the operator changed this song since its hymn book was imported. `None` when it
    /// did not come from a book.
    pub fn edited_since_import(&self) -> Option<bool> {
        self.import_mark.as_ref().map(|m| *m != self.content_mark())
    }

    // --- checks ---

    /// SONG-29, plus the structure that a damaged or hostile file could break.
    pub fn check(&self) -> Result<(), SongError> {
        let long = |what: &str, s: &str, limit: usize| {
            let actual = s.chars().count();
            if actual > limit {
                return Err(SongError::TooLong {
                    what: what.to_owned(),
                    actual,
                    limit,
                });
            }
            Ok(())
        };
        let many = |what: &'static str, actual: usize, limit: usize| {
            if actual > limit {
                return Err(SongError::TooMany {
                    what,
                    actual,
                    limit,
                });
            }
            Ok(())
        };
        if self.title.trim().is_empty() {
            return Err(SongError::NoTitle);
        }
        long("The title", &self.title, limits::TITLE_CHARS)?;
        many("other titles", self.aliases.len(), limits::ALIASES)?;
        many("topics", self.topics.len(), limits::ALIASES)?;
        many("authors", self.credits.authors.len(), limits::ALIASES)?;
        for s in self
            .aliases
            .iter()
            .chain(&self.topics)
            .chain(&self.credits.authors)
            .chain(&self.credits.singer)
            .chain(&self.credits.copyright)
            .chain(&self.credits.publisher)
            .chain(&self.credits.ccli_number)
        {
            long("A credit field", s, limits::TITLE_CHARS)?;
        }
        if let Some(h) = &self.credits.hymn {
            long("The hymn number", &h.label(), limits::NAME_CHARS)?;
        }
        if let Some(c) = &self.caption {
            long("The caption", c, limits::CAPTION_CHARS)?;
        }
        many("parts", self.groups.len(), limits::GROUPS)?;
        for g in &self.groups {
            long("A part name", &g.name, limits::NAME_CHARS + 10)?;
            for s in &g.slides {
                let chars = s.lines.iter().map(|l| l.chars().count() + 1).sum::<usize>();
                if chars > limits::SLIDE_CHARS + 1 {
                    return Err(SongError::TooLong {
                        what: format!("A slide in {}", g.name),
                        actual: chars - 1,
                        limit: limits::SLIDE_CHARS,
                    });
                }
                if let Some(c) = &s.caption {
                    long("A caption", c, limits::CAPTION_CHARS)?;
                }
            }
        }
        many(
            "arrangements",
            self.arrangements.len(),
            limits::ARRANGEMENTS,
        )?;
        self.check_structure()?;
        let slides: HashMap<GroupId, usize> =
            self.groups.iter().map(|g| (g.id, g.slides.len())).collect();
        for a in &self.arrangements {
            // The Blank slide at the end counts (SONG-77).
            let n = a
                .items
                .iter()
                .filter_map(|o| slides.get(&o.group))
                .sum::<usize>()
                + 1;
            many("slides in an arrangement", n, limits::EXPANDED_SLIDES)?;
            many(
                "parts in an arrangement",
                a.items.len(),
                limits::EXPANDED_SLIDES,
            )?;
        }
        Ok(())
    }

    fn check_structure(&self) -> Result<(), SongError> {
        let mut ids = HashSet::new();
        let mut fresh = |id: u32| id < self.next_id && ids.insert(id);
        for g in &self.groups {
            if !fresh(g.id.0) || !g.slides.iter().all(|s| fresh(s.id.0)) {
                return Err(SongError::Damaged("two parts share an id"));
            }
        }
        for a in &self.arrangements {
            if !a.items.iter().all(|o| fresh(o.id.0)) {
                return Err(SongError::Damaged("two repeats share an id"));
            }
            if a.items.iter().any(|o| self.group(o.group).is_none()) {
                return Err(SongError::Damaged("an arrangement names a missing part"));
            }
        }
        if self.source_order.iter().any(|g| self.group(*g).is_none()) {
            return Err(SongError::Damaged("the order names a missing part"));
        }
        let unique: HashSet<_> = self.arrangements.iter().map(|a| a.id).collect();
        if unique.len() != self.arrangements.len() {
            return Err(SongError::Damaged("two arrangements share an id"));
        }
        if self.arrangement(self.default_arrangement).is_none() {
            return Err(SongError::Damaged("the default arrangement is missing"));
        }
        Ok(())
    }
}
