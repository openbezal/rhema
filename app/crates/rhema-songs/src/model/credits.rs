//! Credits and rights (SONG-86, SONG-87, SONG-89, SONG-132).

use serde::{Deserialize, Serialize};

use crate::fold::squash;

/// What is known about the right to show the words. Stored and shown only: it never blocks
/// presenting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rights {
    #[default]
    Unknown,
    /// The "Public domain" flag of SONG-86.
    PublicDomain,
    NeedsLicence,
    NotPermitted,
}

impl Rights {
    /// Reads a hymn book's wording in any case. `None` is a wording this engine does not know.
    pub fn read(text: &str) -> Option<Self> {
        let t = squash(text);
        if t.is_empty() {
            Some(Self::Unknown)
        } else if t.contains("publicdomain") {
            Some(Self::PublicDomain)
        } else if t.contains("notpermitted") {
            Some(Self::NotPermitted)
        } else if t.contains("permittedunder") {
            Some(Self::NeedsLicence)
        } else {
            None
        }
    }
}

/// A number inside one book: "GHS 202". `book` is the short code; two books can both have a 202.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HymnNumber {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book: Option<String>,
    pub number: String,
}

impl HymnNumber {
    /// "GHS 202", or "202" without a book.
    pub fn label(&self) -> String {
        match &self.book {
            Some(b) => format!("{b} {}", self.number),
            None => self.number.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Credits {
    pub authors: Vec<String>,
    /// Who is known for singing it, to tell songs with the same title apart. Not a credit: they may
    /// not have written it. Left out when empty, so that a hymn keeps its mark (SONG-130).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub singer: Option<String>,
    /// Without the © sign: "2019 Hillside Songs".
    pub copyright: Option<String>,
    pub ccli_number: Option<String>,
    pub hymn: Option<HymnNumber>,
    pub publisher: Option<String>,
    pub rights: Rights,
}

pub const DEFAULT_CREDITS_FORMAT: &str =
    "{title} · {authors} · © {copyright} · CCLI Song # {ccli} · CCLI Licence # {licence}";

impl Credits {
    pub fn is_public_domain(&self) -> bool {
        self.rights == Rights::PublicDomain
    }

    /// The muted "No credits" mark (SONG-89).
    pub fn is_missing(&self) -> bool {
        self.copyright.is_none() && self.ccli_number.is_none() && !self.is_public_domain()
    }

    /// SONG-87: the parts between "·" whose fields are empty are left out with their labels.
    pub fn line(&self, title: &str, church_licence: &str, format: &str) -> String {
        let authors = self.authors.join(", ");
        let or_empty = |o: &Option<String>| o.clone().unwrap_or_default();
        let mut fields = vec![
            ("{title}", title.to_owned()),
            ("{authors}", authors),
            ("{copyright}", or_empty(&self.copyright)),
            ("{ccli}", or_empty(&self.ccli_number)),
            ("{licence}", church_licence.to_owned()),
            ("{publisher}", or_empty(&self.publisher)),
        ];
        let format = if self.is_public_domain() {
            for (_, v) in fields.iter_mut().skip(2) {
                v.clear();
            }
            format!("{format} · Public domain")
        } else {
            format.to_owned()
        };
        format
            .split('·')
            .filter_map(|part| {
                let mut out = part.trim().to_owned();
                for (key, value) in &fields {
                    if out.contains(key) {
                        if value.trim().is_empty() {
                            return None;
                        }
                        out = out.replace(key, value.trim());
                    }
                }
                (!out.is_empty()).then_some(out)
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_line_leaves_empty_fields_out() {
        let mut c = Credits {
            authors: vec!["Ada Obi".into(), "Femi Cole".into()],
            copyright: Some("2019 Hillside".into()),
            ccli_number: Some("77".into()),
            ..Default::default()
        };
        let f = DEFAULT_CREDITS_FORMAT;
        assert_eq!(
            c.line("Lantern", "42", f),
            "Lantern · Ada Obi, Femi Cole · © 2019 Hillside · CCLI Song # 77 · CCLI Licence # 42"
        );
        c.copyright = None;
        assert_eq!(
            c.line("Lantern", "", f),
            "Lantern · Ada Obi, Femi Cole · CCLI Song # 77"
        );
        c.rights = Rights::PublicDomain;
        assert_eq!(
            c.line("Lantern", "42", f),
            "Lantern · Ada Obi, Femi Cole · Public domain"
        );
        assert!(Credits::default().is_missing());
        assert!(!c.is_missing());
    }

    #[test]
    fn rights_wordings() {
        for (text, want) in [
            ("Public Domain", Some(Rights::PublicDomain)),
            ("PUBLICDOMAIN", Some(Rights::PublicDomain)),
            ("Projection Permitted Under", Some(Rights::NeedsLicence)),
            ("projection NOT permitted", Some(Rights::NotPermitted)),
            ("", Some(Rights::Unknown)),
            ("ask the office", None),
        ] {
            assert_eq!(Rights::read(text), want, "{text}");
        }
    }
}
