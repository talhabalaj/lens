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

/// Numbers below a limit, the same ones each time.
fn dice() -> impl FnMut(usize) -> usize {
    let mut dice = 0x9e37_79b9_7f4a_7c15_u64;
    move |limit| {
        dice ^= dice << 13;
        dice ^= dice >> 7;
        dice ^= dice << 17;
        usize::try_from(dice >> 33).unwrap() % limit
    }
}

/// Hands over long texts, in which the same few pieces come again and again. The check
/// passes when each takes about as long as one that goes through the text once, and fails for code
/// that goes back, or looks ahead to the end, for each piece.
pub fn long(check: impl Fn(&str) + Sync) {
    const SIZE: usize = 400_000;
    const TIME: std::time::Duration = std::time::Duration::from_secs(2);
    let mut below = dice();
    let mut texts: Vec<String> = vec![];
    for group in GROUPS {
        for count in 1..=6 {
            // Something that begins and never ends, and then what may look for the end of it.
            let mut text = group[below(group.len())].to_owned();
            let again: String = (0..count).map(|_| group[below(group.len())]).collect();
            text += &again.repeat(SIZE / again.len());
            texts.push(text);
        }
    }
    // These once took minutes.
    for again in [
        "<a =\">\"",
        "url(//",
        "http://)",
        ")",
        "a:\n",
        "(",
        "<!--",
        "&",
    ] {
        texts.push(again.repeat(SIZE / again.len()));
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(text) =
                    texts.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let start = std::time::Instant::now();
                    check(text);
                    let took = start.elapsed();
                    let shown: String = text.chars().take(80).collect();
                    assert!(took < TIME, "{took:?} for {shown:?}…");
                }
            });
        }
    });
}

/// Hands over many texts. The check passes when nothing panics.
pub fn each(check: impl Fn(&str)) {
    let mut below = dice();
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
