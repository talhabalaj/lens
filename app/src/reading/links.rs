//! The links of the open message. WebKit is never allowed to follow one: the app hears which link
//! was clicked, looks at the address itself, and hands it to the browser.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use std::ops::Range;

use async_channel::Receiver;
use gpui_kit::*;
use url::Url;

use crate::{Mail, email_view, mac::Pointer, settings::Settings};

/// An address that may be opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    address: String,
    /// Where it leads, without the part that only the other side understands.
    host: Range<usize>,
}

/// Longer names of servers are shown by their end, because that is what says whose they are.
const LONGEST_HOST: usize = 44;

impl Link {
    /// Takes an address as the sender wrote it. Nothing but the web and email, because any other
    /// kind makes some program on this Mac act on what a stranger wrote.
    pub fn new(written: &str) -> Option<Self> {
        let written = written.trim();
        let mut url = match written.starts_with("//") {
            true => Url::parse(&format!("https:{written}")),
            false => Url::parse(written),
        }
        .ok()?;
        match url.scheme() {
            "http" | "https" => {
                url.host()?;
                // `https://bank.example@evil.example` leads to the second one. No mail needs it.
                url.set_username("").ok()?;
                url.set_password(None).ok()?;
            }
            "mailto" => {
                // Some mail apps attach the files that a link names.
                let kept: Vec<_> = url.query().unwrap_or_default().split('&').collect();
                let kept: Vec<_> = kept.into_iter().filter(|field| !attaches(field)).collect();
                let kept = kept.join("&");
                url.set_query((!kept.is_empty()).then_some(&kept));
                url.set_fragment(None);
            }
            _ => return None,
        }
        let address = String::from(url.clone());
        let host = match url.host_str() {
            Some(host) => {
                let start = address.find("://")? + 3;
                start..start + host.len()
            }
            None => 0..0,
        };
        Some(Self { address, host })
    }

    /// The server it leads to.
    pub fn host(&self) -> &str {
        &self.address[self.host.clone()]
    }

    /// The email address of a `mailto:` link.
    pub fn mailbox(&self) -> &str {
        let address = self.address.trim_start_matches("mailto:");
        address.split('?').next().unwrap_or_default()
    }

    /// The address to show, and where in it the server is.
    pub fn shown(&self) -> (String, Range<usize>) {
        let (host, start) = (&self.address[self.host.clone()], self.host.start);
        // Names of servers are plain ASCII here; others come as `xn--`.
        if host.len() <= LONGEST_HOST || !host.is_ascii() {
            return (self.address.clone(), self.host.clone());
        }
        let end = &host[host.len() - LONGEST_HOST..];
        let shown = format!(
            "{}…{end}{}",
            &self.address[..start],
            &self.address[self.host.end..]
        );
        (shown, start..start + "…".len() + end.len())
    }
}

fn attaches(field: &str) -> bool {
    let name = url::form_urlencoded::parse(field.as_bytes()).next();
    name.is_some_and(|(name, _)| name.to_ascii_lowercase().starts_with("attach"))
}

/// The answer of `email_view::find_links`: the links that can open, with their numbers.
fn parse_links(text: &str) -> Vec<(usize, Link)> {
    let link = |line: &str| {
        let (number, address) = line.split_once(' ')?;
        Some((number.parse().ok()?, Link::new(address)?))
    };
    text.lines().filter_map(link).collect()
}

/// Letters that are easy to reach come first.
const LETTERS: &[u8] = b"asdfjklghewrtyuiopvnmcbxzq";

/// What to type for each of this many links: one letter if there are enough, otherwise two, so
/// that none is the beginning of another.
fn codes(count: usize) -> Vec<String> {
    let letters = || LETTERS.iter().map(|&letter| char::from(letter));
    if count <= LETTERS.len() {
        return letters().take(count).map(String::from).collect();
    }
    let pairs = letters().flat_map(|a| letters().map(move |b| format!("{a}{b}")));
    pairs.take(count).collect()
}

/// While letters are on the links, or on their way.
#[derive(Default)]
struct Lettered {
    typed: String,
    /// What to type for each link. `None` until the page answered.
    links: Option<Vec<(String, Link)>>,
}

#[derive(Default)]
pub struct Links {
    hovered: Option<Link>,
    lettered: Option<Lettered>,
}

impl Links {
    pub fn hovered(&self) -> Option<&Link> {
        self.hovered.as_ref()
    }

    pub fn has_letters(&self) -> bool {
        self.lettered.is_some()
    }

    /// For when another page takes the place of this one.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// Finds out which link the mouse is on, or clicked. The page is only ever asked: it has no way to
/// say something by itself, so nothing in it can pass for a click.
pub fn follow_pointer(points: Receiver<Pointer>, cx: &mut Context<Mail>) -> Task<()> {
    cx.spawn(async move |mail, cx| {
        let mut waiting: Option<Pointer> = None;
        loop {
            let next = match waiting.take() {
                Some(next) => Ok(next),
                None => points.recv().await,
            };
            let Ok(mut next) = next else { return };
            // Of a movement, only where it led to matters. That is known before a click there.
            while !matches!(next, Pointer::Click(..) | Pointer::Back)
                && let Some(later) = waiting.take().or_else(|| points.try_recv().ok())
            {
                if matches!(later, Pointer::Click(..) | Pointer::Back) {
                    waiting = Some(later);
                    break;
                }
                next = later;
            }
            if next == Pointer::Back {
                if mail.update(cx, Mail::close_message).is_err() {
                    return;
                }
                continue;
            }
            let (Pointer::Click(x, y)
            | Pointer::Over(Some((x, y)))
            | Pointer::Scroll(Some((x, y)))) = next
            else {
                if mail.update(cx, |mail, cx| mail.hover(None, cx)).is_err() {
                    return;
                }
                continue;
            };
            let Ok(answer) = mail.update(cx, |mail, cx| {
                // The page counts in its own points, which grow with its text.
                let scale = Settings::page_scale(cx);
                let answer = mail.ask_page(&email_view::link_at(x / scale, y / scale), cx);
                (answer, mail.loaded.clone())
            }) else {
                return;
            };
            let (answer, page) = answer;
            let address = answer.await.unwrap_or_default();
            let handled = mail.update(cx, |mail, cx| match next {
                // The mouse was on another page.
                _ if mail.loaded != page => {}
                Pointer::Click(..) => mail.link_clicked(&address, cx),
                _ => mail.hover(Link::new(&address), cx),
            });
            if handled.is_err() {
                return;
            }
        }
    })
}

/// The self-test, the made-up mailbox and `MAIL_LOG_OPENS` print what would open instead. Release
/// builds only do so in the self-test.
pub fn logs_opens() -> bool {
    let set = |name| std::env::var_os(name).is_some();
    set("MAIL_SELFTEST")
        || cfg!(debug_assertions) && (set("MAIL_FAKE_GMAIL") || set("MAIL_LOG_OPENS"))
}

impl Mail {
    /// Runs a script in the page and gives the text it returns. `None` if there is no answer, such
    /// as when the page is hidden.
    fn ask_page(&self, script: &str, cx: &App) -> impl Future<Output = Option<String>> + use<> {
        let (send, answer) = async_channel::bounded(1);
        if self.page_shown
            && let Some(page) = self.page(cx)
        {
            let _ = page
                .raw()
                .evaluate_script_with_callback(script, move |answer| {
                    let _ = send.try_send(answer);
                });
        }
        async move { serde_json::from_str(&answer.recv().await.ok()?).ok() }
    }

    fn hover(&mut self, link: Option<Link>, cx: &mut Context<Self>) {
        if self.links.hovered != link {
            self.links.hovered = link;
            cx.notify();
        }
    }

    fn link_clicked(&mut self, address: &str, cx: &mut Context<Self>) {
        self.stop_letters(cx);
        // One that starts so leads to another place in the message, and WebKit goes there.
        if address.is_empty() || address.starts_with('#') {
            return;
        }
        match Link::new(address) {
            // The page can put a link under the mouse that was not there a moment ago. This shows
            // where it leads, and another click opens it.
            Some(link) if self.links.hovered.as_ref().is_some_and(|it| *it != link) => {
                self.hover(Some(link), cx);
            }
            Some(link) => self.open_link(&link, cx),
            None => eprintln!("blocked link: {address}"),
        }
    }

    pub fn open_link(&self, link: &Link, cx: &mut Context<Self>) {
        if link.address.starts_with("mailto:") && self.mailbox.can_change() {
            return self.write_to_later(&link.address, cx);
        }
        if logs_opens() {
            println!("open {}", link.address);
        } else {
            cx.open_url(&link.address);
        }
    }

    /// Asks the page for its links. Keys count from now on, so that fast typing works.
    pub fn letter_links(&mut self, cx: &mut Context<Self>) {
        if !self.page_shown {
            return match self.shows_message() {
                true => self.refuse("The text of this message is not here yet", cx),
                false => self.refuse("Open a message to see its links", cx),
            };
        }
        self.links.lettered = Some(Lettered::default());
        let answer = self.ask_page(&email_view::find_links(), cx);
        cx.spawn(async move |mail, cx| {
            let found = parse_links(&answer.await.unwrap_or_default());
            let _ = mail.update(cx, |mail, cx| mail.show_letters(found, cx));
        })
        .detach();
        cx.notify();
    }

    fn show_letters(&mut self, found: Vec<(usize, Link)>, cx: &mut Context<Self>) {
        let Some(lettered) = &mut self.links.lettered else {
            return;
        };
        if found.is_empty() {
            self.stop_letters(cx);
            self.tell("No links on this part of the message", cx);
            return;
        }
        let codes = codes(found.len());
        let letters = codes.iter().zip(&found);
        let letters: Vec<_> = letters.map(|(code, (ix, _))| (&**code, *ix)).collect();
        let script = email_view::letter_links(&letters);
        let links = found.into_iter().map(|(_, link)| link);
        lettered.links = Some(codes.iter().cloned().zip(links).collect());
        self.in_links_page(&script, cx);
        self.letters_typed(cx);
    }

    /// Takes every key while letters show, so that none of them does anything else.
    pub fn type_letter(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(lettered) = &mut self.links.lettered else {
            return;
        };
        let key = &event.keystroke;
        let with = key.modifiers;
        if with.control || with.alt || with.platform || with.function {
            return;
        }
        cx.stop_propagation();
        match key.key.as_str() {
            "escape" => return self.stop_letters(cx),
            "backspace" => {
                lettered.typed.pop();
            }
            // Holding V down must not choose a link.
            _ if event.is_held => return,
            letter if letter.len() == 1 && letter.as_bytes()[0].is_ascii_alphabetic() => {
                lettered.typed += &letter.to_ascii_lowercase();
            }
            _ => return,
        }
        self.letters_typed(cx);
    }

    fn letters_typed(&mut self, cx: &mut Context<Self>) {
        let Some(lettered) = &mut self.links.lettered else {
            return;
        };
        let Some(links) = &lettered.links else { return };
        // A key that leads nowhere is as good as not pressed.
        while !links.is_empty()
            && !links
                .iter()
                .any(|(code, _)| code.starts_with(&lettered.typed))
        {
            lettered.typed.pop();
        }
        let chosen = links.iter().find(|(code, _)| *code == lettered.typed);
        if let Some((_, link)) = chosen.cloned() {
            self.stop_letters(cx);
            self.open_link(&link, cx);
            return;
        }
        let script = email_view::dim_letters(&lettered.typed);
        self.in_links_page(&script, cx);
        cx.notify();
    }

    pub fn stop_letters(&mut self, cx: &mut Context<Self>) {
        if self.links.lettered.take().is_some() {
            self.in_links_page(&email_view::letter_links(&[]), cx);
            cx.notify();
        }
    }

    fn in_links_page(&self, script: &str, cx: &App) {
        self.run_in_page(script, cx);
    }

    /// What the letters are waiting for, in words. Empty for none.
    pub fn letters_say(&self) -> Option<&'static str> {
        let lettered = self.links.lettered.as_ref()?;
        Some(match &lettered.links {
            None => "Looking for links",
            Some(_) => "Type the letters on a link",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Link, codes, parse_links};

    fn address(written: &str) -> Option<String> {
        Link::new(written).map(|link| link.address)
    }

    #[test]
    fn opens_only_the_web_and_email() {
        for written in [
            "https://a.example/?a=1&b=2#c",
            "http://127.0.0.1:8080/",
            "mailto:bo@x.example",
        ] {
            assert_eq!(address(written).as_deref(), Some(written));
        }
        assert_eq!(
            address(" HTTPS://A.example ").unwrap(),
            "https://a.example/"
        );
        assert_eq!(address("//a.example/x").unwrap(), "https://a.example/x");
        // Browsers leave these characters out, so a filter has to do so too.
        assert_eq!(
            address("ht\ntps://a.example").unwrap(),
            "https://a.example/"
        );
        assert_eq!(address("java\nscript:alert(1)"), None);
        for written in [
            "",
            "#top",
            "/path",
            "a.example",
            "javascript:alert(1)",
            "\u{1}JavaScript:alert(1)",
            "data:text/html,<b>",
            "file:///etc/passwd",
            "file://server/share",
            "mail://message/image/00",
            "blob:https://a.example/1",
            "about:blank",
            "ftp://a.example/",
            "x-apple.systempreferences:",
            "ssh://a.example",
            "zoommtg://a.example",
            "view-source:https://a.example",
            "https://",
            "https:///",
        ] {
            assert_eq!(address(written), None, "{written}");
        }
    }

    #[test]
    fn says_where_a_link_really_leads() {
        let shown = |written: &str| {
            let (shown, host) = Link::new(written).unwrap().shown();
            (shown[host].to_owned(), shown)
        };
        let host = |written: &str| shown(written).0;
        assert_eq!(host("https://bank.example@evil.example/"), "evil.example");
        assert_eq!(
            address("https://bank.example:x@evil.example/").unwrap(),
            "https://evil.example/"
        );
        assert_eq!(host("https://a.example\\@evil.example/"), "a.example");
        // The first letter is Cyrillic.
        assert_eq!(host("https://аpple.example"), "xn--pple-43d.example");
        let long = format!("https://bank.example.{}.evil.example/login", "a".repeat(60));
        let (host, all) = shown(&long);
        assert!(host.starts_with('…') && host.ends_with(".evil.example"));
        assert!(all.starts_with("https://…a") && all.ends_with(".evil.example/login"));
        assert_eq!(host.chars().count(), super::LONGEST_HOST + 1);
    }

    #[test]
    fn email_links_attach_nothing() {
        assert_eq!(
            address(
                "mailto:bo@x.example?subject=A%20b+c&attach=/etc/passwd&%41TTACHMENT=x&body=Hi"
            )
            .unwrap(),
            "mailto:bo@x.example?subject=A%20b+c&body=Hi"
        );
        assert_eq!(
            address("mailto:bo@x.example?attach=x").unwrap(),
            "mailto:bo@x.example"
        );
    }

    #[test]
    fn letters_are_never_the_beginning_of_others() {
        for count in [0, 1, 26, 27, 300, 676] {
            let codes = codes(count);
            assert_eq!(codes.len(), count);
            for (ix, code) in codes.iter().enumerate() {
                assert!(
                    !codes[ix + 1..]
                        .iter()
                        .any(|other| other.starts_with(code.as_str()))
                );
            }
        }
        // More links than that do not fit on a screen.
        assert_eq!(codes(5000).len(), 676);
    }

    #[test]
    fn numbers_of_links() {
        let found = parse_links(
            "0 https://a.example/a b\nx https://a.example\nbroken\n1 file:///x\n2 //b.example\n\n",
        );
        let link = |address| Link::new(address).unwrap();
        // The page counts the ones that cannot open too.
        let first = link("https://a.example/a%20b");
        assert_eq!(found, [(0, first), (2, link("https://b.example/"))]);
    }

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            for start in ["", "https://", "https://a.example/", "mailto:"] {
                if let Some(link) = Link::new(&format!("{start}{text}")) {
                    let (shown, host) = link.shown();
                    assert!(shown.get(host).is_some(), "{shown}");
                    link.mailbox();
                }
            }
        });
    }
}
