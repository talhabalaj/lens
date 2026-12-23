//! For tests, also those of the app: texts that a stranger could send to make the code that takes
//! mail apart trip over itself. They are the same in every run.

/// What that code looks for, by what belongs together.
const GROUPS: &[&[&str]] = &[
    // Addresses in HTML, also one inside another.
    &[
        "=", "\"", "'", "(", ")", ">", " ", "x", "é", "&quot;", "&#39;", "cid:", "CID:", "data:",
    ],
    &[
        "src=",
        "url(",
        "https:",
        "http://",
        "//",
        "https://a.example/",
        "\"",
        ")",
        " ",
        "&amp;",
        "é",
    ],
    // Tags and signs.
    &[
        "<", ">", "</", "/", "<!--", "-->", "<style>", "</style>", "<script", "<title", "=", "\"",
        "x",
    ],
    &[
        "<img ",
        "<a href=",
        "<link",
        "<meta",
        "http-equiv",
        "<blockquote",
        "gmail_quote",
        "<b",
        ">",
        "İ",
    ],
    &[
        "&",
        ";",
        "#",
        "&amp;",
        "&#x1F600;",
        "&#0;",
        "&eacute;",
        "&aé;",
        "&#xFFFFFFFF;",
        "e",
        "é",
    ],
    // Headers and names.
    &[
        "<",
        ">",
        "@",
        "a@b.example",
        ",",
        "\"",
        "\\",
        "(",
        ")",
        ":",
        ";",
        "=?utf-8?B?",
        "?=",
        "\r\n",
        "é",
    ],
    &[
        "mailto:",
        "?",
        "&",
        "=",
        "%",
        "%4",
        "%C3%A9",
        "%é",
        "+",
        "#",
        "body=",
        "to=",
        "a@b.example",
    ],
    &[
        ".", "/", "\\", ":", "~", " ", "pdf", "exe", "\u{202e}", "\0", "日本", "é",
    ],
    // Searches.
    &[
        "from:",
        "label:",
        "before:",
        "newer_than:",
        "2026-02-30",
        "99999999999d",
        "is:",
        "OR",
        " ",
        "é",
    ],
    &[
        "(", ")", "{", "}", "\"", "-", "|", "+", ":", " ", "x", "OR", "subject:", "larger:",
    ],
    // Text, with letters of several bytes to cut in half.
    &[
        "\n-- \n", "\n\nOn ", "wrote:", "> ", "\r\n", "\n", "\t", " ", "1", "x", "…", ".",
    ],
    &[
        "ß",
        "İ",
        "ﬁ",
        "日本",
        "👩‍👩‍👧",
        "\u{301}",
        "\u{200b}",
        "\u{feff}",
        "\u{2028}",
        "\u{a0}",
        " ",
        "x",
    ],
];

/// Writes the text that was too much, which the panic itself does not say.
struct Blame<'a>(&'a str);

impl Drop for Blame<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("it was this text: {:?}", self.0);
        }
    }
}

/// Hands over many texts. The check passes when nothing panics.
pub fn each(check: impl Fn(&str)) {
    let mut dice = 0x9e37_79b9_7f4a_7c15_u64;
    let mut below = |limit: usize| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        usize::try_from(dice >> 33).unwrap() % limit
    };
    for _ in 0..20_000 {
        // Mostly from one group, so that what belongs together meets often.
        let main = GROUPS[below(GROUPS.len())];
        let text: String = (0..below(24))
            .map(|_| {
                let group = if below(8) == 0 {
                    GROUPS[below(GROUPS.len())]
                } else {
                    main
                };
                group[below(group.len())]
            })
            .collect();
        let blame = Blame(&text);
        check(&text);
        drop(blame);
    }
}
