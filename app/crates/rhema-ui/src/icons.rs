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
line_icon!(ALIGN_LEFT, "align-left", r#"<path d="M4 6h16M4 12h9M4 18h13"/>"#);
line_icon!(ALIGN_CENTER, "align-center", r#"<path d="M4 6h16M7.5 12h9M5.5 18h13"/>"#);
line_icon!(ALIGN_RIGHT, "align-right", r#"<path d="M4 6h16M11 12h9M7 18h13"/>"#);
line_icon!(ALIGN_JUSTIFY, "align-justify", r#"<path d="M4 6h16M4 12h16M4 18h16"/>"#);
line_icon!(VALIGN_TOP, "valign-top", r#"<path d="M4 4h16M12 20V9M8 13l4-4 4 4"/>"#);
line_icon!(VALIGN_CENTER, "valign-center", r#"<path d="M4 12h16M12 3v5M12 21v-5M9.5 6 12 8.5 14.5 6M9.5 18l2.5-2.5 2.5 2.5"/>"#);
line_icon!(VALIGN_BOTTOM, "valign-bottom", r#"<path d="M4 20h16M12 4v11M8 11l4 4 4-4"/>"#);
line_icon!(UNDO, "undo", r#"<path d="M8 5 4 9l4 4"/><path d="M4 9h10a5.5 5.5 0 0 1 0 11h-3"/>"#);
line_icon!(REDO, "redo", r#"<path d="m16 5 4 4-4 4"/><path d="M20 9H10a5.5 5.5 0 0 0 0 11h3"/>"#);
line_icon!(COPY, "copy", r#"<rect x="9" y="9" width="11" height="11" rx="2"/><path d="M5 15a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1h9a1 1 0 0 1 1 1"/>"#);
line_icon!(TRASH, "trash", r#"<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"/>"#);
line_icon!(IMPORT, "import", r#"<path d="M12 4v11M8 11l4 4 4-4M4 16v3a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-3"/>"#);
line_icon!(EXPORT, "export", r#"<path d="M12 15V4M8 8l4-4 4 4M4 16v3a1 1 0 0 0 1 1h14a1 1 0 0 0 1-1v-3"/>"#);
line_icon!(PENCIL, "pencil", r#"<path d="m4 20 1-4L16 5l3 3L8 19zM14 7l3 3"/>"#);
line_icon!(IMAGE, "image", r#"<rect x="4" y="5" width="16" height="14" rx="2"/><circle cx="9" cy="10" r="1.5"/><path d="m5 18 5-5 3 3 3-3 4 4"/>"#);
line_icon!(LAYOUT, "layout", r#"<rect x="4" y="5" width="16" height="14" rx="2"/><path d="M4 14h16"/>"#);
line_icon!(BOX, "box", r#"<rect x="4" y="7" width="16" height="10" rx="2"/>"#);
line_icon!(BOOKMARK, "bookmark", r#"<path d="M7 4h10v16l-5-4-5 4z"/>"#);
line_icon!(
    LANGUAGES,
    "languages",
    r#"<path d="M4 6h9M8.5 4v2M11 6c-1 4-3.500 6-6.500 7M6 9c1 2 3 3.500 5 4M12 20l4-9 4 9M13.500 17h5"/>"#
);
line_icon!(
    BOOK,
    "book",
    r#"<path d="M12 6c-2-1.500-5-2-8-2v14c3 0 6 .5 8 2 2-1.500 5-2 8-2V4c-3 0-6 .5-8 2zM12 6v14"/>"#
);
line_icon!(
    DRIVE,
    "drive",
    r#"<rect x="3" y="12" width="18" height="8" rx="2"/><path d="m4 12 3-7h10l3 7M7 16h.01M11 16h.01"/>"#
);
line_icon!(
    KEYBOARD,
    "keyboard",
    r#"<rect x="2" y="6" width="20" height="12" rx="2"/><path d="M6 10h.01M10 10h.01M14 10h.01M18 10h.01M8 14h8"/>"#
);
line_icon!(
    INFO,
    "info",
    r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/>"#
);
line_icon!(
    NETWORK,
    "network",
    r#"<path d="M5 12a10 10 0 0 1 14 0M8 15.500a5.500 5.500 0 0 1 8 0M12 19h.01M2 8.500a15 15 0 0 1 20 0"/>"#
);
line_icon!(
    FOLDER,
    "folder",
    r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 3h8a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#
);
