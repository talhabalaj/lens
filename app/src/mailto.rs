//! Addresses that begin with `mailto:`, which other apps hand to the mail app. Anyone can put one in a
//! web page, so nothing is done here but reading it, and what is read is only a proposal: it must be
//! shown before it is sent.

use gpui_kit::{AnyWindowHandle, App, Application, Context, Entity, Window};
use url::{Url, form_urlencoded};

use crate::Mail;

/// What to write, and to whom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub bcc: Vec<String>,
    pub subject: String,
    pub body: String,
}

/// Longer than any person needs, and short enough to show.
const MOST_PEOPLE: usize = 100;
const LONGEST_ADDRESS: usize = 254;
const LONGEST_SUBJECT: usize = 1_000;
const LONGEST_BODY: usize = 100_000;

impl Draft {
    /// Takes the fields of RFC 6068 that a person would fill in. Any other is left out: `attach` would
    /// send a file that the page chose, and `from` or `in-reply-to` would pretend something.
    pub fn read(address: &str) -> Option<Self> {
        let url = Url::parse(address.trim()).ok()?;
        if url.scheme() != "mailto" {
            return None;
        }
        let mut draft = Self::default();
        add(&mut draft.to, &decode(url.path()));
        for field in url.query().unwrap_or_default().split('&') {
            let (name, value) = field.split_once('=').unwrap_or((field, ""));
            let value = decode(value);
            match decode(name).to_ascii_lowercase().as_str() {
                "to" => add(&mut draft.to, &value),
                "cc" => add(&mut draft.cc, &value),
                "bcc" => add(&mut draft.bcc, &value),
                "subject" if draft.subject.is_empty() => {
                    draft.subject = one_line(&value, LONGEST_SUBJECT)
                }
                "body" if draft.body.is_empty() => draft.body = plain(&value),
                _ => {}
            }
        }
        Some(draft)
    }
}

/// Here a plus is a plus, unlike in the forms that the parser is made for.
fn decode(text: &str) -> String {
    let text = format!("={}", text.replace('+', "%2B").replace('&', "%26"));
    let mut parsed = form_urlencoded::parse(text.as_bytes());
    parsed
        .next()
        .map_or(String::new(), |(_, it)| it.into_owned())
}

/// Adds the addresses of a list, each once.
fn add(people: &mut Vec<String>, list: &str) {
    for address in list.split(',').map(str::trim) {
        let known = people.iter().any(|it| it.eq_ignore_ascii_case(address));
        if is_address(address) && !known && people.len() < MOST_PEOPLE {
            people.push(address.into());
        }
    }
}

/// An address and nothing around it. A new line in one could add a field to the message.
fn is_address(text: &str) -> bool {
    let strange = |c: char| {
        c.is_whitespace() || c.is_control() || is_hidden(c) || "<>()[]\\,;:\"".contains(c)
    };
    text.len() <= LONGEST_ADDRESS
        && !text.contains(strange)
        && text
            .split_once('@')
            .is_some_and(|(name, host)| !name.is_empty() && !host.is_empty() && !host.contains('@'))
}

/// These turn the direction of text around or take no space, so that it reads as something else.
fn is_hidden(c: char) -> bool {
    matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

fn one_line(text: &str, most: usize) -> String {
    let words = text.split(|c: char| c.is_whitespace() || c.is_control());
    let line = words.filter(|word| !word.is_empty());
    let line = line.collect::<Vec<_>>().join(" ");
    line.chars().filter(|c| !is_hidden(*c)).take(most).collect()
}

fn plain(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let kept = text
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control());
    kept.filter(|c| !is_hidden(*c)).take(LONGEST_BODY).collect()
}

/// The app, passing on the addresses that it is asked to open. The one that started it comes before
/// there is a window, so they wait until `listen`.
pub fn application(opened: async_channel::Sender<Vec<String>>) -> Application {
    let app = gpui_kit::application();
    app.on_open_urls(move |urls| {
        let _ = opened.try_send(urls);
    });
    app
}

pub fn listen(
    addresses: async_channel::Receiver<Vec<String>>,
    window: AnyWindowHandle,
    mail: Entity<Mail>,
    cx: &App,
) {
    cx.spawn(async move |cx| {
        while let Ok(urls) = addresses.recv().await {
            let _ = window.update(cx, |_, window, cx| {
                mail.update(cx, |mail, cx| mail.open_addresses(&urls, window, cx))
            });
        }
    })
    .detach();
}

impl Mail {
    /// Another app asked for these addresses.
    fn open_addresses(&mut self, urls: &[String], window: &mut Window, cx: &mut Context<Self>) {
        cx.activate(true);
        if let Some(draft) = urls.iter().find_map(|url| Draft::read(url)) {
            self.write_to(draft, window, cx);
        }
    }

    // ---------------------------------------------------------------------------------------------
    // TODO(writing): the one place to fill in. Open the editor with this draft, and send nothing
    // before the user says so. Then `CANNOT_WRITE` goes, here and in `settings_view.rs`.
    // ---------------------------------------------------------------------------------------------
    pub fn write_to(&mut self, draft: Draft, _: &mut Window, cx: &mut Context<Self>) {
        let _ = draft;
        if self.reading && self.overlay.is_none() {
            self.tell(CANNOT_WRITE, cx);
        } else {
            self.say(CANNOT_WRITE.into(), cx);
        }
    }
}

pub const CANNOT_WRITE: &str = "Lens cannot write mail yet";

#[cfg(test)]
mod tests {
    use super::{Draft, LONGEST_BODY, MOST_PEOPLE};

    fn read(address: &str) -> Draft {
        Draft::read(address).unwrap()
    }

    #[test]
    fn who_and_what() {
        let draft = read(
            "mailto:bo@x.example,Ann@X.example?cc=cy@x.example&BCC=di@x.example\
             &subject=Caf%C3%A9%20a+b%20%26%20c&body=Hi%20Bo%2C%0D%0A%0D%0ABye",
        );
        assert_eq!(draft.to, ["bo@x.example", "Ann@X.example"]);
        assert_eq!(draft.cc, ["cy@x.example"]);
        assert_eq!(draft.bcc, ["di@x.example"]);
        assert_eq!(draft.subject, "Café a+b & c");
        assert_eq!(draft.body, "Hi Bo,\n\nBye");
        // All of them may be in the fields, and nobody needs a message twice.
        let draft = read("mailto:?to=bo%2Bnews@x.example&to=BO%2Bnews@x.example,cy@x.example");
        assert_eq!(draft.to, ["bo+news@x.example", "cy@x.example"]);
        assert_eq!(read("MAILTO:bo+news@x.example").to, ["bo+news@x.example"]);
        assert_eq!(read("mailto:"), Draft::default());
    }

    #[test]
    fn leaves_out_what_a_page_should_not_choose() {
        let draft = read(
            "mailto:bo@x.example?attach=/etc/passwd&attachment=x&%61ttach=y&from=a@x.example\
             &in-reply-to=z&x-header=1&subject=One&subject=Two",
        );
        let wanted = Draft {
            to: vec!["bo@x.example".into()],
            subject: "One".into(),
            ..Draft::default()
        };
        assert_eq!(draft, wanted);
    }

    #[test]
    fn nothing_can_add_a_field_to_the_message() {
        let draft = read(
            "mailto:bo@x.example%0D%0ABcc:evil@x.example?subject=Hi%0D%0ABcc:%20evil@x.example\
             &cc=a%0Ab@x.example&body=%00%1B%5BRed",
        );
        assert!(draft.to.is_empty() && draft.cc.is_empty() && draft.bcc.is_empty());
        assert_eq!(draft.subject, "Hi Bcc: evil@x.example");
        assert_eq!(draft.body, "[Red");
        for strange in [
            "bo",
            "@x.example",
            "bo@",
            "a@b@c",
            "Bo <bo@x.example>",
            "bo@x.example;",
        ] {
            let code: String = strange.bytes().map(|byte| format!("%{byte:02x}")).collect();
            assert!(read(&format!("mailto:{code}")).to.is_empty(), "{strange}");
        }
        // Reads as "bo@x.example" on the screen.
        assert!(read("mailto:bo%E2%80%AE@x.example").to.is_empty());
    }

    #[test]
    fn only_mail_and_only_so_much() {
        for other in [
            "",
            "bo@x.example",
            "https://x.example",
            "file:///etc/passwd",
            "mail:bo@x",
        ] {
            assert_eq!(Draft::read(other), None, "{other}");
        }
        let many: Vec<_> = (0..500).map(|ix| format!("a{ix}@x.example")).collect();
        let long = format!("mailto:{}?body={}", many.join(","), "x".repeat(1_000_000));
        let draft = read(&long);
        assert_eq!(draft.to.len(), MOST_PEOPLE);
        assert_eq!(draft.body.len(), LONGEST_BODY);
        // Broken codes and letters are no reason to fall over.
        assert_eq!(
            read("mailto:bo@x.example?subject=100%&body=%FF%ZZ").subject,
            "100%"
        );
    }
}
