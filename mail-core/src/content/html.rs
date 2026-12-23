//! HTML as strangers write it, taken apart. Nothing else in Lens goes through HTML by itself, so
//! what a tag, a sign or an address is, is decided here and only here.
//!
//! Everything goes forward once. A mail can be made to have any of this look at the same text over
//! and over, and then a mail of a megabyte keeps the program busy for minutes. A test tries that.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use std::ops::Range;

use crate::message::decode_percent;

/// A part of HTML. Comments are left out.
pub(crate) enum Piece<'a> {
    Text(&'a str),
    /// One that was written as `&…;`, or one that would mean something if it were not a mistake.
    Sign(char),
    Tag(Tag<'a>),
}

pub(crate) struct Tag<'a> {
    /// In small letters.
    pub name: String,
    pub closing: bool,
    /// What follows the name, without the bracket at the end.
    rest: &'a str,
}

impl Tag<'_> {
    /// What the sender gave this attribute, with its signs read.
    pub fn attribute(&self, name: &str) -> Option<String> {
        let mut rest = self.rest;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
            if rest.is_empty() {
                return None;
            }
            // A name may even begin with the sign that ends all others.
            let is_end = |(at, c): (usize, char)| {
                (at > 0 && c == '=' || c == '/' || c.is_ascii_whitespace()).then_some(at)
            };
            let length = rest.char_indices().find_map(is_end).unwrap_or(rest.len());
            let found = &rest[..length];
            rest = rest[length..].trim_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
                (value, rest) = match quote {
                    Some(quote) => after[1..].split_once(quote).unwrap_or((&after[1..], "")),
                    None => after
                        .split_once(|c: char| c.is_ascii_whitespace())
                        .unwrap_or((after, "")),
                };
            }
            if found.eq_ignore_ascii_case(name) {
                return Some(decode(value));
            }
        }
    }
}

pub(crate) struct Pieces<'a> {
    html: &'a str,
    at: usize,
    /// Whether a `>` in quotes counts as a part of them. Not any more after a quote that never
    /// ends, or each tag from there on would look for the end of it again.
    has_quotes: bool,
}

pub(crate) fn pieces(html: &str) -> Pieces<'_> {
    Pieces {
        html,
        at: 0,
        has_quotes: true,
    }
}

impl<'a> Pieces<'a> {
    fn rest(&self) -> &'a str {
        &self.html[self.at..]
    }

    /// Goes to the end of a tag, whose quoted values may hold a `>`.
    fn end_tag(&mut self) -> &'a str {
        let tag = self.rest();
        let end = self.has_quotes.then(|| end_of_tag(tag)).flatten();
        self.has_quotes &= end.is_some();
        let end = end.or_else(|| tag.find('>')).unwrap_or(tag.len());
        self.at = (self.at + end + 1).min(self.html.len());
        &tag[..end]
    }

    /// Goes to where this element ends, whatever is in it. To be called after its first tag.
    pub fn leave(&mut self, name: &str) {
        let start = self.at;
        for (at, _) in self.rest().match_indices("</") {
            let found = self.html.as_bytes().get(start + at + 2..);
            let found = found.and_then(|found| found.get(..name.len()));
            if found.is_some_and(|found| found.eq_ignore_ascii_case(name.as_bytes())) {
                self.at = start + at + 2;
                self.end_tag();
                return;
            }
        }
        self.at = self.html.len();
    }
}

impl<'a> Iterator for Pieces<'a> {
    type Item = Piece<'a>;

    fn next(&mut self) -> Option<Piece<'a>> {
        loop {
            let rest = self.rest();
            let first = rest.chars().next()?;
            let after = &rest[first.len_utf8()..];
            match first {
                '&' => {
                    let (sign, length) = sign(after).unwrap_or(('&', 0));
                    self.at += 1 + length;
                    return Some(Piece::Sign(sign));
                }
                '<' if after.starts_with("!--") => {
                    let end = after.find("-->").map_or(rest.len(), |end| end + 4);
                    self.at += end;
                }
                '<' => {
                    let closing = after.starts_with('/');
                    let name = after.trim_start_matches('/');
                    let start = after.len() - name.len();
                    let length = name.bytes().take_while(u8::is_ascii_alphanumeric).count();
                    if length == 0 && !after.starts_with(['!', '?', '/']) {
                        // As in "a < b".
                        self.at += 1;
                        return Some(Piece::Sign('<'));
                    }
                    self.at += 1 + start + length;
                    return Some(Piece::Tag(Tag {
                        name: name[..length].to_ascii_lowercase(),
                        closing,
                        rest: self.end_tag(),
                    }));
                }
                _ => {
                    let end = rest.find(['<', '&']).unwrap_or(rest.len());
                    self.at += end;
                    return Some(Piece::Text(&rest[..end]));
                }
            }
        }
    }
}

/// Where the bracket at the end of a tag is, or nothing if a quote never ends.
fn end_of_tag(tag: &str) -> Option<usize> {
    let mut quote = None;
    let mut value = false;
    for (at, byte) in tag.bytes().enumerate() {
        match (quote, byte) {
            (None, b'>') => return Some(at),
            // Elsewhere a quote is a typing mistake, and must not swallow the message.
            (None, b'"' | b'\'') if value => quote = Some(byte),
            (Some(open), _) if open == byte => quote = None,
            _ => {}
        }
        value = byte == b'=' || (value && byte.is_ascii_whitespace());
    }
    None
}

/// Text with all its `&…;` read.
pub(crate) fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        let (sign, length) = sign(after).unwrap_or(('&', 0));
        out += before;
        out.push(sign);
        rest = &after[length..];
    }
    out + rest
}

/// What senders put between and inside words, and nobody sees. Without the one that joins emoji.
pub(crate) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{200b}' | '\u{200c}' | '\u{200e}' | '\u{200f}' | '\u{feff}'
    )
}

/// The sign that begins after a `&`, and how long its name is with the `;`.
fn sign(after: &str) -> Option<(char, usize)> {
    let end = after.bytes().take(12).position(|byte| byte == b';')?;
    Some((sign_named(&after[..end])?, end + 1))
}

fn sign_named(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        let sign = code.ok().and_then(char::from_u32)?;
        return Some(if sign == '\u{a0}' { ' ' } else { sign });
    }
    const SIGNS: &[(&str, char)] = &[
        ("amp", '&'),
        ("lt", '<'),
        ("gt", '>'),
        ("quot", '"'),
        ("apos", '\''),
        ("nbsp", ' '),
        ("ensp", ' '),
        ("emsp", ' '),
        ("thinsp", ' '),
        ("shy", '\u{ad}'),
        ("zwnj", '\u{ad}'),
        ("rsquo", '’'),
        ("lsquo", '‘'),
        ("rdquo", '”'),
        ("ldquo", '“'),
        ("bdquo", '„'),
        ("sbquo", '‚'),
        ("laquo", '«'),
        ("raquo", '»'),
        ("ndash", '–'),
        ("mdash", '—'),
        ("hellip", '…'),
        ("bull", '•'),
        ("middot", '·'),
        ("euro", '€'),
        ("pound", '£'),
        ("yen", '¥'),
        ("cent", '¢'),
        ("copy", '©'),
        ("reg", '®'),
        ("trade", '™'),
        ("deg", '°'),
        ("times", '×'),
        ("divide", '÷'),
        ("plusmn", '±'),
        ("frac12", '½'),
        ("frac14", '¼'),
        ("frac34", '¾'),
        ("sect", '§'),
        ("para", '¶'),
        ("iexcl", '¡'),
        ("iquest", '¿'),
        ("rarr", '→'),
        ("larr", '←'),
        ("uarr", '↑'),
        ("darr", '↓'),
        ("check", '✓'),
        ("szlig", 'ß'),
        ("aelig", 'æ'),
        ("AElig", 'Æ'),
        ("oslash", 'ø'),
        ("Oslash", 'Ø'),
        ("aring", 'å'),
        ("Aring", 'Å'),
        ("ccedil", 'ç'),
        ("Ccedil", 'Ç'),
        ("ntilde", 'ñ'),
        ("Ntilde", 'Ñ'),
        ("atilde", 'ã'),
        ("Atilde", 'Ã'),
        ("otilde", 'õ'),
        ("Otilde", 'Õ'),
        ("yuml", 'ÿ'),
        ("scaron", 'š'),
        ("Scaron", 'Š'),
        ("eth", 'ð'),
        ("thorn", 'þ'),
    ];
    if let Some((_, sign)) = SIGNS.iter().find(|(known, _)| *known == name) {
        return Some(*sign);
    }
    // The vowels with one of four accents.
    let place = "aeiouyAEIOUY".find(name.chars().next()?)?;
    let signs = match &name[1..] {
        "acute" => "áéíóúýÁÉÍÓÚÝ",
        "grave" => "àèìòùỳÀÈÌÒÙỲ",
        "circ" => "âêîôûŷÂÊÎÔÛŶ",
        "uml" => "äëïöüÿÄËÏÖÜŸ",
        _ => return None,
    };
    signs.chars().nth(place)
}

/// Where HTML refers to pictures in the same message (`cid:`), with the name it uses for each. In
/// order, and none inside another.
pub fn places_of_pictures(html: &str) -> Vec<(Range<usize>, String)> {
    // The same length, so places in one are places in the other.
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(Range<usize>, String)> = vec![];
    for (start, scheme) in lower.match_indices("cid:") {
        // A name can hold what looks like the next one, as in `cid:(cid:x`.
        if found.last().is_some_and(|(last, _)| last.end > start) {
            continue;
        }
        let before = lower[..start].trim_end();
        if !before.ends_with(['"', '\'', '(', '=']) && quote_before(before).is_none() {
            continue;
        }
        let rest = &lower[start..];
        let is_end = |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ')' | '<' | '>');
        // If nothing ends this one, nothing ends those after it.
        let Some(end) = rest.find(is_end) else { break };
        let end = WRITTEN_QUOTES
            .iter()
            .filter_map(|quote| rest[..end].find(quote))
            .min()
            .unwrap_or(end);
        let name = html[start + scheme.len()..start + end].replace("&amp;", "&");
        found.push((start..start + end, decode_percent(&name)));
    }
    found
}

const WRITTEN_QUOTES: [&str; 3] = ["&quot;", "&#39;", "&#34;"];

fn quote_before(text: &str) -> Option<&'static str> {
    let mut quotes = ["\"", "'"].into_iter().chain(WRITTEN_QUOTES);
    quotes.find(|quote| text.ends_with(quote))
}

/// Where HTML refers to an image on the web, with the address of the image. In order, and none
/// inside another.
pub fn web_images(html: &str) -> Vec<(Range<usize>, String)> {
    // The same length, so places in one are places in the other.
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(Range<usize>, String)> = vec![];
    // Which quotes, or none, are known to have no end from here on.
    let mut endless: Vec<Option<&str>> = vec![];
    for (slashes, _) in lower.match_indices("//") {
        let start = ["https:", "http:"]
            .iter()
            .find(|scheme| lower[..slashes].ends_with(**scheme))
            .map_or(slashes, |scheme| slashes - scheme.len());
        if found.last().is_some_and(|(last, _)| last.end > start) {
            continue;
        }
        let before = lower[..start].trim_end();
        let quote = quote_before(before);
        let before = before[..before.len() - quote.map_or(0, str::len)].trim_end();
        let is_image = before.ends_with("url(")
            || before.strip_suffix('=').is_some_and(|before| {
                let before = before.trim_end();
                ["src", "background", "poster"].iter().any(|name| {
                    before
                        .strip_suffix(name)
                        .is_some_and(|before| before.ends_with([' ', '\n', '\t', '\r', '"', '\'']))
                })
            });
        if !is_image || endless.contains(&quote) {
            continue;
        }
        let rest = &lower[start..];
        let length = match quote {
            Some(quote) => rest.find(quote),
            None => rest.find(|c: char| c.is_whitespace() || matches!(c, '>' | ')' | '"' | '\'')),
        };
        let Some(length) = length else {
            endless.push(quote);
            continue;
        };
        let address = html[start..start + length].replace("&amp;", "&");
        let mut whole = String::with_capacity(address.len() + 6);
        if start == slashes {
            whole += "https:";
        }
        for c in address.trim().chars().filter(|c| !c.is_control()) {
            match c {
                ' ' => whole += "%20",
                c => whole.push(c),
            }
        }
        found.push((start..start + length, whole));
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            let mut pieces = pieces(text);
            while let Some(piece) = pieces.next() {
                if let Piece::Tag(tag) = piece {
                    tag.attribute("href");
                    pieces.leave("style");
                }
            }
            decode(text);
            for places in [places_of_pictures(text), web_images(text)] {
                let mut end = 0;
                for (range, _) in places {
                    assert!(end <= range.start, "one place is inside another");
                    assert!(text.get(range.clone()).is_some());
                    end = range.end;
                }
            }
        });
    }

    #[test]
    fn a_long_mail_takes_no_longer_than_it_should() {
        crate::hostile::long(|text| {
            for piece in pieces(text) {
                if let Piece::Tag(tag) = piece {
                    tag.attribute("href");
                }
            }
            decode(text);
            places_of_pictures(text);
            web_images(text);
        });
    }

    #[test]
    fn attributes_have_whole_names() {
        let read = |html: &str, name: &str| {
            let tag = pieces(html).find_map(|piece| match piece {
                Piece::Tag(tag) => Some(tag),
                _ => None,
            });
            tag.unwrap().attribute(name)
        };
        let html =
            "<a data-href=no title='href=no > x' HREF = \"a?b&amp;c=&quot;\" disabled x=/y/>";
        assert_eq!(read(html, "href").unwrap(), "a?b&c=\"");
        assert_eq!(read(html, "x").unwrap(), "/y/");
        assert_eq!(read(html, "disabled").unwrap(), "");
        assert_eq!(read(html, "title").unwrap(), "href=no > x");
        assert_eq!(read(html, "data"), None);
        assert_eq!(read("<img/src=x>", "src").unwrap(), "x");
        assert_eq!(read("<a href=\"x>y", "href").unwrap(), "x");
    }

    #[test]
    fn signs() {
        assert_eq!(
            decode("&lt;b&gt; &#233;&#xE9;&eacute;&nbsp;&nope; &; &"),
            "<b> ééé &nope; &; &"
        );
    }

    #[test]
    fn pictures_in_the_message() {
        let names = |html: &str| -> Vec<String> {
            let places = places_of_pictures(html).into_iter();
            places
                .map(|(place, name)| {
                    assert!(html[place].to_lowercase().starts_with("cid:"));
                    name
                })
                .collect()
        };
        assert_eq!(
            names(
                r#"é<IMG SRC="CID:Logo@x.example"><img src = 'cid:a%20b&amp;c'><img src=cid:d>
                <td style="background:url(cid:e)"><p style="background:url(&quot;cid:f&quot;)">"#
            ),
            ["Logo@x.example", "a b&c", "d", "e", "f"]
        );
        assert!(names("acid: rain, cid:1 <a title=\"placid:x\">").is_empty());
    }
}
