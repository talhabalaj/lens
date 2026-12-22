//! The webview that shows an email body, locked down for untrusted HTML.
//!
//! Layers:
//! - page JavaScript is off in WebKit;
//! - a CSP response header blocks every load except inline styles, `data:` images and,
//!   if the user wants them, images that the app downloads;
//! - all network traffic goes to a proxy that does not exist, because WebKit opens connections
//!   for `<link rel=preconnect>` and for navigations it has not been allowed to make yet, and
//!   neither CSP nor the navigation handler stops those (macOS 14+);
//! - a navigation handler refuses to leave the current message (links, forms, meta refresh).

use std::{
    cell::RefCell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Window};
use gpui_webview::WebView;
use mail_core::Images;
use wry::{
    BackgroundThrottlingPolicy, NewWindowResponse, PageLoadEvent, ProxyConfig, ProxyEndpoint,
    WebViewBuilder, http::Response,
};

use crate::{
    mailbox::Pages,
    tokens::{DARK, LIGHT, Palette},
};

/// For what a sender wrote. It may load nothing, so not another message either.
const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; \
     base-uri 'none'; form-action 'none'";
/// Images on the web are shown through the app, so the page itself still loads nothing.
const IMAGES: &str = "img-src data: mail://message/image/";
/// For our own page around the messages of a conversation.
const CONVERSATION_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; \
     frame-src mail://message/; \
     base-uri 'none'; form-action 'none'";
const URL_PREFIX: &str = "mail://message/";

/// What the webview can show.
pub enum Page {
    /// One message on its own, also inside the page of a conversation.
    Message { key: String, images: bool },
    Conversation {
        key: String,
        /// The messages before this one are folded.
        unfold_from: usize,
        /// With the images that are on the web.
        images: bool,
    },
}

impl Page {
    pub fn url(&self) -> String {
        match self {
            Self::Message { key, images } => {
                format!(
                    "{URL_PREFIX}{}/{key}",
                    if *images { "full" } else { "part" }
                )
            }
            Self::Conversation {
                key,
                unfold_from,
                images,
            } => format!("{URL_PREFIX}conversation/{unfold_from}/{images}/{key}"),
        }
    }

    fn parse(path: &str) -> Option<Self> {
        let path = path.trim_start_matches('/');
        let (kind, rest) = path.split_once('/')?;
        if kind == "part" || kind == "full" {
            return Some(Self::Message {
                key: rest.into(),
                images: kind == "full",
            });
        }
        let mut rest = rest.splitn(3, '/');
        Some(Self::Conversation {
            unfold_from: rest.next()?.parse().ok()?,
            images: rest.next()?.parse().ok()?,
            key: rest.next()?.into(),
        })
    }
}

const TEXT_STYLE: &str = "<!doctype html><meta charset=utf-8><style>
:root{color-scheme:light dark}
body{margin:0;padding:28px 40px 48px;max-width:640px;font:15px/24px ui-rounded,-apple-system,sans-serif;color:#1c1b19;background:#fff;overflow-wrap:anywhere}
p{margin:0 0 16px}
@media(max-width:560px){body{padding:20px 24px 40px}}
@media(prefers-color-scheme:dark){body{color:#ebe8e2;background:#1e1e1c}}
</style>";

/// Plain text, styled to match the app.
pub fn text_page(text: &str) -> String {
    format!("{TEXT_STYLE}{}", paragraphs(text))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn paragraphs(text: &str) -> String {
    escape(&text.replace("\r\n", "\n"))
        .split("\n\n")
        .map(|p| format!("<p>{}</p>", p.replace('\n', "<br>")))
        .collect()
}

/// A message on the page of its conversation.
pub struct Shown {
    pub key: String,
    pub sender: String,
    /// The sender's address, and who it went to.
    pub about: String,
    pub files: String,
    pub snippet: String,
    pub time: String,
    pub full_time: String,
    pub body: Body,
}

pub enum Body {
    /// In a frame of its own, so that no sender can touch what is around it.
    Html,
    Text(String),
    /// Not downloaded yet.
    Missing,
}

/// More folded messages than this in a row become a single line.
const FOLDED: usize = 4;

const CONVERSATION_STYLE: &str = "
:root{color-scheme:light dark}
body{margin:0;font:14px/20px ui-rounded,-apple-system,sans-serif;color:var(--text);background:var(--well);overflow-wrap:anywhere}
summary{list-style:none;display:flex;align-items:baseline;gap:16px;padding:10px 16px 9px 24px;border-bottom:1px solid var(--edge);cursor:default;-webkit-user-select:none}
summary::-webkit-details-marker{display:none}
summary:hover{background:var(--hover)}
summary:focus-visible{outline:2px solid var(--gold);outline-offset:-2px}
.at{box-shadow:inset 3px 0 var(--gold)}
.who{flex:none;width:128px}
.who,.about,.peek{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.about,.peek{flex:1;min-width:0;color:var(--muted)}
.about,.full,[open]>summary>.peek,[open]>summary>.short{display:none}
time{flex:none;font-size:12px;color:var(--muted)}
[open]>summary>.about,[open]>summary>.full{display:block}
[open]>summary{background:var(--raised);border-color:transparent;padding-top:18px;gap:10px}
[open]>summary>.who{width:auto;max-width:50%;font-weight:700}
[open]>summary>.about{font-size:13px}
[open]{border-bottom:1px solid var(--edge)}
[open]:last-child{border:0;min-height:100vh;background:var(--raised)}
.more>summary{color:var(--gold);font-weight:700;font-size:13px}
.more[open]{border:0}
.more[open]>summary{display:none}
.files,.text,.missing{background:var(--raised);padding:0 40px 0 24px}
.files{padding-bottom:12px;font-size:13px;color:var(--soft)}.files+.text{padding-top:0}
.text{padding-top:10px;padding-bottom:28px;font-size:15px;line-height:24px}
.text p{max-width:640px;margin:0 0 12px}
.missing{padding-top:10px;padding-bottom:28px;color:var(--muted)}
iframe{display:block;width:100%;height:160px;border:0;background:#fff;color-scheme:light}
@media(max-width:560px){.who{width:96px}[open]>summary{flex-wrap:wrap;gap:2px 10px}[open]>summary>.who{flex:1;max-width:none}[open]>summary>.about{order:3;flex-basis:100%}.files,.text,.missing{padding-right:24px}}
";

fn conversation_colors() -> String {
    let colors = |palette: &Palette, muted: u32, gold: u32| {
        format!(
            "--well:#{:06x};--raised:#{:06x};--hover:#{:06x};--edge:#{:06x};--text:#{:06x};\
             --soft:#{:06x};--muted:#{muted:06x};--gold:#{gold:06x}",
            palette.well,
            palette.raised,
            palette.hover,
            palette.line,
            palette.text,
            palette.text_soft,
        )
    };
    // The same choice as `Colors::on_well`.
    let mut light = LIGHT;
    light.line = 0xb9b7b1;
    format!(
        ":root{{{}}}@media(prefers-color-scheme:dark){{:root{{{}}}}}",
        colors(&light, LIGHT.text_soft, LIGHT.gold_hover),
        colors(&DARK, DARK.muted, DARK.gold),
    )
}

/// All messages of a conversation, oldest first. Folding needs no script: the page is made of
/// `details` elements.
pub fn conversation_page(parts: &[Shown], unfold_from: usize, images: bool) -> String {
    let unfold_from = unfold_from.min(parts.len().saturating_sub(1));
    let show = |(ix, part): (usize, &Shown)| {
        let body = match &part.body {
            Body::Html => format!(
                "<iframe sandbox=allow-same-origin title=Message src=\"{}\"></iframe>",
                escape(
                    &Page::Message {
                        key: part.key.clone(),
                        images
                    }
                    .url()
                )
            ),
            Body::Text(text) => format!("<div class=text dir=auto>{}</div>", paragraphs(text)),
            Body::Missing => "<div class=missing>Getting this message.</div>".into(),
        };
        let files = match part.files.as_str() {
            "" => String::new(),
            files => format!("<div class=files>Attached: {}</div>", escape(files)),
        };
        format!(
            "<details class=part{}><summary{}><span class=who>{}</span><span class=about>{}</span>\
             <span class=peek>{}</span><time class=short>{}</time><time class=full>{}</time>\
             </summary>{files}{body}</details>",
            if ix >= unfold_from { " open" } else { "" },
            if ix == unfold_from { " class=at" } else { "" },
            escape(&part.sender),
            escape(&part.about),
            escape(&part.snippet),
            escape(&part.time),
            escape(&part.full_time),
        )
    };
    let mut rows: Vec<String> = parts.iter().enumerate().map(show).collect();
    if unfold_from > FOLDED {
        // The first one tells what it is about, and the last what the next answers.
        let hidden: String = rows.splice(1..unfold_from - 1, [String::new()]).collect();
        rows[1] = format!(
            "<details class=more><summary>{} more messages</summary>{hidden}</details>",
            unfold_from - 2
        );
    }
    format!(
        "<!doctype html><meta charset=utf-8><style>{}{CONVERSATION_STYLE}</style>{}",
        conversation_colors(),
        rows.concat()
    )
}

/// Gives each frame the height of its message. The app runs these in the page of a conversation;
/// scripts in the page itself stay off.
const FIT: &str = "
    const fit = frame => {
        const page = frame.contentDocument?.documentElement;
        if (!page || !frame.clientWidth) return;
        const at = scrollY;
        frame.style.height = '1px';
        frame.style.height = page.scrollHeight + 'px';
        frame.fitted = frame.clientWidth;
        if (scrollY !== at) scrollTo(0, at);
    };
    const frames = () => document.querySelectorAll('iframe');
    // Images can take long, and the text should not wait for them.
    const follow = () => {
        clearInterval(self.following);
        self.following = setInterval(() => {
            for (const frame of frames()) {
                const page = frame.contentDocument;
                if (!page?.body || page.URL === 'about:blank') continue;
                const loaded = [...page.images].filter(image => image.complete).length;
                const state = page.readyState + loaded + page.URL;
                if (state !== frame.state) fit(frame);
                frame.state = state;
            }
        }, 80);
    };
";

/// For when a page starts to arrive.
pub fn follow_frames() -> String {
    format!("(() => {{ {FIT} follow(); }})()")
}

/// For when everything is here. Frames still follow the width of the window.
pub fn fit_frames() -> String {
    format!(
        "(() => {{ {FIT}
            clearInterval(self.following);
            for (const row of document.querySelectorAll('summary')) {{
                row.addEventListener('click', () => {{
                    document.querySelector('.at')?.classList.remove('at');
                    row.classList.add('at');
                }});
            }}
            for (const frame of frames()) {{
                fit(frame);
                frame.addEventListener('load', () => fit(frame));
                const watch = () => frame.clientWidth !== frame.fitted && fit(frame);
                new ResizeObserver(watch).observe(frame);
            }}
        }})()"
    )
}

/// Loads the messages of a conversation again with their images, leaving the page as it is.
pub fn show_images() -> String {
    format!(
        "(() => {{ {FIT}
            for (const frame of frames())
                if (frame.src.includes('/part/')) frame.src = frame.src.replace('/part/', '/full/');
            follow();
            setTimeout(() => clearInterval(self.following), 60000);
        }})()"
    )
}

/// Where a message refers to an image on the web, with the address of the image.
fn web_images(html: &str) -> Vec<(std::ops::Range<usize>, String)> {
    // The same length, so places in one are places in the other.
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<(std::ops::Range<usize>, String)> = vec![];
    for (slashes, _) in lower.match_indices("//") {
        let start = ["https:", "http:"]
            .iter()
            .find(|scheme| lower[..slashes].ends_with(**scheme))
            .map_or(slashes, |scheme| slashes - scheme.len());
        if found.last().is_some_and(|(last, _)| last.end > start) {
            continue;
        }
        let before = lower[..start].trim_end();
        let quote = ["\"", "'", "&quot;", "&#39;", "&#34;"]
            .into_iter()
            .find(|quote| before.ends_with(quote));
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
        if !is_image {
            continue;
        }
        let rest = &lower[start..];
        let length = match quote {
            Some(quote) => rest.find(quote),
            None => rest.find(|c: char| c.is_whitespace() || matches!(c, '>' | ')' | '"' | '\'')),
        };
        let Some(length) = length else { continue };
        let address = html[start..start + length].replace("&amp;", "&");
        let address: String = address
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| {
                if c == ' ' {
                    "%20".into()
                } else {
                    c.to_string()
                }
            })
            .collect();
        let address = match start == slashes {
            true => format!("https:{address}"),
            false => address,
        };
        found.push((start..start + length, address));
    }
    found
}

pub fn has_web_images(html: &str) -> bool {
    !web_images(html).is_empty()
}

/// The message with its images coming through the app.
fn with_images(html: &str) -> String {
    let mut shown = String::with_capacity(html.len() * 2);
    let mut at = 0;
    for (range, address) in web_images(html) {
        shown += &html[at..range.start];
        shown += URL_PREFIX;
        shown += IMAGE_PATH;
        shown.extend(address.bytes().map(|byte| format!("{byte:02x}")));
        at = range.end;
    }
    shown += &html[at..];
    // These are other sizes of an image that is also there without a choice.
    shown.replace("srcset=", "data-srcset=")
}

const IMAGE_PATH: &str = "image/";

fn image_address(path: &str) -> Option<String> {
    let code = path.strip_prefix(IMAGE_PATH)?;
    let byte = |at| u8::from_str_radix(code.get(at..at + 2)?, 16).ok();
    let bytes: Option<Vec<u8>> = (0..code.len()).step_by(2).map(byte).collect();
    String::from_utf8(bytes?).ok()
}

/// Unfolds all messages, or folds all but the newest if they are unfolded.
pub const TOGGLE_FOLDS: &str = "
    const parts = [...document.querySelectorAll('details')];
    const open = parts.some(part => !part.open);
    parts.forEach((part, ix) => part.open = open || ix === parts.length - 1);
    if (!open) scrollTo(0, 0);
    mark(shown(at) ? at : rows.at(-1));
";
/// Scrolls through the marked message, and goes to the next one at its end.
pub const DOWN: &str = "
    const next = rows.slice(rows.indexOf(at) + 1).find(shown);
    if (away() || below(at) || !next) scroll(80);
    else mark(next);
";
/// The same upwards. A long message is entered at its end.
pub const UP: &str = "
    const previous = rows.slice(0, rows.indexOf(at)).reverse().find(shown);
    if (away() || box(at).top < -1 || !previous) scroll(-80);
    else {
        mark(previous);
        if (below(previous)) scrollBy(0, box(previous).bottom - innerHeight);
    }
";
/// Folds or unfolds the marked message, or shows those behind \"more messages\".
pub const TOGGLE_PART: &str = "
    const part = at.parentElement;
    part.open = !part.open;
    mark(shown(at) ? at : rows[rows.indexOf(at) + 1]);
";

/// One of the scripts above. One message of a conversation is marked, for the keyboard.
pub fn in_conversation(script: &str) -> String {
    format!(
        "(() => {{
            const rows = [...document.querySelectorAll('summary')];
            const at = document.querySelector('.at') ?? rows.at(-1);
            const shown = row => {{
                const group = row.parentElement.parentElement.closest('details');
                return (!group || group.open) && !row.parentElement.matches('.more[open]');
            }};
            const mark = row => {{
                at.classList.remove('at');
                row.classList.add('at');
                const block = row.parentElement.open ? 'start' : 'nearest';
                row.scrollIntoView({{ block }});
            }};
            const box = row => row.parentElement.getBoundingClientRect();
            const below = row => box(row).bottom > innerHeight + 1;
            const away = () => box(at).bottom <= 0 || box(at).top >= innerHeight;
            // The mark follows when the page was scrolled past its message.
            const scroll = by => {{
                scrollBy(0, by);
                const seen = rows.filter(row => shown(row) && box(row).bottom > 0);
                if (away() && seen.length) {{
                    at.classList.remove('at');
                    seen[0].classList.add('at');
                }}
            }};
            {script}
        }})()"
    )
}

/// Sender HTML as it came, after defaults for mail that brings no style of its own.
/// `:where` lets any rule of the sender's win.
pub fn html_page(html: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><style>
:where(body){{margin:28px 40px 48px;color:#16181d;background:#fff;font:15px/1.5 -apple-system,sans-serif}}
:where(img){{max-width:100%}}
@media(max-width:560px){{:where(body){{margin:20px 24px 40px}}}}
</style>{html}"
    )
}

/// When the latest message was requested, and how long each finished load took.
#[derive(Default)]
pub struct LoadLog {
    requested: Option<(String, Instant)>,
    pub finished: Vec<Duration>,
}

impl LoadLog {
    pub fn request(&mut self, url: &str) {
        self.requested = Some((url.to_owned(), Instant::now()));
    }
}

/// Control run for the blocking test: turns all protections off so the fixture can prove
/// it would phone home. Never available in release builds.
pub fn unsafe_control() -> bool {
    cfg!(debug_assertions) && std::env::var_os("MAIL_UNSAFE_CONTROL").is_some()
}

pub fn build(
    pages: Pages,
    log: Rc<RefCell<LoadLog>>,
    images: Arc<Images>,
    loaded: impl Fn(bool) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> wry::Result<WebView> {
    let unprotected = unsafe_control();

    let mut builder = WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        // Messages load while the view is hidden. Suspended, WebKit may never paint the first.
        .with_background_throttling(BackgroundThrottlingPolicy::Disabled)
        .with_background_color((255, 255, 255, 255))
        .with_asynchronous_custom_protocol("mail".into(), move |_, request, responder| {
            let key = request.uri().path().trim_start_matches('/');
            if let Some(address) = image_address(key) {
                images.get(address, move |image| {
                    let status = if image.is_some() { 200 } else { 404 };
                    let (kind, bytes) =
                        image.map_or_else(Default::default, |it| (it.kind, it.bytes));
                    let response = Response::builder()
                        .status(status)
                        .header("Content-Type", kind)
                        .body(bytes);
                    // A server can send a kind that is no valid header.
                    responder.respond(response.unwrap_or_default());
                });
                return;
            }
            let page = Page::parse(key);
            let csp = match page {
                Some(Page::Conversation { .. }) => CONVERSATION_CSP.into(),
                Some(Page::Message { images: true, .. }) => CSP.replace("img-src data:", IMAGES),
                _ => CSP.into(),
            };
            let html = page.as_ref().and_then(|page| pages(page));
            let (status, body) = match html {
                Some(html) if matches!(page, Some(Page::Message { images: true, .. })) => {
                    (200, with_images(&html))
                }
                Some(html) => (200, html),
                None => (404, String::new()),
            };
            let mut response = Response::builder()
                .status(status)
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Referrer-Policy", "no-referrer");
            if !unprotected {
                response = response.header("Content-Security-Policy", csp);
            }
            responder.respond(
                response
                    .body(body.into_bytes())
                    .expect("static headers are valid"),
            );
        })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, PageLoadEvent::Finished) {
                let mut log = log.borrow_mut();
                // Ignore loads that a newer selection has already replaced.
                if let Some((_, at)) = log.requested.take_if(|(wanted, _)| *wanted == url) {
                    log.finished.push(at.elapsed());
                }
            }
            loaded(matches!(event, PageLoadEvent::Finished));
        });

    if !unprotected {
        builder = builder
            .with_javascript_disabled()
            // Nothing listens on the discard port, so every connection attempt fails locally.
            .with_proxy_config(ProxyConfig::Http(ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: "9".into(),
            }))
            .with_navigation_handler(|url| {
                let allowed = url.starts_with(URL_PREFIX);
                if !allowed {
                    eprintln!("blocked navigation: {url}");
                }
                allowed
            })
            .with_new_window_req_handler(|url, _| {
                eprintln!("blocked new window: {url}");
                NewWindowResponse::Deny
            })
            .with_download_started_handler(|url, _| {
                eprintln!("blocked download: {url}");
                false
            });
    }

    WebView::build(builder, window, cx)
}

#[cfg(test)]
mod tests {
    use super::{image_address, web_images, with_images};

    #[test]
    fn finds_images() {
        let found = |html: &str| -> Vec<String> {
            let found = web_images(html).into_iter();
            found.map(|(_, address)| address).collect()
        };
        assert_eq!(
            found(
                r#"<IMG alt="é" SRC="https://a.example/1.png?a=1&amp;b=2"><img src = 'HTTP://a.example/2 2.png'>
                <td background=//a.example/3.png><div style="background:url(https://a.example/4.png)">
                <p style="background-image: url(&quot;https://a.example/5.png&quot;)">
                <style>a{b:url('https://a.example/6.png')}</style>"#
            ),
            [
                "https://a.example/1.png?a=1&b=2",
                "HTTP://a.example/2%202.png",
                "https://a.example/3.png",
                "https://a.example/4.png",
                "https://a.example/5.png",
                "https://a.example/6.png",
            ]
        );
        assert!(found(
            r#"<a href="https://a.example/">https://a.example</a><img data-src="https://a.example/1">
            <img src="data:image/png;base64,//8A"><img src="cid:1">"#
        )
        .is_empty());
    }

    #[test]
    fn images_come_through_the_app() {
        let shown = with_images("<img src=\"https://é.example/a\" srcset=\"x 2x\">!");
        let address = shown.split('"').nth(1).unwrap();
        let path = address.strip_prefix("mail://message/").unwrap();
        assert_eq!(image_address(path).unwrap(), "https://é.example/a");
        assert!(shown.ends_with("data-srcset=\"x 2x\">!"));
        assert_eq!(image_address("image/zz"), None);
    }
}
