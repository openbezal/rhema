//! The 66-book Protestant canon. Book numbers are canonical 1–66 everywhere (DATA-03); display
//! names per translation live in the Bible database, not here.

/// Old or New Testament.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Testament {
    Old,
    New,
}

/// One canonical book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BookInfo {
    /// Canonical number, 1 (Genesis) to 66 (Revelation).
    pub number: u8,
    /// USFM 3 book code (`GEN`, `JHN`, `1JN`, …).
    pub usfm: &'static str,
    /// English name, used only where a translation has no name of its own.
    pub english: &'static str,
    /// Number of chapters.
    pub chapters: u16,
    pub testament: Testament,
}

macro_rules! canon {
    ($($n:literal $usfm:literal $name:literal $ch:literal $t:ident;)*) => {
        /// All 66 books in canonical order; `BOOKS[n - 1].number == n`.
        pub const BOOKS: [BookInfo; 66] = [
            $(BookInfo { number: $n, usfm: $usfm, english: $name, chapters: $ch, testament: Testament::$t },)*
        ];
    };
}

canon! {
    1 "GEN" "Genesis" 50 Old; 2 "EXO" "Exodus" 40 Old; 3 "LEV" "Leviticus" 27 Old;
    4 "NUM" "Numbers" 36 Old; 5 "DEU" "Deuteronomy" 34 Old; 6 "JOS" "Joshua" 24 Old;
    7 "JDG" "Judges" 21 Old; 8 "RUT" "Ruth" 4 Old; 9 "1SA" "1 Samuel" 31 Old;
    10 "2SA" "2 Samuel" 24 Old; 11 "1KI" "1 Kings" 22 Old; 12 "2KI" "2 Kings" 25 Old;
    13 "1CH" "1 Chronicles" 29 Old; 14 "2CH" "2 Chronicles" 36 Old; 15 "EZR" "Ezra" 10 Old;
    16 "NEH" "Nehemiah" 13 Old; 17 "EST" "Esther" 10 Old; 18 "JOB" "Job" 42 Old;
    19 "PSA" "Psalms" 150 Old; 20 "PRO" "Proverbs" 31 Old; 21 "ECC" "Ecclesiastes" 12 Old;
    22 "SNG" "Song of Solomon" 8 Old; 23 "ISA" "Isaiah" 66 Old; 24 "JER" "Jeremiah" 52 Old;
    25 "LAM" "Lamentations" 5 Old; 26 "EZK" "Ezekiel" 48 Old; 27 "DAN" "Daniel" 12 Old;
    28 "HOS" "Hosea" 14 Old; 29 "JOL" "Joel" 3 Old; 30 "AMO" "Amos" 9 Old;
    31 "OBA" "Obadiah" 1 Old; 32 "JON" "Jonah" 4 Old; 33 "MIC" "Micah" 7 Old;
    34 "NAM" "Nahum" 3 Old; 35 "HAB" "Habakkuk" 3 Old; 36 "ZEP" "Zephaniah" 3 Old;
    37 "HAG" "Haggai" 2 Old; 38 "ZEC" "Zechariah" 14 Old; 39 "MAL" "Malachi" 4 Old;
    40 "MAT" "Matthew" 28 New; 41 "MRK" "Mark" 16 New; 42 "LUK" "Luke" 24 New;
    43 "JHN" "John" 21 New; 44 "ACT" "Acts" 28 New; 45 "ROM" "Romans" 16 New;
    46 "1CO" "1 Corinthians" 16 New; 47 "2CO" "2 Corinthians" 13 New; 48 "GAL" "Galatians" 6 New;
    49 "EPH" "Ephesians" 6 New; 50 "PHP" "Philippians" 4 New; 51 "COL" "Colossians" 4 New;
    52 "1TH" "1 Thessalonians" 5 New; 53 "2TH" "2 Thessalonians" 3 New; 54 "1TI" "1 Timothy" 6 New;
    55 "2TI" "2 Timothy" 4 New; 56 "TIT" "Titus" 3 New; 57 "PHM" "Philemon" 1 New;
    58 "HEB" "Hebrews" 13 New; 59 "JAS" "James" 5 New; 60 "1PE" "1 Peter" 5 New;
    61 "2PE" "2 Peter" 3 New; 62 "1JN" "1 John" 5 New; 63 "2JN" "2 John" 1 New;
    64 "3JN" "3 John" 1 New; 65 "JUD" "Jude" 1 New; 66 "REV" "Revelation" 22 New;
}

/// The book with canonical number `n` (1–66).
pub fn book(n: u8) -> Option<&'static BookInfo> {
    BOOKS.get(usize::from(n).checked_sub(1)?)
}

/// The book with USFM code `code` (case-insensitive). Also accepts the legacy codes used by the
/// old data pipeline (`SOL`, `EZE`, `JOE`, `NAH`, `MAR`, `JOH`, `PHI`, `JAM`, `1JO`, `2JO`, `3JO`).
pub fn book_by_usfm(code: &str) -> Option<&'static BookInfo> {
    let up = code.to_ascii_uppercase();
    let legacy = match up.as_str() {
        "SOL" => "SNG", "EZE" => "EZK", "JOE" => "JOL", "NAH" => "NAM", "MAR" => "MRK",
        "JOH" => "JHN", "PHI" => "PHP", "JAM" => "JAS", "1JO" => "1JN", "2JO" => "2JN",
        "3JO" => "3JN",
        other => other,
    };
    BOOKS.iter().find(|b| b.usfm == legacy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_dense_and_ordered() {
        for (i, b) in BOOKS.iter().enumerate() {
            assert_eq!(usize::from(b.number), i + 1);
        }
        assert_eq!(BOOKS.iter().map(|b| u32::from(b.chapters)).sum::<u32>(), 1189);
        assert_eq!(BOOKS.iter().filter(|b| b.testament == Testament::New).count(), 27);
    }

    #[test]
    fn lookups() {
        assert_eq!(book(43).unwrap().english, "John");
        assert!(book(0).is_none() && book(67).is_none());
        assert_eq!(book_by_usfm("jhn").unwrap().number, 43);
        assert_eq!(book_by_usfm("JOH").unwrap().number, 43);
        assert_eq!(book_by_usfm("SOL").unwrap().number, 22);
    }
}
