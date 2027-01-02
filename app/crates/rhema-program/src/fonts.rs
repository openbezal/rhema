//! The fonts every Rhema window and output is built with (OUT-74, DS-06). The operator window and
//! the compositor's stage load the same files, so a theme measures and draws the same in both.
//! All are OFL licensed; the licences sit beside the files.
//!
//! Inter is the program default: of the three only it places Yoruba's stacked marks (ọ́, ẹ̀)
//! correctly. Newsreader and Instrument Sans push the tone mark off the letter, so built-in
//! themes never use them.

pub const INSTRUMENT_SANS: &[u8] = include_bytes!("../assets/fonts/InstrumentSans.ttf");
pub const NEWSREADER: &[u8] = include_bytes!("../assets/fonts/Newsreader.ttf");
pub const INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");

/// Pass to `AppSpec::fonts`.
pub const FONTS: &[&[u8]] = &[INSTRUMENT_SANS, NEWSREADER, INTER];
/// Pass to `AppSpec::families`: Instrument Sans is the operator window's sans family.
pub const FAMILIES: (&str, &str) = ("Instrument Sans", "ui-monospace");

/// What a theme that names no font is drawn in.
pub const DEFAULT: &str = "Inter";
/// Families that are always available to a theme, with what to know when choosing one.
pub const BUNDLED: &[(&str, &str)] =
    &[(DEFAULT, "Places every accent correctly"), ("Newsreader", "Serif, not for Yoruba"), ("Instrument Sans", "Sans, not for Yoruba")];
