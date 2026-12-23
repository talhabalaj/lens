//! Writing mail: what an answer starts with, and how it becomes a message that other programs
//! understand. Everything is plain text, so nothing of what a stranger wrote is ever more than that.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use base64::{Engine as _, prelude::BASE64_STANDARD};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};

use crate::{
    Error, File, Person, Recipients, Result,
    files::safe_name,
    message::parse_people,
    search::{after_element, after_tag},
};

/// What Gmail takes in one mail, before the files grow by a third on the way.
pub const MOST_BYTES: u64 = 25_000_000;
/// Gmail's own limit for one mail.
const MOST_PEOPLE: usize = 500;
/// More of a message than this is not worth quoting.
const MOST_QUOTED: usize = 200_000;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    New,
    Reply,
    Forward,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Reply => "reply",
            Self::Forward => "forward",
        }
    }

    pub(crate) fn named(name: &str) -> Self {
        match name {
            "reply" => Self::Reply,
            "forward" => Self::Forward,
            _ => Self::New,
        }
    }
}

/// A mail that is being written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// `None` until there is something to keep.
    pub id: Option<i64>,
    pub kind: Kind,
    /// The conversation it belongs to.
    pub thread_id: Option<String>,
    /// The message it answers or forwards.
    pub answers: Option<String>,
    /// The address to send from. `None` for the usual one.
    pub from: Option<String>,
    /// These three as they were typed.
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub files: Vec<DraftFile>,
    /// Why it was not sent.
    pub failure: Option<String>,
    /// When it was last changed, in milliseconds since 1970.
    pub edited: i64,
    /// Nobody knows yet whether the sender wants answers at another address.
    pub unsure_where: bool,
    /// Which change of it this is, to notice one that was made elsewhere.
    pub(crate) seq: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftFile {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub bytes: u64,
    /// Where it is at Gmail: the message and the part of it. Otherwise it is on this Mac.
    pub(crate) source: Option<(String, String)>,
}

/// An address that mail can be sent from, as set up in Gmail.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sender {
    pub address: String,
    pub name: String,
    /// As text.
    pub signature: String,
    pub usual: bool,
}

/// What ties an answer to its message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Headers {
    pub id: String,
    pub references: String,
    pub reply_to: String,
}

/// The message that is answered or forwarded.
#[derive(Clone, Debug, Default)]
pub struct Original {
    pub id: String,
    pub thread_id: String,
    pub from: Person,
    pub recipients: Recipients,
    pub date: i64,
    pub subject: String,
    pub html: Option<String>,
    pub text: Option<String>,
    pub files: Vec<File>,
    /// `None` for mail that was downloaded before Lens asked for them.
    pub headers: Option<Headers>,
}

/// The same mailbox behind different spellings: Gmail ignores dots, and what follows a plus.
fn canonical(address: &str) -> String {
    let address = address.trim().to_lowercase();
    let Some((local, domain)) = address.rsplit_once('@') else {
        return address;
    };
    let local = local.split('+').next().unwrap_or(local);
    match domain {
        "gmail.com" | "googlemail.com" => format!("{}@gmail.com", local.replace('.', "")),
        _ => format!("{local}@{domain}"),
    }
}

pub fn is_same_address(one: &str, other: &str) -> bool {
    canonical(one) == canonical(other)
}

/// As it can be typed, and read back.
pub fn write_person(person: &Person) -> String {
    let name = one_line(&person.name);
    if name.is_empty() || name == person.address {
        return person.address.clone();
    }
    let plain = |c: char| c.is_alphanumeric() || " '-_&!".contains(c) || !c.is_ascii();
    match name.chars().all(plain) {
        true => format!("{name} <{}>", person.address),
        false => {
            let name = name.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{name}\" <{}>", person.address)
        }
    }
}

fn write_people(people: &[Person]) -> String {
    let people: Vec<_> = people.iter().map(write_person).collect();
    people.join(", ")
}

/// Everything that could end a line, or turn the text around, becomes a space.
fn one_line(text: &str) -> String {
    let text = text.replace(|c: char| c.is_control() || is_separator(c), " ");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_separator(c: char) -> bool {
    matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// The people in what was typed, or what is wrong with it.
pub fn read_people(typed: &str) -> std::result::Result<Vec<Person>, String> {
    let mut found: Vec<Person> = vec![];
    // Other programs put semicolons or lines between addresses.
    for person in parse_people(&one_line(&typed.replace(['\n', ';'], ","))) {
        let address = plain_address(&person.address)
            .ok_or_else(|| format!("“{}” is not an email address", person.address))?;
        let name = match person.name == person.address {
            true => address.clone(),
            false => person.name,
        };
        if !found
            .iter()
            .any(|it| it.address.eq_ignore_ascii_case(&address))
        {
            found.push(Person { name, address });
        }
    }
    Ok(found)
}

/// An address with nothing in it that means something in a header.
fn plain_address(typed: &str) -> Option<String> {
    let (local, domain) = typed.trim().rsplit_once('@')?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    if local.is_empty() || !local.chars().all(is_plain) || local.len() > 64 {
        return None;
    }
    // Names of servers in other scripts travel as `xn--`.
    let Ok(url::Host::Domain(host)) = url::Host::parse(domain) else {
        return None;
    };
    let is_host = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
    let fits = host.len() < 250 && host.contains('.') && !host.starts_with('.');
    let fits = fits && !host.ends_with('.') && !host.contains("..") && host.chars().all(is_host);
    fits.then(|| format!("{local}@{host}"))
}

// What a mail starts with

fn subject_with(prefix: &str, known: &[&str], subject: &str) -> String {
    let subject = match subject {
        "(no subject)" => "",
        subject => subject.trim(),
    };
    let lower = subject.to_lowercase();
    match known.iter().any(|known| lower.starts_with(known)) {
        true => subject.into(),
        false => format!("{prefix} {subject}").trim_end().into(),
    }
}

fn signature(senders: &[Sender], from: Option<&str>) -> String {
    let sender = match from {
        Some(from) => senders.iter().find(|it| is_same_address(&it.address, from)),
        None => senders.iter().find(|it| it.usual),
    };
    match sender.map(|sender| sender.signature.trim()) {
        None | Some("") => String::new(),
        Some(signature) => format!("\n\n-- \n{signature}"),
    }
}

/// Has a mail sent from another of the user's addresses, with the signature that belongs to it.
pub fn send_from(draft: &mut Draft, senders: &[Sender], address: &str) {
    let before = signature(senders, draft.from.as_deref());
    let usual = senders.iter().any(|it| it.usual && it.address == address);
    draft.from = (!usual).then(|| address.to_owned());
    let after = signature(senders, draft.from.as_deref());
    let quoted = ["\n\nOn ", "\n\n---------- "];
    if before.is_empty() {
        let end = quoted.iter().filter_map(|it| draft.body.find(it)).min();
        draft
            .body
            .insert_str(end.unwrap_or(draft.body.len()), &after);
    } else if let Some(at) = draft.body.find(&before)
        // Unless the user has changed it.
        && matches!(draft.body[at + before.len()..].chars().next(), None | Some('\n'))
    {
        draft.body.replace_range(at..at + before.len(), &after);
    }
}

pub fn new_mail(senders: &[Sender]) -> Draft {
    Draft {
        body: signature(senders, None),
        ..Draft::default()
    }
}

/// `me` is the address of the mailbox.
pub fn reply(original: &Original, me: &str, senders: &[Sender], all: bool) -> Draft {
    let is_me = |address: &str| {
        is_same_address(address, me)
            || senders
                .iter()
                .any(|sender| is_same_address(&sender.address, address))
    };
    let Recipients { to, cc } = &original.recipients;
    let reply_to = original.headers.as_ref().map(|it| it.reply_to.as_str());
    let mut elsewhere = parse_people(reply_to.unwrap_or_default());
    elsewhere.retain(|person| plain_address(&person.address).is_some());
    let mine = is_me(&original.from.address);
    let mut first = if mine {
        // One more word to the same people.
        to.clone()
    } else if elsewhere.iter().any(|person| !is_me(&person.address)) {
        elsewhere
    } else {
        vec![original.from.clone()]
    };
    let mut copies = vec![];
    if all {
        if !mine {
            first.extend(to.iter().cloned());
        }
        copies.clone_from(cc);
    }
    let mut seen: Vec<String> = vec![];
    let mut others = |people: Vec<Person>| -> Vec<Person> {
        let new = people.into_iter().filter(|person| {
            let address = canonical(&person.address);
            let new = !address.is_empty() && !is_me(&person.address) && !seen.contains(&address);
            seen.extend(new.then_some(address));
            new
        });
        new.collect()
    };
    let (mut to, cc) = (others(first), others(copies));
    if to.is_empty() && cc.is_empty() {
        // A note to oneself.
        to.push(original.from.clone());
    }
    // From the address that the message came to, if that is one of the user's others.
    let came_to = original.recipients.to.iter().chain(&original.recipients.cc);
    let from = came_to
        .chain(mine.then_some(&original.from))
        .find_map(|person| {
            let same = |it: &&Sender| it.address.eq_ignore_ascii_case(&person.address);
            senders.iter().find(same)
        })
        .filter(|sender| !sender.usual)
        .map(|sender| sender.address.clone());
    let when = time(original.date, "%-d %B %Y at %H:%M");
    let quoted: String = quoted_text(original, false)
        .lines()
        .map(|line| match line.starts_with('>') || line.is_empty() {
            true => format!(">{line}\n"),
            false => format!("> {line}\n"),
        })
        .collect();
    Draft {
        kind: Kind::Reply,
        thread_id: Some(original.thread_id.clone()),
        answers: Some(original.id.clone()),
        to: write_people(&to),
        cc: write_people(&cc),
        subject: subject_with("Re:", &["re:"], &original.subject),
        body: format!(
            "{}\n\nOn {when}, {} wrote:\n{quoted}",
            signature(senders, from.as_deref()),
            write_person(&original.from),
        ),
        from,
        unsure_where: original.headers.is_none() && !mine,
        ..Draft::default()
    }
}

/// Takes the files along, and the pictures too, because the text cannot show them.
pub fn forward(original: &Original, senders: &[Sender]) -> Draft {
    let mut about = format!(
        "From: {}\nDate: {}\nSubject: {}\n",
        write_person(&original.from),
        time(original.date, "%-d %B %Y at %H:%M"),
        one_line(&original.subject),
    );
    let Recipients { to, cc } = &original.recipients;
    for (name, people) in [("To", to), ("Cc", cc)] {
        if !people.is_empty() {
            about += &format!("{name}: {}\n", write_people(people));
        }
    }
    let files = original.files.iter().map(|file| DraftFile {
        id: 0,
        name: file.name.clone(),
        kind: file.kind.clone(),
        bytes: file.bytes,
        source: Some((original.id.clone(), file.part.clone())),
    });
    Draft {
        kind: Kind::Forward,
        thread_id: Some(original.thread_id.clone()),
        answers: Some(original.id.clone()),
        subject: subject_with("Fwd:", &["fwd:", "fw:"], &original.subject),
        body: format!(
            "{}\n\n---------- Forwarded message ---------\n{about}\n{}",
            signature(senders, None),
            quoted_text(original, true)
        ),
        files: files.collect(),
        ..Draft::default()
    }
}

/// What a `mailto:` address asks for. It only fills in a new mail: nothing is attached or sent,
/// and whoever else gets a copy is there to be seen.
pub fn from_mailto(address: &str, senders: &[Sender]) -> Option<Draft> {
    // Longer than anyone means.
    let address = beginning(address, 200_000);
    let (scheme, rest) = address.trim().split_once(':')?;
    if !scheme.eq_ignore_ascii_case("mailto") {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or(rest);
    let (to, fields) = rest.split_once('?').unwrap_or((rest, ""));
    let mut draft = new_mail(senders);
    let add = |list: &mut String, text: &str| {
        let text = one_line(text);
        if !text.is_empty() {
            *list += if list.is_empty() { "" } else { ", " };
            *list += &text;
        }
    };
    // A plus is a plus here, unlike in web addresses.
    let decode = crate::message::decode_percent;
    add(&mut draft.to, &decode(to));
    let mut body = String::new();
    for field in fields.replace("&amp;", "&").split('&') {
        let (name, value) = field.split_once('=').unwrap_or((field, ""));
        let value = decode(value);
        match decode(name).to_ascii_lowercase().as_str() {
            "to" => add(&mut draft.to, &value),
            "cc" => add(&mut draft.cc, &value),
            "bcc" => add(&mut draft.bcc, &value),
            "subject" => draft.subject = one_line(&value),
            "body" => body = clean(&value),
            // Such as `attach`, which would take a file from this Mac.
            _ => {}
        }
    }
    draft.body.insert_str(0, &body);
    Some(draft)
}

/// At most this many bytes of it, without cutting a letter in half.
pub fn beginning(text: &str, most: usize) -> &str {
    text.get(..text.floor_char_boundary(most)).unwrap_or(text)
}

pub(crate) fn time(milliseconds: i64, format: &str) -> String {
    let at = Timestamp::from_millisecond(milliseconds).unwrap_or_default();
    at.to_zoned_datetime(TimeZone::system())
        .strftime(format)
        .to_string()
}

pub(crate) fn quoted_text(original: &Original, links: bool) -> String {
    let text = original.text.as_deref().map(clean);
    let text = match (text.filter(|text| !text.trim().is_empty()), &original.html) {
        (Some(text), _) => text,
        (None, Some(html)) => readable(html, links),
        (None, None) => String::new(),
    };
    let kept = beginning(&text, MOST_QUOTED);
    let cut = if kept.len() < text.len() {
        "\n[…]"
    } else {
        ""
    };
    format!("{}{cut}\n", kept.trim())
}

/// Lines end in one way, and nothing is there that cannot be seen but changes what is.
pub(crate) fn clean(text: &str) -> String {
    let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
    text.retain(|c| matches!(c, '\n' | '\t') || !c.is_control() && !is_separator(c));
    text
}

/// HTML as text, with its lines and lists. With `links`, also where they lead.
pub(crate) fn readable(html: &str, links: bool) -> String {
    let mut out = Lines::default();
    let mut rest = html;
    let mut link: Option<(String, usize)> = None;
    let mut exact = 0usize;
    while !rest.is_empty() && out.text.len() < MOST_QUOTED * 2 {
        let at = rest.find(['<', '&']).unwrap_or(rest.len());
        out.words(&rest[..at], exact > 0);
        rest = &rest[at..];
        if let Some(entity) = rest.strip_prefix('&') {
            let end = entity.bytes().take(12).position(|byte| byte == b';');
            match end.and_then(|end| Some((entity_text(&entity[..end])?, end))) {
                Some((sign, end)) => {
                    out.sign(sign);
                    rest = &entity[end + 1..];
                }
                None => {
                    out.sign('&');
                    rest = entity;
                }
            }
            continue;
        }
        let Some(tag) = rest.strip_prefix('<') else {
            break;
        };
        if let Some(comment) = tag.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let closing = tag.starts_with('/');
        let name = tag.trim_start_matches('/');
        let length = name.bytes().take_while(u8::is_ascii_alphanumeric).count();
        let name = name[..length].to_ascii_lowercase();
        if name.is_empty() && !tag.starts_with(['!', '?', '/']) {
            out.sign('<');
            rest = tag;
            continue;
        }
        rest = after_tag(tag);
        let whole = &tag[..tag.len() - rest.len()];
        match name.as_str() {
            "style" | "script" | "title" | "head" if !closing => {
                rest = after_element(rest, &name);
            }
            "br" => out.end_line(),
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" => out.paragraph(),
            "pre" => {
                out.paragraph();
                exact = if closing {
                    exact.saturating_sub(1)
                } else {
                    exact + 1
                };
            }
            "div" | "tr" | "table" | "section" | "article" | "header" | "footer" | "hr" => {
                out.new_line();
            }
            "li" if !closing => {
                out.new_line();
                out.words("- ", false);
            }
            "td" | "th" => out.words(" ", false),
            "blockquote" => {
                out.paragraph();
                out.depth = match closing {
                    true => out.depth.saturating_sub(1),
                    // As deep as anyone wants to read.
                    false => (out.depth + 1).min(9),
                };
            }
            "a" if links && !closing => {
                let address = attribute(whole, "href").filter(|it| it.starts_with("http"));
                link = address.map(|address| (address, out.text.len()));
            }
            "a" => {
                if let Some((address, from)) = link.take()
                    && let Some(shown) = out.text.get(from..)
                    && !shown.trim().is_empty()
                    && !shown.contains(address.trim_end_matches('/'))
                {
                    out.words(&format!(" ({address})"), false);
                }
            }
            _ => {}
        }
    }
    clean(out.text.trim())
}

/// Puts text together the way a browser breaks it into lines.
#[derive(Default)]
struct Lines {
    text: String,
    depth: usize,
    /// A space that only counts if something follows it on the line.
    space: bool,
}

impl Lines {
    fn is_at_start(&self) -> bool {
        self.text.is_empty() || self.text.ends_with('\n')
    }

    fn begin(&mut self) {
        if self.is_at_start() && self.depth > 0 {
            self.text += &">".repeat(self.depth);
            self.text.push(' ');
        }
    }

    fn sign(&mut self, sign: char) {
        if sign == ' ' {
            self.space = true;
        } else {
            self.words(sign.encode_utf8(&mut [0; 4]), true);
        }
    }

    fn words(&mut self, words: &str, exact: bool) {
        for c in words.chars() {
            if exact && c == '\n' {
                self.end_line();
            } else if c.is_ascii_whitespace() && !exact {
                self.space = true;
            } else {
                // Invisible signs that senders put between and inside words.
                if matches!(
                    c,
                    '\u{ad}' | '\u{34f}' | '\u{200b}'..='\u{200c}' | '\u{feff}'
                ) {
                    continue;
                }
                if self.is_at_start() {
                    self.begin();
                } else if self.space {
                    self.text.push(' ');
                }
                self.space = false;
                self.text.push(c);
            }
        }
    }

    fn end_line(&mut self) {
        self.space = false;
        // Not a third empty line.
        if !self.text.ends_with("\n\n\n") {
            self.begin();
            self.text.truncate(self.text.trim_end_matches(' ').len());
            self.text.push('\n');
        }
    }

    fn new_line(&mut self) {
        self.space = false;
        if !self.is_at_start() {
            self.text.push('\n');
        }
    }

    fn paragraph(&mut self) {
        self.new_line();
        if !self.text.is_empty() && !self.text.ends_with("\n\n") {
            self.text.push('\n');
        }
    }
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let at = lower.find(&format!("{name}="))? + name.len() + 1;
    let rest = &tag[at..];
    let value = match rest.chars().next()? {
        quote @ ('"' | '\'') => rest[1..].split(quote).next()?,
        _ => rest.split([' ', '>', '\n', '\t']).next()?,
    };
    Some(one_line(&value.replace("&amp;", "&")))
}

fn entity_text(name: &str) -> Option<char> {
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

/// Whether HTML has more to it than lines of text, leaving out what it quotes.
pub(crate) fn has_formatting(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let end = ["gmail_quote", "<blockquote"];
    let end = end.iter().filter_map(|it| lower.find(it)).min();
    let own = &lower[..end.unwrap_or(lower.len())];
    let formats = [
        "b", "strong", "i", "em", "u", "s", "a", "img", "ul", "ol", "table", "h1", "h2", "h3",
        "font", "pre", "code",
    ];
    own.split('<').skip(1).any(|tag| {
        let length = tag.bytes().take_while(u8::is_ascii_alphanumeric).count();
        formats.contains(&&tag[..length]) || tag.contains("style=")
    })
}

// The message

/// What is needed beside the draft itself.
#[derive(Default)]
pub(crate) struct Envelope {
    pub sender: Option<Person>,
    /// Without the brackets.
    pub message_id: String,
    pub in_reply_to: String,
    pub references: String,
}

/// Says why a mail cannot go out like this.
pub(crate) fn check(draft: &Draft) -> Result<()> {
    let mut count = 0;
    for list in [&draft.to, &draft.cc, &draft.bcc] {
        count += read_people(list).map_err(Error::Other)?.len();
    }
    match count {
        0 => return Err(Error::Other("Add someone to send this to".into())),
        MOST_PEOPLE.. => {
            return Err(Error::Other(format!(
                "Gmail sends to at most {MOST_PEOPLE} people at once"
            )));
        }
        _ => {}
    }
    if draft.files.iter().map(|file| file.bytes).sum::<u64>() > MOST_BYTES {
        return Err(Error::Other(TOO_LARGE.into()));
    }
    Ok(())
}

pub const TOO_LARGE: &str = "Gmail takes at most 25 MB of files in one mail";

/// The whole message, ready to be sent. Leaves out what is not an address yet, for a draft.
pub(crate) fn build(draft: &Draft, envelope: &Envelope, files: &[(DraftFile, Vec<u8>)]) -> Vec<u8> {
    let mut head = String::new();
    if let Some(sender) = &envelope.sender {
        head += &people_header("From", std::slice::from_ref(sender));
    }
    for (name, typed) in [("To", &draft.to), ("Cc", &draft.cc), ("Bcc", &draft.bcc)] {
        let people = parse_people(&one_line(&typed.replace(['\n', ';'], ",")));
        let people = people.into_iter().filter_map(|person| {
            let address = plain_address(&person.address)?;
            Some(Person { address, ..person })
        });
        head += &people_header(name, &people.collect::<Vec<_>>());
    }
    head += &format!(
        "Subject: {}\r\n",
        encode_words(&one_line(&draft.subject), 9)
    );
    head += &format!("Message-ID: <{}>\r\n", envelope.message_id);
    let ids = message_ids(&envelope.in_reply_to);
    if let Some(id) = ids.first() {
        head += &format!("In-Reply-To: {id}\r\n");
        let mut all = message_ids(&envelope.references);
        all.retain(|other| other != id);
        all.push(id.clone());
        // The first one names the conversation, and the last ones the place in it.
        if all.len() > 20 {
            all.drain(1..all.len() - 19);
        }
        head += &format!("References: {}\r\n", all.join("\r\n "));
    }
    head += "MIME-Version: 1.0\r\n";
    let text = format!(
        "Content-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: quoted-printable\r\n\r\n{}\r\n",
        quoted_printable(&clean(&draft.body))
    );
    if files.is_empty() {
        return (head + &text).into_bytes();
    }
    // Neither way of writing the parts can produce `=_`.
    let border = format!("=_{}", random());
    let mut message = head.into_bytes();
    message.extend(
        format!("Content-Type: multipart/mixed; boundary=\"{border}\"\r\n\r\n--{border}\r\n{text}")
            .into_bytes(),
    );
    for (file, bytes) in files {
        let (name, param) = file_names(&safe_name(&file.name));
        message.extend(
            format!(
                "--{border}\r\nContent-Type: {};\r\n name={name}\r\n\
                 Content-Disposition: attachment;\r\n {param}\r\n\
                 Content-Transfer-Encoding: base64\r\n\r\n",
                file_kind(&file.kind, &file.name)
            )
            .into_bytes(),
        );
        for line in bytes.chunks(57) {
            message.extend(BASE64_STANDARD.encode(line).into_bytes());
            message.extend(b"\r\n");
        }
    }
    message.extend(format!("--{border}--\r\n").into_bytes());
    message
}

pub(crate) fn random() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system has random numbers");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Only what looks like the id of a message, with its brackets.
pub(crate) fn message_ids(header: &str) -> Vec<String> {
    let mut found = vec![];
    let mut rest = header;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find(['>', '<']) else {
            break;
        };
        let id = &rest[..end];
        let is_id = !id.is_empty() && id.len() < 900 && id.bytes().all(|b| b.is_ascii_graphic());
        if rest[end..].starts_with('>') && is_id {
            found.push(format!("<{id}>"));
        }
        rest = &rest[end..];
    }
    found
}

fn people_header(name: &str, people: &[Person]) -> String {
    if people.is_empty() {
        return String::new();
    }
    let write = |person: &Person| {
        let shown = one_line(&person.name);
        if shown.is_empty() || shown == person.address {
            return person.address.clone();
        }
        let is_word = |c: char| c.is_ascii_alphanumeric() || " !#$%&'*+-/=?^_`{|}~".contains(c);
        let simple = shown.is_ascii() && shown.len() < 60 && !shown.contains("=?");
        let shown = if !simple {
            encode_words(&shown, 1)
        } else if shown.chars().all(is_word) {
            shown
        } else {
            format!("\"{}\"", shown.replace('\\', "\\\\").replace('"', "\\\""))
        };
        format!("{shown}\r\n <{}>", person.address)
    };
    let people: Vec<_> = people.iter().map(write).collect();
    format!("{name}: {}\r\n", people.join(",\r\n "))
}

/// Text for a header in the form of RFC 2047, on lines that begin after `used` letters.
fn encode_words(text: &str, used: usize) -> String {
    if text.is_ascii() && text.len() + used < 76 && !text.contains("=?") {
        return text.into();
    }
    let mut words: Vec<String> = vec![String::new()];
    for c in text.chars() {
        // 45 bytes are 60 letters, and the marks around them make 72.
        let room = if words.len() == 1 { 42 } else { 45 };
        if words
            .last()
            .is_some_and(|word| word.len() + c.len_utf8() > room)
        {
            words.push(String::new());
        }
        words.last_mut().expect("there is one").push(c);
    }
    let words = words
        .iter()
        .map(|word| format!("=?utf-8?B?{}?=", BASE64_STANDARD.encode(word)));
    words.collect::<Vec<_>>().join("\r\n ")
}

/// A file's name for older programs, and as RFC 2231 has it.
fn file_names(name: &str) -> (String, String) {
    let plain = |c: char| c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ';
    if name.chars().all(plain) && !name.contains("=?") {
        return (format!("\"{name}\""), format!("filename=\"{name}\""));
    }
    let code: String = name
        .bytes()
        .map(
            |byte| match byte.is_ascii_alphanumeric() || b"-._".contains(&byte) {
                true => char::from(byte).to_string(),
                false => format!("%{byte:02X}"),
            },
        )
        .collect();
    (
        format!("\"{}\"", encode_words(name, 60)),
        format!("filename*=UTF-8''{code}"),
    )
}

/// The kind that is given, or else what the ending of the name says.
pub(crate) fn file_kind(given: &str, name: &str) -> String {
    let is_token = |c: char| c.is_ascii_alphanumeric() || "-+._".contains(c);
    let is_kind = |kind: &str| {
        let parts = kind.split_once('/');
        parts.is_some_and(|(one, two)| {
            let fits = |part: &str| !part.is_empty() && part.chars().all(is_token);
            // These may not be written the way that files are.
            fits(one) && fits(two) && !matches!(one, "message" | "multipart")
        })
    };
    let given = given.to_ascii_lowercase();
    if is_kind(&given) {
        return given;
    }
    let ending = name
        .rsplit_once('.')
        .map(|(_, ending)| ending.to_ascii_lowercase());
    match ending.unwrap_or_default().as_str() {
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "txt" | "log" | "md" => "text/plain",
        "csv" => "text/csv",
        "ics" => "text/calendar",
        "zip" => "application/zip",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
    .into()
}

/// Keeps every line short without changing where the text breaks.
fn quoted_printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 5 / 4);
    for (ix, line) in text.split('\n').enumerate() {
        if ix > 0 {
            out += "\r\n";
        }
        let bytes = line.as_bytes();
        let mut length = 0;
        for (at, &byte) in bytes.iter().enumerate() {
            let last = at + 1 == bytes.len();
            let plain =
                matches!(byte, b'!'..=b'<' | b'>'..=b'~') || matches!(byte, b' ' | b'\t') && !last;
            // Some servers change a line that is a dot, or starts with "From".
            let plain = plain && !(length == 0 && matches!(byte, b'.' | b'F'));
            let piece = if plain { 1 } else { 3 };
            if length + piece > 75 {
                out += "=\r\n";
                length = 0;
            }
            match plain {
                true => out.push(byte.into()),
                false => out += &format!("={byte:02X}"),
            }
            length += piece;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            readable(text, true);
            has_formatting(text);
            message_ids(text);
            from_mailto(&format!("mailto:{text}"), &[]);
            let _ = read_people(text);
            quoted_printable(text);
            file_names(text);
            file_kind(text, text);
            subject_with("Re: ", &["re:"], text);
            let headers = encode_words(text, 9);
            assert!(headers.is_ascii(), "{headers}");
        });
    }

    fn person(text: &str) -> Person {
        parse_people(text).remove(0)
    }

    fn original(from: &str, to: &str, cc: &str, reply_to: &str) -> Original {
        Original {
            id: "m1".into(),
            thread_id: "t1".into(),
            from: person(from),
            recipients: Recipients {
                to: parse_people(to),
                cc: parse_people(cc),
            },
            subject: "Plan".into(),
            text: Some("One\r\n> old\r\n\r\nTwo".into()),
            headers: Some(Headers {
                reply_to: reply_to.into(),
                ..Headers::default()
            }),
            ..Original::default()
        }
    }

    const ME: &str = "me.too@gmail.com";

    fn to_and_cc(original: &Original, all: bool) -> (String, String) {
        let senders = [
            Sender {
                address: ME.into(),
                usual: true,
                ..Sender::default()
            },
            Sender {
                address: "me@work.example".into(),
                ..Sender::default()
            },
        ];
        let draft = reply(original, ME, &senders, all);
        (draft.to, draft.cc)
    }

    #[test]
    fn who_gets_an_answer() {
        let mail = original(
            "Bo <bo@x.example>",
            "me <MeToo+list@googlemail.com>, Cy <cy@x.example>, me@work.example",
            "Di <di@x.example>, BO@x.example",
            "",
        );
        assert_eq!(
            to_and_cc(&mail, false),
            ("Bo <bo@x.example>".into(), String::new())
        );
        assert_eq!(
            to_and_cc(&mail, true),
            (
                "Bo <bo@x.example>, Cy <cy@x.example>".into(),
                "Di <di@x.example>".into()
            )
        );
        // The sender wants answers elsewhere, but never at the user's own address.
        let mail = original(
            "Bo <bo@x.example>",
            ME,
            "",
            "\"List, The\" <list@x.example>",
        );
        assert_eq!(to_and_cc(&mail, false).0, "\"List, The\" <list@x.example>");
        let mail = original("Form <form@x.example>", ME, "", ME);
        assert_eq!(to_and_cc(&mail, false).0, "Form <form@x.example>");
        // One more word after the user's own message goes to the others.
        let mail = original(ME, "Bo <bo@x.example>", "Cy <cy@x.example>", "");
        assert_eq!(
            to_and_cc(&mail, false),
            ("Bo <bo@x.example>".into(), String::new())
        );
        assert_eq!(to_and_cc(&mail, true).1, "Cy <cy@x.example>");
        // Unless there are none.
        assert_eq!(to_and_cc(&original(ME, ME, "", ""), true).0, ME);
    }

    #[test]
    fn answers_from_the_address_that_the_mail_came_to() {
        let senders = [
            Sender {
                address: ME.into(),
                usual: true,
                signature: "Me".into(),
                ..Sender::default()
            },
            Sender {
                address: "me@work.example".into(),
                signature: "At work".into(),
                ..Sender::default()
            },
        ];
        let mail = original("bo@x.example", "me@work.example", "", "");
        let draft = reply(&mail, ME, &senders, false);
        assert_eq!(draft.from.as_deref(), Some("me@work.example"));
        assert!(
            draft.body.starts_with("\n\n-- \nAt work\n\nOn "),
            "{:?}",
            draft.body
        );
        assert!(
            draft
                .body
                .ends_with("bo@x.example wrote:\n> One\n>> old\n>\n> Two\n")
        );
        assert_eq!(
            reply(&original("b@x.example", ME, "", ""), ME, &senders, false).from,
            None
        );
    }

    #[test]
    fn subjects_and_files() {
        let mut mail = original("bo@x.example", ME, "", "");
        let subject = |mail: &Original| reply(mail, ME, &[], false).subject;
        assert_eq!(subject(&mail), "Re: Plan");
        mail.subject = "RE: Plan".into();
        assert_eq!(subject(&mail), "RE: Plan");
        mail.subject = "(no subject)".into();
        assert_eq!(subject(&mail), "Re:");
        mail.files = vec![File {
            name: "a.pdf".into(),
            part: "2".into(),
            bytes: 7,
            ..File::default()
        }];
        let draft = forward(&mail, &[]);
        assert_eq!(draft.subject, "Fwd:");
        assert_eq!(draft.files[0].source, Some(("m1".into(), "2".into())));
        assert!(draft.to.is_empty() && draft.body.contains("\nFrom: bo@x.example\n"));
        assert!(reply(&mail, ME, &[], false).files.is_empty());
    }

    #[test]
    fn typed_people() {
        let read = |typed: &str| read_people(typed).map(|people| write_people(&people));
        assert_eq!(
            read("bo@x.example; \"Shah, P\" <p@x.example>,, BO@x.example\nz@münchen.example"),
            Ok("bo@x.example, \"Shah, P\" <p@x.example>, z@xn--mnchen-3ya.example".into())
        );
        for wrong in [
            "bo",
            "bo@",
            "@x.example",
            "a b@x.example",
            "a@b@x.example",
            "a@localhost",
            "a@[127.0.0.1]",
            "é@x.example",
            "a@x.example>evil",
            "a@.example",
            "a@x..example",
        ] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
        assert_eq!(read(""), Ok(String::new()));
    }

    fn built(draft: &Draft, files: &[(DraftFile, Vec<u8>)]) -> String {
        let envelope = Envelope {
            sender: Some(person("Zoë <me@x.example>")),
            message_id: "1@lens".into(),
            in_reply_to: "<b@x> \r\nX-Evil: 1".into(),
            references: "<a@x> junk <b@x>\r\nBcc: <evil@x.example>".into(),
        };
        String::from_utf8(build(draft, &envelope, files)).unwrap()
    }

    #[test]
    fn nothing_can_add_a_header() {
        let draft = Draft {
            to: "\"A\r\nBcc: evil@x.example\" <a@x.example>, b@x.example\r\nX-Evil: 1".into(),
            subject: "Hi\r\nBcc: evil@x.example\u{2028}X-Evil: 2".into(),
            body: "Text\r\nBcc: not a header\n.\nFrom here".into(),
            ..Draft::default()
        };
        let file = DraftFile {
            name: "a\"\r\nX-Evil: 3\r\n.pdf".into(),
            kind: "text/html\r\nX-Evil: 4".into(),
            ..DraftFile::default()
        };
        let message = built(&draft, &[(file, b"abc".to_vec())]);
        for line in message.split("\r\n") {
            assert!(
                !line.starts_with("X-Evil") && !line.contains(['\r', '\n']),
                "{line}"
            );
            assert!(line.len() < 998 && line.is_ascii());
        }
        let head = message.split("\r\n\r\n").next().unwrap();
        assert!(!head.contains("\r\nBcc:"), "{head}");
        assert!(
            head.contains("In-Reply-To: <b@x>\r\nReferences: <a@x>\r\n <evil@x.example>\r\n <b@x>")
        );
        assert!(message.contains("application/pdf"));
        assert!(message.contains("\r\n=2E\r\n=46rom here"));
    }

    #[test]
    fn other_scripts_and_long_lines() {
        let subject = "Grüße aus 東京 🗼 ".repeat(20);
        let draft = Draft {
            to: "\"Müller, Jörg\" <j@x.example>".into(),
            subject: subject.clone(),
            body: format!("{}\nende \n👩‍👩‍👧", "wort ".repeat(500)),
            ..Draft::default()
        };
        let long = format!("{}.pdf", "Übersicht ".repeat(15));
        let file = DraftFile {
            name: long,
            ..DraftFile::default()
        };
        let message = built(&draft, &[(file, vec![7; 1000])]);
        for line in message.split("\r\n") {
            let is_name = line.contains("filename*=");
            assert!(
                line.is_ascii() && (line.len() <= 78 || is_name && line.len() < 998),
                "{line}"
            );
        }
        // Read back the way that RFC 2047 says.
        let start = message.find("Subject: ").unwrap() + 9;
        let end = message[start..].find("\r\nMessage-ID").unwrap();
        let words = message[start..start + end].split("\r\n ").map(|word| {
            let code = word
                .strip_prefix("=?utf-8?B?")
                .unwrap()
                .strip_suffix("?=")
                .unwrap();
            String::from_utf8(BASE64_STANDARD.decode(code).unwrap()).unwrap()
        });
        assert_eq!(words.collect::<String>(), subject.trim());
        assert!(message.contains("From: =?utf-8?B?Wm/Dqw==?=\r\n <me@x.example>"));
        assert!(message.contains("filename*=UTF-8''%C3%9Cbersicht%20"));
        assert!(message.contains("ende=20\r\n"));
    }

    #[test]
    fn html_as_text() {
        let html = "<html><head><style>p{}</style></head><!-- no --><div dir=ltr>Hello&nbsp;<b>you</b>\
            <div><br></div><div>caf&eacute; &euro;5 &amp;lt; a < b</div></div><ul><li>one<li>two</ul>\
            <a href='https://x.example/?a=1&amp;b=2'>here</a><script>alert('<p>x')</script>\
            <img src=https://t.example/pixel><blockquote>old<br>er<blockquote>first</blockquote></blockquote>end";
        assert_eq!(
            readable(html, true),
            "Hello you\n\ncafé €5 &lt; a < b\n\n- one\n- two\n\nhere (https://x.example/?a=1&b=2)\n\n\
             > old\n> er\n\n>> first\n\nend"
        );
        assert!(!readable(html, false).contains("https"));
        assert_eq!(readable("<pre>a\n  b</pre>", false), "a\n  b");
        assert_eq!(readable("a\u{202e}b&#8238;c<", false), "abc<");
        assert!(!has_formatting(
            "<div dir=ltr>a<br></div><div class=gmail_quote><b>x</b></div>"
        ));
        assert!(has_formatting("<div>a <a href=x>b</a></div>"));
    }

    #[test]
    fn addresses_from_other_apps() {
        let draft = from_mailto(
            "MAILTO:a+b@x.example,c@x.example?CC=d@x.example&bcc=e%40x.example&subject=50%25+off%0D%0ABcc:%20f@x.example\
             &body=One%0D%0Atwo&attach=/etc/passwd&attachment=~/.ssh/id&to=g@x.example#h",
            &[],
        )
        .unwrap();
        assert_eq!(draft.to, "a+b@x.example,c@x.example, g@x.example");
        assert_eq!((&*draft.cc, &*draft.bcc), ("d@x.example", "e@x.example"));
        assert_eq!(draft.subject, "50%+off Bcc: f@x.example");
        assert_eq!(draft.body, "One\ntwo");
        assert!(draft.files.is_empty() && draft.id.is_none());
        assert_eq!(from_mailto("https://x.example", &[]), None);
        assert_eq!(from_mailto("mailto:", &[]).unwrap().to, "");
    }

    #[test]
    fn another_sender_brings_the_own_signature() {
        let sender = |address: &str, signature: &str, usual| Sender {
            address: address.into(),
            name: "Me".into(),
            signature: signature.into(),
            usual,
        };
        let senders = [
            sender("a@x.example", "Home", true),
            sender("b@x.example", "Work", false),
            sender("c@x.example", "", false),
        ];
        let mut draft = new_mail(&senders);
        draft.body.insert_str(0, "Hi");
        draft.body.push_str("\n\nOn 1 May, Bo wrote:\n> x");
        let first = draft.body.clone();
        send_from(&mut draft, &senders, "b@x.example");
        assert_eq!(draft.from.as_deref(), Some("b@x.example"));
        assert_eq!(draft.body, first.replace("Home", "Work"));
        send_from(&mut draft, &senders, "c@x.example");
        assert_eq!(draft.body, "Hi\n\nOn 1 May, Bo wrote:\n> x");
        send_from(&mut draft, &senders, "a@x.example");
        assert_eq!((draft.from.as_deref(), &draft.body), (None, &first));
        // One that the user changed stays.
        draft.body = draft.body.replace("Home", "Home, mostly");
        send_from(&mut draft, &senders, "b@x.example");
        assert!(draft.body.contains("Home, mostly"));
    }
}
