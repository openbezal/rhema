//! Device identity, saved-selection matching and fallback order (STT-01..04, §4.1–4.2).

use std::fmt;

/// Audio host API a device belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum HostKind {
    CoreAudio,
    Wasapi,
    Asio,
    Alsa,
    PipeWire,
    PulseAudio,
    Jack,
    /// Any other host, by its lowercase name.
    Other(String),
}

impl HostKind {
    /// From a host name as the audio library reports it (case-insensitive).
    pub fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "coreaudio" => Self::CoreAudio,
            "wasapi" => Self::Wasapi,
            "asio" => Self::Asio,
            "alsa" => Self::Alsa,
            "pipewire" => Self::PipeWire,
            "pulseaudio" | "pulse" => Self::PulseAudio,
            "jack" => Self::Jack,
            other => Self::Other(other.to_owned()),
        }
    }

    /// Lowercase name, the inverse of [`HostKind::from_name`].
    pub fn name(&self) -> &str {
        match self {
            Self::CoreAudio => "coreaudio",
            Self::Wasapi => "wasapi",
            Self::Asio => "asio",
            Self::Alsa => "alsa",
            Self::PipeWire => "pipewire",
            Self::PulseAudio => "pulseaudio",
            Self::Jack => "jack",
            Self::Other(s) => s,
        }
    }
}

/// Stable identity of an input device (§4.1). `stable_id` comes from the OS (CoreAudio UID,
/// WASAPI endpoint id, ALSA/PipeWire node name), never from list position. Machine-local: stored
/// in the profile, never exported.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceKey {
    pub host: HostKind,
    pub stable_id: String,
    /// Display name at the time of selection (for name-only matching, STT-02).
    pub name: String,
    pub channels: u16,
}

impl DeviceKey {
    /// Whether two keys name the same OS device (host + stable id; name and channels may drift).
    pub fn same_device(&self, other: &DeviceKey) -> bool {
        self.host == other.host && self.stable_id == other.stable_id
    }
}

impl fmt::Display for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

/// One entry of the device list (STT-01).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub key: DeviceKey,
    /// Native sample rate of the default input configuration.
    pub sample_rate: u32,
    pub is_default: bool,
}

impl DeviceInfo {
    pub fn name(&self) -> &str {
        &self.key.name
    }
}

/// Result of matching a saved selection against the current device list (STT-02).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMatch<'a> {
    /// Same stable id: use it silently.
    ByKey(&'a DeviceInfo),
    /// No device has the key, but exactly one has the saved name. Announce it, and update the
    /// saved key only after the operator confirms.
    ByName(&'a DeviceInfo),
    /// No device has the key, and the name matches none or more than one.
    NotFound { same_name: usize },
}

impl<'a> SelectionMatch<'a> {
    pub fn device(&self) -> Option<&'a DeviceInfo> {
        match self {
            Self::ByKey(d) | Self::ByName(d) => Some(d),
            Self::NotFound { .. } => None,
        }
    }
}

/// Matches a saved device key: stable key first, then exact name only when unique.
pub fn match_saved<'a>(saved: &DeviceKey, devices: &'a [DeviceInfo]) -> SelectionMatch<'a> {
    if let Some(d) = devices.iter().find(|d| d.key.same_device(saved)) {
        return SelectionMatch::ByKey(d);
    }
    let mut named = devices.iter().filter(|d| d.key.name == saved.name);
    match (named.next(), named.next()) {
        (Some(d), None) => SelectionMatch::ByName(d),
        (None, _) => SelectionMatch::NotFound { same_name: 0 },
        (Some(_), Some(_)) => SelectionMatch::NotFound {
            same_name: 2 + named.count(),
        },
    }
}

/// Default name patterns for virtual loopback devices, skipped in fallback step 3 only (§4.2).
pub const DEFAULT_LOOPBACK_PATTERNS: [&str; 4] =
    ["BlackHole", "Loopback", "CABLE Output", "Soundflower"];

/// Candidate devices to fall back to, in order (§4.2): the operator's ordered list, then the OS
/// default, then any other device in OS order, skipping loopbacks in that last step. `exclude`
/// (the device that failed) never appears. Each device appears once. Whether a candidate can
/// actually be opened is up to the caller.
pub fn fallback_order<'a>(
    devices: &'a [DeviceInfo],
    operator_list: &[DeviceKey],
    loopback_patterns: &[String],
    exclude: Option<&DeviceKey>,
) -> Vec<&'a DeviceInfo> {
    let mut out: Vec<&DeviceInfo> = Vec::new();
    let push = |d: &'a DeviceInfo, out: &mut Vec<&'a DeviceInfo>| {
        let excluded = exclude.is_some_and(|e| e.same_device(&d.key));
        if !excluded && !out.iter().any(|o| o.key.same_device(&d.key)) {
            out.push(d);
        }
    };
    for wanted in operator_list {
        if let Some(d) = match_saved(wanted, devices).device() {
            push(d, &mut out);
        }
    }
    if let Some(d) = devices.iter().find(|d| d.is_default) {
        push(d, &mut out);
    }
    for d in devices {
        let lower = d.key.name.to_lowercase();
        let loopback = loopback_patterns
            .iter()
            .any(|p| !p.is_empty() && lower.contains(&p.to_lowercase()));
        if !loopback {
            push(d, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, default: bool) -> DeviceInfo {
        DeviceInfo {
            key: DeviceKey {
                host: HostKind::CoreAudio,
                stable_id: id.into(),
                name: name.into(),
                channels: 1,
            },
            sample_rate: 48_000,
            is_default: default,
        }
    }

    fn patterns() -> Vec<String> {
        DEFAULT_LOOPBACK_PATTERNS
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    #[test]
    fn host_names_round_trip() {
        for h in [
            "coreaudio",
            "wasapi",
            "alsa",
            "pipewire",
            "jack",
            "asio",
            "pulseaudio",
            "weird",
        ] {
            assert_eq!(HostKind::from_name(h).name(), h);
        }
        assert_eq!(HostKind::from_name("CoreAudio"), HostKind::CoreAudio);
    }

    #[test]
    fn key_wins_over_name() {
        let devices = vec![
            dev("uid-a", "Shure MV7", false),
            dev("uid-b", "Shure MV7 (2)", true),
        ];
        let saved = DeviceKey {
            name: "Old name".into(),
            ..devices[0].key.clone()
        };
        assert_eq!(
            match_saved(&saved, &devices),
            SelectionMatch::ByKey(&devices[0])
        );
    }

    #[test]
    fn unique_name_matches_and_duplicates_do_not() {
        let devices = vec![
            dev("uid-a2", "Shure MV7", false),
            dev("uid-b", "MacBook Pro Microphone", true),
        ];
        let saved = DeviceKey {
            stable_id: "uid-a".into(),
            ..devices[0].key.clone()
        };
        assert_eq!(
            match_saved(&saved, &devices),
            SelectionMatch::ByName(&devices[0])
        );

        let twins = vec![dev("x1", "USB Audio", false), dev("x2", "USB Audio", false)];
        let saved = DeviceKey {
            stable_id: "x0".into(),
            ..twins[0].key.clone()
        };
        assert_eq!(
            match_saved(&saved, &twins),
            SelectionMatch::NotFound { same_name: 2 }
        );
        let saved = DeviceKey {
            stable_id: "x0".into(),
            name: "Gone".into(),
            ..twins[0].key.clone()
        };
        assert_eq!(
            match_saved(&saved, &twins),
            SelectionMatch::NotFound { same_name: 0 }
        );
    }

    #[test]
    fn fallback_order_follows_spec() {
        let devices = vec![
            dev("bh", "BlackHole 2ch", false),
            dev("usb", "USB Interface", false),
            dev("mbp", "MacBook Pro Microphone", true),
            dev("sel", "Shure MV7", false),
            dev("cam", "Webcam Mic", false),
        ];
        let operator = vec![devices[4].key.clone(), devices[0].key.clone()];
        let order = fallback_order(&devices, &operator, &patterns(), Some(&devices[3].key));
        let names: Vec<&str> = order.iter().map(|d| d.name()).collect();
        // Operator list (loopback allowed there), default, then the rest minus loopback/excluded.
        assert_eq!(
            names,
            vec![
                "Webcam Mic",
                "BlackHole 2ch",
                "MacBook Pro Microphone",
                "USB Interface"
            ]
        );
    }

    #[test]
    fn loopback_skipped_in_step_three_only() {
        let devices = vec![
            dev("bh", "BlackHole 2ch", false),
            dev("cable", "CABLE Output (VB)", false),
        ];
        assert!(fallback_order(&devices, &[], &patterns(), None).is_empty());
        let devices = vec![dev("bh", "BlackHole 2ch", true)];
        assert_eq!(
            fallback_order(&devices, &[], &patterns(), None).len(),
            1,
            "OS default is step 2"
        );
    }
}
