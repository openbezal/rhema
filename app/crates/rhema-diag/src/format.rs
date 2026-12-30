//! The log line format: `[YYYY-MM-DD][HH:MM:SS.mmm][target][LEVEL] message key=value…` (REL-50).

use std::fmt;
use std::time::SystemTime;

use tracing::{Event, Subscriber};
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields};
use tracing_subscriber::registry::LookupSpan;

use crate::stamp::log_stamp;

/// Formats every event as one line in the Rhema log format, UTC.
#[derive(Clone, Copy, Debug, Default)]
pub struct RhemaFormat;

impl<S, N> FormatEvent<S, N> for RhemaFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        write!(
            writer,
            "{}[{}][{}] ",
            log_stamp(SystemTime::now()),
            meta.target(),
            meta.level()
        )?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}
