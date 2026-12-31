//! Configured outputs: what the operator set up (saved) and what each one is doing (never saved,
//! OUT-65). Plain data shared by the desk, the output service and storage.

use serde::{Deserialize, Serialize};

use crate::Desk;

/// Stable id of a configured output.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OutputId(pub u32);

/// Where an output's picture goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    /// A full-screen window on a projector or TV.
    #[default]
    Display,
    /// An NDI feed on the network.
    Ndi,
    /// An OMT (Open Media Transport) feed on the network.
    Omt,
}

impl OutputKind {
    /// A feed other computers receive, rather than a screen.
    pub fn is_feed(self) -> bool {
        match self {
            OutputKind::Display => false,
            OutputKind::Ndi | OutputKind::Omt => true,
        }
    }
}

/// How a display is recognised again after a restart or a re-plug, never by index (OUT-21).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayKey {
    /// The system's id for it, e.g. `macos:3`. Not stable across restarts on every system.
    pub native: Option<String>,
    pub name: Option<String>,
    /// Physical pixels.
    pub size: (u32, u32),
    pub position: (i32, i32),
}

impl DisplayKey {
    /// Which of the connected displays this one is (OUT-21): the same system id and name, else
    /// the only one with its name and size, else the only one with its name. `None` = it is not
    /// connected, or it could be more than one: the operator must choose, never a guess.
    pub fn find(&self, connected: &[DisplayKey]) -> Option<usize> {
        let only = |same: &dyn Fn(&DisplayKey) -> bool| {
            let mut at = connected.iter().enumerate().filter(|(_, d)| same(d)).map(|(i, _)| i);
            at.next().filter(|_| at.next().is_none())
        };
        if self.native.is_some()
            && let Some(i) = only(&|d| d.native == self.native && d.name == self.name)
        {
            return Some(i);
        }
        self.name.as_ref()?;
        only(&|d| d.name == self.name && d.size == self.size).or_else(|| only(&|d| d.name == self.name))
    }
}

/// One output as the operator set it up. Fields of the kind not in use are kept, so switching
/// between a display and a feed while editing loses nothing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSpec {
    pub id: OutputId,
    /// Shown in the desk; for a feed also the source name on the network.
    pub name: String,
    pub enabled: bool,
    /// The output that "the theme" means elsewhere (gallery, voice, remote control), and the one
    /// the desk shows unless another is chosen. Exactly one is main.
    pub main: bool,
    pub kind: OutputKind,
    /// Whether verses are shown here, and whether songs are. At least one is.
    pub bible: bool,
    pub songs: bool,
    /// Theme id, for verses.
    pub theme: String,
    /// Theme id, for songs. Empty = the same as for verses, as saved before they were separate.
    #[serde(default = "String::new")]
    pub song_theme: String,
    pub display: Option<DisplayKey>,
    /// A feed's picture size.
    pub size: (u32, u32),
    pub fps: u32,
    /// Feeds: send transparency, for laying over video (keyed).
    pub see_through: bool,
    /// Keyed outputs: Black sends solid black instead of a fully transparent picture.
    pub solid_black: bool,
}

/// The feed picture sizes offered (OUT-41).
pub const OUTPUT_SIZES: [(u32, u32); 3] = [(1280, 720), (1920, 1080), (3840, 2160)];
pub const OUTPUT_RATES: [u32; 4] = [24, 25, 30, 60];
/// The theme a new output starts with.
pub const DEFAULT_OUTPUT_THEME: &str = "builtin.classic-dark";

impl Default for OutputSpec {
    fn default() -> Self {
        OutputSpec {
            id: OutputId(1),
            name: "Main screen".into(),
            enabled: false,
            main: false,
            kind: OutputKind::Display,
            bible: true,
            songs: true,
            theme: DEFAULT_OUTPUT_THEME.into(),
            song_theme: String::new(),
            display: None,
            size: (1920, 1080),
            fps: 30,
            see_through: false,
            solid_black: false,
        }
    }
}

impl OutputSpec {
    /// Whether this output shows verses, or songs.
    pub fn shows(&self, what: Desk) -> bool {
        match what {
            Desk::Bible => self.bible,
            Desk::Songs => self.songs,
        }
    }
    pub fn theme_for(&self, what: Desk) -> &str {
        if what == Desk::Songs && !self.song_theme.is_empty() { &self.song_theme } else { &self.theme }
    }
    pub fn set_theme(&mut self, what: Desk, id: String) {
        // The other one keeps what it had.
        self.song_theme = self.theme_for(Desk::Songs).to_owned();
        match what {
            Desk::Bible => self.theme = id,
            Desk::Songs => self.song_theme = id,
        }
    }

    /// Whether going from `self` to `new` means stopping and starting the output (OUT-62). A
    /// theme or Black change is applied while it runs.
    pub fn needs_restart(&self, new: &OutputSpec) -> bool {
        let transport = |s: &OutputSpec| match s.kind {
            OutputKind::Display => (s.kind, None, s.display.clone(), None),
            OutputKind::Ndi | OutputKind::Omt => (s.kind, Some(s.name.clone()), None, Some((s.size, s.fps, s.see_through))),
        };
        self.enabled != new.enabled || transport(self) != transport(new)
    }
}

/// Every configured output, in the operator's order. Always at least one; exactly one is main.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OutputSettings {
    pub outputs: Vec<OutputSpec>,
    /// The output the Bible page's Main output panel shows; `None` = the main one.
    pub monitor: Option<OutputId>,
    /// The same for the Songs page.
    pub song_monitor: Option<OutputId>,
}

impl Default for OutputSettings {
    fn default() -> Self {
        OutputSettings { outputs: vec![OutputSpec { main: true, song_theme: DEFAULT_OUTPUT_THEME.into(), ..OutputSpec::default() }], monitor: None, song_monitor: None }
    }
}

impl OutputSettings {
    pub fn get(&self, id: OutputId) -> Option<&OutputSpec> {
        self.outputs.iter().find(|o| o.id == id)
    }
    pub fn get_mut(&mut self, id: OutputId) -> Option<&mut OutputSpec> {
        self.outputs.iter_mut().find(|o| o.id == id)
    }
    pub fn main(&self) -> Option<&OutputSpec> {
        self.outputs.iter().find(|o| o.main).or(self.outputs.first())
    }
    /// The main output for verses or for songs: the main one if it shows them, else the first
    /// that does, one that is turned on before others.
    pub fn main_for(&self, what: Desk) -> Option<&OutputSpec> {
        let shows = || self.outputs.iter().filter(|o| o.shows(what));
        self.main().filter(|m| m.shows(what)).or_else(|| shows().find(|o| o.enabled)).or_else(|| shows().next()).or_else(|| self.main())
    }
    /// The output the Main output panel mirrors, on the Bible page or on the Songs page.
    pub fn monitored(&self, on: Desk) -> Option<&OutputSpec> {
        let chosen = match on {
            Desk::Bible => self.monitor,
            Desk::Songs => self.song_monitor,
        };
        chosen.and_then(|id| self.get(id)).or_else(|| self.main_for(on))
    }
    /// The page an output belongs to, once the operator has picked different outputs on the Bible
    /// page and the Songs page: each then shows only its own page's words (OUT-67).
    pub fn page_of(&self, id: OutputId) -> Option<Desk> {
        if self.monitor.is_none() && self.song_monitor.is_none() {
            return None;
        }
        let (bible, songs) = (self.monitored(Desk::Bible)?, self.monitored(Desk::Songs)?);
        if bible.id == songs.id || !bible.shows(Desk::Bible) || !songs.shows(Desk::Songs) {
            None
        } else if id == bible.id {
            Some(Desk::Bible)
        } else {
            (id == songs.id).then_some(Desk::Songs)
        }
    }
    /// The settings as the outputs follow them: with those that belong to a page showing only that.
    pub fn in_use(&self) -> Self {
        let mut used = self.clone();
        for o in &mut used.outputs {
            if let Some(page) = self.page_of(o.id) {
                (o.bible, o.songs) = (page == Desk::Bible, page == Desk::Songs);
            }
        }
        used
    }
    pub fn set_monitor(&mut self, on: Desk, id: OutputId) {
        match on {
            Desk::Bible => self.monitor = Some(id),
            Desk::Songs => self.song_monitor = Some(id),
        }
    }

    fn next_id(&self) -> OutputId {
        OutputId(self.outputs.iter().map(|o| o.id.0).max().unwrap_or(0).saturating_add(1))
    }

    fn name_taken(&self, name: &str, except: OutputId) -> bool {
        self.outputs.iter().any(|o| o.id != except && o.name.trim().eq_ignore_ascii_case(name.trim()))
    }

    /// `base`, or `base 2`, `base 3`… if another output already has that name.
    fn free_name(&self, base: &str, except: OutputId) -> String {
        let mut name = base.trim().to_owned();
        let mut n = 2;
        while self.name_taken(&name, except) {
            name = format!("{} {n}", base.trim());
            n += 1;
        }
        name
    }

    /// Add an output, turned off, and return its id.
    pub fn add(&mut self, kind: OutputKind) -> OutputId {
        let id = self.next_id();
        let base = match kind {
            OutputKind::Display => "Screen",
            OutputKind::Ndi => "Rhema NDI",
            OutputKind::Omt => "Rhema OMT",
        };
        self.outputs.push(OutputSpec { id, name: self.free_name(base, id), kind, main: self.outputs.is_empty(), song_theme: DEFAULT_OUTPUT_THEME.into(), ..OutputSpec::default() });
        id
    }

    /// Copy an output, turned off and under a new name. The copy never becomes main, and takes
    /// no display: two outputs cannot share one.
    pub fn duplicate(&mut self, id: OutputId) -> Option<OutputId> {
        let at = self.outputs.iter().position(|o| o.id == id)?;
        let from = self.outputs.get(at)?.clone();
        let new = self.next_id();
        let base = format!("{} copy", from.name.trim());
        let copy = OutputSpec { id: new, name: self.free_name(&base, new), enabled: false, main: false, display: None, ..from };
        self.outputs.insert(at + 1, copy);
        Some(new)
    }

    /// Remove an output. The main output stays until another one is made main (OUT-63).
    pub fn remove(&mut self, id: OutputId) -> Result<(), &'static str> {
        if self.main().is_some_and(|m| m.id == id) {
            return Err("This is the main output. Make another output the main one first.");
        }
        self.outputs.retain(|o| o.id != id);
        self.monitor = self.monitor.filter(|m| *m != id);
        self.song_monitor = self.song_monitor.filter(|m| *m != id);
        Ok(())
    }

    /// Replace one output's settings, keeping exactly one main.
    pub fn put(&mut self, spec: OutputSpec) {
        let was_main = self.main().is_some_and(|m| m.id == spec.id);
        if spec.main {
            for o in &mut self.outputs {
                o.main = false;
            }
        }
        let id = spec.id;
        if let Some(o) = self.get_mut(id) {
            *o = spec;
            // Turning "main" off on the main output would leave none: it stays main.
            o.main |= was_main;
        }
    }

    /// Why `spec` cannot be saved, in words for the operator.
    pub fn problem(&self, spec: &OutputSpec) -> Option<String> {
        if spec.name.trim().is_empty() {
            return Some("Give this output a name.".into());
        }
        if self.name_taken(&spec.name, spec.id) {
            return Some("Another output already has this name.".into());
        }
        if !spec.bible && !spec.songs {
            return Some("Turn on Bible or songs, or both.".into());
        }
        if spec.kind == OutputKind::Display
            && let Some(d) = &spec.display
            && let Some(o) = self.outputs.iter().find(|o| o.id != spec.id && o.kind == OutputKind::Display && o.display.as_ref() == Some(d))
        {
            return Some(format!("“{}” already uses this display.", o.name));
        }
        None
    }

    /// Repair settings read from storage, so the rest of the app can rely on them.
    pub fn sanitized(mut self) -> Self {
        let mut seen = Vec::new();
        self.outputs.retain(|o| {
            let new = !seen.contains(&o.id);
            seen.push(o.id);
            new
        });
        if self.outputs.is_empty() {
            return Self::default();
        }
        let main = self.outputs.iter().position(|o| o.main).unwrap_or(0);
        for (i, o) in self.outputs.iter_mut().enumerate() {
            o.main = i == main;
            if !o.bible && !o.songs {
                (o.bible, o.songs) = (true, true);
            }
            // From here on the two are separate.
            o.song_theme = o.theme_for(Desk::Songs).to_owned();
            if !OUTPUT_SIZES.contains(&o.size) {
                o.size = (1920, 1080);
            }
            if !OUTPUT_RATES.contains(&o.fps) {
                o.fps = 30;
            }
        }
        for i in 0..self.outputs.len() {
            let Some((id, name)) = self.outputs.get(i).map(|o| (o.id, o.name.clone())) else { continue };
            let base = if name.trim().is_empty() { "Output" } else { &name };
            let free = self.free_name(base, id);
            if let Some(o) = self.outputs.get_mut(i) {
                o.name = free;
            }
        }
        self.monitor = self.monitor.filter(|id| self.get(*id).is_some());
        self.song_monitor = self.song_monitor.filter(|id| self.get(*id).is_some());
        self
    }
}

/// What an output is doing now (OUT-47), as reported by the output service.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum OutputState {
    #[default]
    Off,
    Opening,
    Live,
    /// Its display is not connected (or none is chosen).
    WaitingForDisplay,
    Error(String),
}

/// The shared step through what is Live (OUT-08).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pages {
    pub rev: crate::PresentRev,
    /// 0-based step the outputs were asked for. Past the end = the last one.
    pub page: u16,
    pub count: u16,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outputs_can_be_added_copied_and_removed_with_one_main() {
        let mut s = OutputSettings::default();
        let a = s.add(OutputKind::Ndi);
        let b = s.add(OutputKind::Ndi);
        assert_eq!(s.get(a).unwrap().name, "Rhema NDI");
        assert_eq!(s.get(b).unwrap().name, "Rhema NDI 2");
        s.get_mut(a).unwrap().enabled = true;
        let c = s.duplicate(a).unwrap();
        let copy = s.get(c).unwrap();
        assert!(!copy.enabled && !copy.main, "a copy starts off");
        assert_eq!(copy.name, "Rhema NDI copy");
        assert!(s.remove(OutputId(1)).is_err(), "the main output cannot be removed (OUT-63)");
        let mut main = s.get(b).unwrap().clone();
        main.main = true;
        s.put(main);
        assert_eq!(s.outputs.iter().filter(|o| o.main).count(), 1);
        s.monitor = Some(OutputId(1));
        s.remove(OutputId(1)).unwrap();
        assert_eq!(s.monitored(Desk::Bible).unwrap().id, b, "a removed output is no longer mirrored");
        let mut off = s.get(b).unwrap().clone();
        off.main = false;
        s.put(off);
        assert!(s.get(b).unwrap().main, "there is always a main output");
    }

    #[test]
    fn names_and_displays_are_not_shared() {
        let mut s = OutputSettings::default();
        let id = s.add(OutputKind::Display);
        let hdmi = DisplayKey { name: Some("HDMI".into()), size: (1920, 1080), ..DisplayKey::default() };
        s.get_mut(OutputId(1)).unwrap().display = Some(hdmi.clone());
        let mut o = s.get(id).unwrap().clone();
        o.name = " main SCREEN ".into();
        assert!(s.problem(&o).unwrap().contains("name"));
        o.name = "Balcony".into();
        o.display = Some(hdmi);
        assert_eq!(s.problem(&o).unwrap(), "“Main screen” already uses this display.");
        o.display = None;
        assert_eq!(s.problem(&o), None);
    }

    #[test]
    fn only_transport_changes_need_a_restart() {
        let ndi = OutputSpec { kind: OutputKind::Ndi, enabled: true, ..OutputSpec::default() };
        assert!(!ndi.needs_restart(&OutputSpec { theme: "x".into(), solid_black: true, main: true, ..ndi.clone() }));
        assert!(ndi.needs_restart(&OutputSpec { fps: 60, ..ndi.clone() }));
        assert!(ndi.needs_restart(&OutputSpec { name: "Other".into(), ..ndi.clone() }), "the NDI name is the source name");
        assert!(ndi.needs_restart(&OutputSpec { kind: OutputKind::Omt, ..ndi.clone() }));
        let screen = OutputSpec { kind: OutputKind::Display, ..ndi };
        assert!(!screen.needs_restart(&OutputSpec { name: "Other".into(), fps: 60, ..screen.clone() }));
    }

    #[test]
    fn damaged_settings_are_repaired_and_round_trip() {
        let bad = OutputSettings {
            outputs: vec![
                OutputSpec { name: "A".into(), size: (7, 7), fps: 0, ..OutputSpec::default() },
                OutputSpec { name: "gone".into(), ..OutputSpec::default() },
                OutputSpec { id: OutputId(2), name: "a".into(), main: true, ..OutputSpec::default() },
            ],
            monitor: Some(OutputId(9)),
            song_monitor: Some(OutputId(9)),
        }
        .sanitized();
        assert_eq!(bad.outputs.len(), 2);
        assert_eq!((bad.outputs[0].size, bad.outputs[0].fps), ((1920, 1080), 30));
        assert_ne!(bad.outputs[0].name.to_lowercase(), bad.outputs[1].name.to_lowercase());
        assert_eq!((bad.main().unwrap().id, bad.monitor, bad.song_monitor), (OutputId(2), None, None));
        let json = serde_json::to_string(&bad).unwrap();
        assert_eq!(serde_json::from_str::<OutputSettings>(&json).unwrap(), bad);
        assert_eq!(OutputSettings { outputs: vec![], ..OutputSettings::default() }.sanitized(), OutputSettings::default());
    }

    #[test]
    fn songs_have_a_theme_and_a_main_output_of_their_own() {
        // Saved before songs had their own: they start with the theme they were shown in.
        let old = r#"{"outputs":[{"id":1,"name":"Hall","theme":"x","main":true},{"id":2,"name":"Stream","theme":"y"}]}"#;
        let mut s = serde_json::from_str::<OutputSettings>(old).unwrap().sanitized();
        let hall = |s: &OutputSettings| s.get(OutputId(1)).unwrap().clone();
        assert_eq!((hall(&s).bible, hall(&s).songs, hall(&s).song_theme.as_str()), (true, true, "x"));
        s.get_mut(OutputId(1)).unwrap().set_theme(Desk::Bible, "z".into());
        assert_eq!((hall(&s).theme_for(Desk::Bible), hall(&s).theme_for(Desk::Songs)), ("z", "x"));

        s.get_mut(OutputId(1)).unwrap().songs = false;
        assert_eq!(s.main_for(Desk::Bible).unwrap().id, OutputId(1));
        assert_eq!(s.monitored(Desk::Songs).unwrap().id, OutputId(2), "the main output does not show songs");
        s.set_monitor(Desk::Bible, OutputId(2));
        s.set_monitor(Desk::Songs, OutputId(1));
        assert_eq!((s.monitored(Desk::Bible).unwrap().id, s.monitored(Desk::Songs).unwrap().id), (OutputId(2), OutputId(1)));

        // Different outputs on the two pages: each is for its own page, until they are the same.
        let flags = |s: &OutputSettings| s.in_use().outputs.iter().map(|o| (o.bible, o.songs)).collect::<Vec<_>>();
        for o in &mut s.outputs {
            (o.bible, o.songs) = (true, true);
        }
        assert_eq!(flags(&s), [(false, true), (true, false)]);
        assert_eq!(s.in_use().in_use(), s.in_use());
        s.set_monitor(Desk::Songs, OutputId(2));
        assert_eq!(flags(&s), [(true, true), (true, true)]);

        let none = OutputSpec { bible: false, songs: false, ..hall(&s) };
        assert!(s.problem(&none).unwrap().contains("Bible or songs"));
    }

    #[test]
    fn a_display_is_found_again_but_never_guessed() {
        let d = |native: &str, name: &str, w| DisplayKey { native: Some(native.into()), name: Some(name.into()), size: (w, 1080), position: (0, 0) };
        let saved = d("macos:3", "Epson", 1920);
        let laptop = d("macos:1", "Built-in", 3456);
        assert_eq!(saved.find(&[laptop.clone(), d("macos:3", "Epson", 1280)]), Some(1), "same id, new resolution");
        assert_eq!(saved.find(&[laptop.clone(), d("macos:9", "Epson", 1920)]), Some(1), "a new id after a restart");
        assert_eq!(saved.find(&[d("macos:8", "Epson", 1280), d("macos:9", "Epson", 1920)]), Some(1), "size decides between twins");
        assert_eq!(saved.find(&[d("macos:8", "Epson", 1920), d("macos:9", "Epson", 1920)]), None, "twins: ask");
        assert_eq!(saved.find(&[d("macos:3", "Built-in", 3456)]), None, "its id now belongs to the laptop screen");
        assert_eq!(saved.find(&[laptop]), None);
        assert_eq!(DisplayKey::default().find(&[DisplayKey::default()]), None, "nothing to go by");
    }
}
