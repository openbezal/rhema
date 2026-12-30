//! The desk's line icons (24 grid, 1.7 stroke), drawn in their element's colour. Same paths as
//! `docs/rewrite/design/live-desk.html`.

use rune::Icon;

macro_rules! line_icon {
    ($name:ident, $id:literal, $body:literal) => {
        pub static $name: Icon = Icon {
            name: concat!("rhema-", $id),
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

line_icon!(
    SEARCH,
    "search",
    r#"<circle cx="11" cy="11" r="7"/><path d="m20 20-3.5-3.5"/>"#
);
line_icon!(
    SPARK,
    "spark",
    r#"<path d="M12 3v4M12 17v4M3 12h4M17 12h4M6 6l2.5 2.5M15.5 15.5 18 18M6 18l2.5-2.5M15.5 8.5 18 6"/>"#
);
line_icon!(TEXT, "text", r#"<path d="M4 7V5h16v2M9 19h6M12 5v14"/>"#);
line_icon!(
    CAST,
    "cast",
    r#"<path d="M2 8V6a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2h-6"/><path d="M2 12a8 8 0 0 1 8 8M2 16a4 4 0 0 1 4 4"/>"#
);
line_icon!(
    PALETTE,
    "palette",
    r#"<circle cx="12" cy="12" r="9"/><circle cx="8" cy="10" r="1"/><circle cx="12" cy="7.5" r="1"/><circle cx="16" cy="10" r="1"/>"#
);
line_icon!(
    GEAR,
    "gear",
    r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M4.2 4.2l2.1 2.1M17.7 17.7l2.1 2.1M2 12h3M19 12h3M4.2 19.8l2.1-2.1M17.7 6.3l2.1-2.1"/>"#
);
line_icon!(LEFT, "left", r#"<path d="m15 18-6-6 6-6"/>"#);
line_icon!(RIGHT, "right", r#"<path d="m9 18 6-6-6-6"/>"#);
line_icon!(DOWN, "down", r#"<path d="m6 9 6 6 6-6"/>"#);
line_icon!(PLUS, "plus", r#"<path d="M12 5v14M5 12h14"/>"#);
line_icon!(PLAY, "play", r#"<path d="M7 5v14l11-7z"/>"#);
line_icon!(X, "x", r#"<path d="M18 6 6 18M6 6l12 12"/>"#);
line_icon!(
    POP,
    "pop",
    r#"<path d="M14 4h6v6M20 4l-8 8M18 14v5a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V7a1 1 0 0 1 1-1h5"/>"#
);
line_icon!(
    STOP,
    "stop",
    r#"<rect x="6" y="6" width="12" height="12" rx="2"/>"#
);
line_icon!(
    MIC,
    "mic",
    r#"<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>"#
);
line_icon!(
    SCREEN,
    "screen",
    r#"<rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4"/>"#
);
line_icon!(CHECK, "check", r#"<path d="m5 12 5 5 9-10"/>"#);
