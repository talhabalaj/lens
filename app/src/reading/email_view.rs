//! The webview that shows an email body, locked down for untrusted HTML.
//!
//! Layers:
//! - page JavaScript is off in WebKit;
//! - a CSP response header blocks every load except inline styles, `data:` images, pictures that
//!   came with the same message and, if the user wants them, images that the app downloads;
//! - `<link>` and `<meta http-equiv>` are renamed before WebKit reads them;
//! - all network traffic goes to a proxy that does not exist, because WebKit opens connections
//!   for `<link rel=preconnect>` and for navigations it has not been allowed to make yet, and
//!   neither CSP nor the navigation handler stops those (macOS 14+);
//! - a navigation handler lets through only the page that the app asked for (`Gate`), so links,
//!   forms and meta refresh lead nowhere. Links open in the browser instead, see `links`.
//!
//! What the app itself runs in the page (`evaluate_script`) works although the scripts of the page
//! are off. A sender can still name elements so that they hide parts of `document`, which is why
//! `OURS` takes the functions from where no name reaches.

#![expect(
    clippy::string_slice,
    reason = "the places come from the same text, and a test tries hostile ones"
)]

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui_kit::{App, Window};
use gpui_webview::WebView;
use mail_core::{File, Hold as _, Image};
use wry::{
    BackgroundThrottlingPolicy, NewWindowResponse, PageLoadEvent, ProxyConfig, ProxyEndpoint,
    WebViewBuilder, http::Response,
};

use crate::{accent, lens::initials, links::Link, mailbox::Sources, tokens::Palette};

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

/// What a message may load. The pictures in it come from Gmail, like the message, so they show
/// without asking. The address ends with the message, so that none can ask for those of another.
fn message_csp(key: &str, images: bool) -> String {
    let mut sources = "img-src data:".to_owned();
    if is_plain(key) {
        sources += &format!(" {URL_PREFIX}{PICTURE_PATH}{key}/");
    }
    if images {
        sources += &IMAGES[IMAGES.find(" mail:").expect("it names the app")..];
    }
    CSP.replace("img-src data:", &sources)
}

/// Nothing that means something in an address or a header. Ids from Gmail are like this.
fn is_plain(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

const PICTURE_PATH: &str = "picture/";

/// HTML whose `cid:` addresses lead to the pictures that are attached to this message.
pub fn with_pictures(html: &str, key: &str, files: &[File]) -> String {
    let mut shown = String::with_capacity(html.len());
    let mut at = 0;
    for (range, name) in mail_core::places_of_pictures(html) {
        let is_it = |file: &&File| file.shown_as.as_ref() == Some(&name);
        if let Some(file) = files.iter().find(is_it) {
            shown += &html[at..range.start];
            shown += &format!("{URL_PREFIX}{PICTURE_PATH}{key}/{}", file.part);
            at = range.end;
        }
    }
    shown + &html[at..]
}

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

/// What the app says floats over the end of the page, so that ends further up.
const TEXT_STYLE: &str = "
html{padding-bottom:24px}
:root{color-scheme:light dark}
body{margin:0;padding:22px 24px 48px;max-width:640px;font:15px/24px -apple-system,sans-serif;color:var(--text);background:var(--raised);overflow-wrap:anywhere}
p{margin:0 0 16px}a{color:inherit}
@media(max-width:560px){body{padding:20px 24px 40px}}
";

/// Plain text, styled to match the app.
pub fn text_page(text: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><style>{}{TEXT_STYLE}</style>{}",
        page_colors(),
        paragraphs(text)
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

fn paragraphs(text: &str) -> String {
    text.replace("\r\n", "\n")
        .split("\n\n")
        .map(|p| format!("<p>{}</p>", with_links(p).replace('\n', "<br>")))
        .collect()
}

/// Plain text as HTML, with links where it has web addresses.
fn with_links(text: &str) -> String {
    let mut html = String::new();
    let mut rest = text;
    let begins = |rest: &str| {
        let mut places = rest.match_indices("http").map(|(at, _)| at);
        places.find(|at| {
            let after = &rest[at + 4..];
            after.starts_with("://") || after.starts_with("s://")
        })
    };
    while let Some(at) = begins(rest) {
        let ends = |c: char| c.is_whitespace() || c.is_control() || "<>\"“”«»".contains(c);
        let address = &rest[at..];
        let mut address = &address[..address.find(ends).unwrap_or(address.len())];
        let count = |sign| address.matches(sign).count();
        let mut too_many = count(')').saturating_sub(count('('));
        // What follows an address in a sentence is not part of it.
        while let Some(last) = address.chars().last()
            && (".,;:!?'*_]}’".contains(last) || last == ')' && too_many > 0)
        {
            too_many -= usize::from(last == ')');
            address = &address[..address.len() - last.len_utf8()];
        }
        html += &escape(&rest[..at]);
        let shown = escape(address);
        html += &match Link::new(address) {
            Some(_) => format!("<a href=\"{shown}\">{shown}</a>"),
            None => shown,
        };
        rest = &rest[at + address.len()..];
    }
    html + &escape(rest)
}

/// A message on the page of its conversation.
pub struct Shown {
    pub key: String,
    pub sender: String,
    pub subject: String,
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
html{padding-bottom:72px;background:var(--well)}
:root{color-scheme:light dark}
body{margin:0;font:14px/20px -apple-system,sans-serif;color:var(--text);background:var(--well);overflow-wrap:anywhere}
summary{list-style:none;display:grid;grid-template-columns:32px minmax(0,1fr) auto;column-gap:11px;align-items:baseline;padding:11px 20px;cursor:default;-webkit-user-select:none}
summary::-webkit-details-marker{display:none}
summary:hover{background:var(--hover)}
summary:focus-visible{outline:0}
.part,.more:not([open]){margin:8px;background:var(--raised);border-radius:10px;overflow:hidden}
.part:has(>.at),.more:not([open]):has(>.at){box-shadow:0 0 0 1.5px var(--accent)}
summary{scroll-margin-top:8px}
.face{grid-row:1/3;align-self:start;margin-top:2px;width:32px;height:32px;border-radius:50%;background:var(--face);color:#fff;font-size:13px;font-weight:600;line-height:32px;text-align:center}
.who{font-weight:600;font-size:14px}
.who,.about,.peek,.subject{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.about,.peek,.subject{grid-column:2/-1;font-size:13px;line-height:19px}
.about,.peek,time{color:var(--muted)}
.about,.subject,.full,[open]>summary>.peek,[open]>summary>.short{display:none}
time{font-size:12px}
[open]>summary>.about,[open]>summary>.subject,[open]>summary>.full{display:block}
[open]>summary{padding:16px 20px 0}[open]>summary>.face{grid-row:1/4}
[open]>summary:hover{background:none}
[open]>summary::after{content:'';grid-column:1/-1;height:1px;margin:14px -20px 0 0;background:var(--edge)}
.more>summary{display:block;color:var(--accent);font-weight:600;font-size:13px;text-align:center}
.more[open]>summary{display:none}
.files,.text{padding:0 20px}
.files{padding-top:12px;font-size:13px;color:var(--soft)}
.text{padding-top:16px;padding-bottom:12px;font-size:15px;line-height:24px}
.text p{max-width:640px;margin:0 0 12px}.text a{color:inherit}
.missing{display:flex;justify-content:center;align-items:center;gap:8px;height:110px;font-size:15px;color:var(--muted)}
.missing svg{width:16px;height:16px;stroke:currentColor;stroke-width:1.8;stroke-linecap:round;animation:turn 1s steps(8) infinite}
@keyframes turn{to{transform:rotate(1turn)}}
@media(prefers-reduced-motion:reduce){.missing svg{animation:none}}
iframe{display:block;width:100%;height:160px;border:0;background:#fff;color-scheme:light}
.files+iframe{margin-top:12px}
@media(max-width:560px){summary,[open]>summary{padding-left:14px;padding-right:14px}[open]>summary::after{margin-right:-14px}.files,.text{padding-left:14px;padding-right:14px}}
";

/// Those of the window, so that a page of ours looks like a part of it.
fn page_colors() -> String {
    let colors = |palette: &Palette, muted: u32, accent: u32| {
        format!(
            "--well:#{:06x};--raised:#{:06x};--hover:#{:06x};--edge:#{:06x};--text:#{:06x};\
             --soft:#{:06x};--face:#{:06x};--muted:#{muted:06x};--accent:#{accent:06x}",
            palette.well,
            palette.raised,
            palette.hover,
            palette.well_line,
            palette.text,
            palette.text_soft,
            palette.face,
        )
    };
    // In the light theme the usual ones are too faint there.
    let (light, dark) = (accent::palette(false), accent::palette(true));
    format!(
        ":root{{{}}}@media(prefers-color-scheme:dark){{:root{{{}}}}}",
        colors(&light, light.text_soft, light.accent_hover),
        colors(&dark, dark.muted, dark.accent),
    )
}

/// The turning spokes of macOS, each a little fainter than the one after it.
fn spinner() -> String {
    let spokes = (0..8).map(|at| {
        let (turn, strength) = (at * 45, 0.15 + f64::from(at) * 0.12);
        format!("<path d=\"M8 1.2v3.2\" opacity={strength:.2} transform=\"rotate({turn} 8 8)\"/>")
    });
    let spokes = spokes.collect::<String>();
    format!("<svg viewBox=\"0 0 16 16\" aria-hidden=true>{spokes}</svg>")
}

fn frame_source(page: &Page) -> String {
    format!("src=\"{}\"", escape(&page.url()))
}

/// All messages of a conversation, oldest first, each on a card. Folding needs no script: the page is
/// made of `details` elements.
pub fn conversation_page(parts: &[Shown], unfold_from: usize, images: bool) -> String {
    let unfold_from = unfold_from.min(parts.len().saturating_sub(1));
    let show = |(ix, part): (usize, &Shown)| {
        let body = match &part.body {
            Body::Html => format!(
                "<iframe sandbox=allow-same-origin title=Message {}></iframe>",
                frame_source(&Page::Message {
                    key: part.key.clone(),
                    images
                })
            ),
            Body::Text(text) => format!("<div class=text dir=auto>{}</div>", paragraphs(text)),
            Body::Missing => format!("<div class=missing>{}Loading…</div>", spinner()),
        };
        let files = match part.files.as_str() {
            "" => String::new(),
            files => format!("<div class=files>Attached: {}</div>", escape(files)),
        };
        format!(
            "<details class=part{}><summary{}><span class=face aria-hidden=true>{}</span>\
             <span class=who>{}</span><time class=short>{}</time><time class=full>{}</time>\
             <span class=subject dir=auto>{}</span><span class=about>{}</span>\
             <span class=peek dir=auto>{}</span></summary>{files}{body}</details>",
            if ix >= unfold_from { " open" } else { "" },
            if ix == unfold_from { " class=at" } else { "" },
            escape(&initials(&part.sender)),
            escape(&part.sender),
            escape(&part.time),
            escape(&part.full_time),
            escape(&part.subject),
            escape(&part.about),
            escape(&part.snippet),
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
        page_colors(),
        rows.concat()
    )
}

/// Gives each frame the height of its message. The app runs these in the page of a conversation;
/// scripts in the page itself stay off.
const FIT: &str = "
    const fit = frame => {
        const page = frame.contentDocument && get(frame.contentDocument, 'documentElement');
        if (!page || !frame.clientWidth) return;
        const at = scrollY;
        // Room for what floats over the end of a page, which here is the page around it.
        page.style.setProperty('padding-bottom', '0', 'important');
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
                if (!page || !get(page, 'body') || get(page, 'URL') === 'about:blank') continue;
                const loaded = [...get(page, 'images')].filter(image => image.complete).length;
                const state = get(page, 'readyState') + loaded + get(page, 'URL');
                if (state !== frame.state) fit(frame);
                frame.state = state;
            }
        }, 80);
    };
";

/// For when a page starts to arrive.
pub fn follow_frames() -> String {
    format!("(() => {{ {OURS} {FIT} follow(); }})()")
}

/// For when everything is here. Frames still follow the width of the window.
pub fn fit_frames() -> String {
    format!(
        "(() => {{ {OURS} {FIT}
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
        "(() => {{ {OURS} {FIT}
            for (const frame of frames())
                if (frame.src.includes('/part/')) frame.src = frame.src.replace('/part/', '/full/');
            follow();
            setTimeout(() => clearInterval(self.following), 60000);
        }})()"
    )
}

pub fn has_web_images(html: &str) -> bool {
    !mail_core::web_images(html).is_empty()
}

/// The message with its images coming through the app.
fn with_images(html: &str) -> String {
    let mut shown = String::with_capacity(html.len() * 2);
    let mut at = 0;
    for (range, address) in mail_core::web_images(html) {
        shown += &html[at..range.start];
        shown += &web_image_url(&address);
        at = range.end;
    }
    shown += &html[at..];
    // These are other sizes of an image that is also there without a choice.
    shown.replace("srcset=", "data-srcset=")
}

const IMAGE_PATH: &str = "image/";

/// Where the app has an image from the web.
pub fn web_image_url(address: &str) -> String {
    let code: String = address.bytes().map(|byte| format!("{byte:02x}")).collect();
    format!("{URL_PREFIX}{IMAGE_PATH}{code}")
}

fn image_address(path: &str) -> Option<String> {
    let code = path.strip_prefix(IMAGE_PATH)?;
    let byte = |at| u8::from_str_radix(code.get(at..at + 2)?, 16).ok();
    let bytes: Option<Vec<u8>> = (0..code.len()).step_by(2).map(byte).collect();
    String::from_utf8(bytes?).ok()
}

/// Functions for the scripts below that no element of a message can stand in for.
const OURS: &str = "
    const doc = Document.prototype, all = (page, what) => [...doc.querySelectorAll.call(page, what)];
    const get = (page, name) => Object.getOwnPropertyDescriptor(doc, name).get.call(page);
    const address = link => (link.getAttribute('href') ?? link.getAttribute('xlink:href') ?? '')
        .replace(/[\\0-\\x1f\\x7f]/g, '');
";

/// The address of the link at this point of the view, as the sender wrote it, or nothing. Looks
/// into the frames of a conversation, where WebKit runs no script and so no listener either.
pub fn link_at(x: f32, y: f32) -> String {
    format!(
        "(() => {{ {OURS}
            const look = (page, x, y) => {{
                const it = page && doc.elementFromPoint.call(page, x, y);
                if (!it) return '';
                if (it.localName === 'iframe') {{
                    const box = it.getBoundingClientRect();
                    return look(it.contentDocument, x - box.left, y - box.top);
                }}
                const link = Element.prototype.closest.call(it, 'a, area');
                return link ? address(link) : '';
            }};
            return look(document, {x}, {y});
        }})()"
    )
}

/// Where a link is on the screen, if it is there.
const PLACE: &str = "
    const place = ([link, frame]) => {
        const seen = { opacityProperty: true, visibilityProperty: true };
        if (Element.prototype.checkVisibility.call(link, seen) === false) return;
        const around = frame?.getBoundingClientRect();
        if (frame && !around.width) return;
        const left = around?.left ?? 0, top = around?.top ?? 0;
        const box = [link, ...Element.prototype.querySelectorAll.call(link, '*')]
            .flatMap(it => [...Element.prototype.getClientRects.call(it)])
            .find(it => it.width > 1 && it.height > 1 &&
                it.bottom + top > 4 && it.top + top < innerHeight - 4 &&
                it.right + left > 4 && it.left + left < innerWidth - 4);
        return box && [Math.max(box.left + left, 0) + scrollX, Math.max(box.top + top, 0) + scrollY];
    };
";

/// The links on the screen: a line for each, with its number and address. The page keeps them, for
/// `letter_links`.
pub fn find_links() -> String {
    format!(
        "(() => {{ {OURS} {PLACE}
            const links = all(document, 'a').map(link => [link]);
            for (const frame of all(document, 'iframe'))
                if (frame.contentDocument)
                    links.push(...all(frame.contentDocument, 'a').map(link => [link, frame]));
            const found = links.filter(it => address(it[0]) && place(it));
            self[Symbol.for('lens links')] = found;
            return found.map(([link], ix) => ix + ' ' + address(link)).join('\\n');
        }})()"
    )
}

/// Puts letters on the links with these numbers, and takes away the ones from before. They are
/// above everything in the page, and out of reach of its styles.
pub fn letter_links(letters: &[(&str, usize)]) -> String {
    let letters: String = letters
        .iter()
        .map(|(code, ix)| format!("['{code}',{ix}],"))
        .collect();
    let palette = accent::palette(false);
    let (accent, text) = (palette.accent, palette.on_accent);
    format!(
        "(() => {{ {OURS} {PLACE}
            const kept = Symbol.for('lens letters');
            clearInterval(self[kept]?.moving);
            self[kept]?.host.remove();
            self[kept] = undefined;
            const letters = [{letters}];
            if (!letters.length) return;
            const make = name => doc.createElement.call(document, name);
            const host = make('div');
            host.popover = 'manual';
            const style = {{ all: 'initial', position: 'absolute', inset: '0 auto auto 0', margin: '0',
                padding: '0', border: '0', background: 'none', overflow: 'visible', width: '0', height: '0' }};
            for (const name in style) host.style.setProperty(name, style[name], 'important');
            const inside = host.attachShadow({{ mode: 'closed' }});
            const look = make('style');
            look.textContent = `b{{position:absolute;padding:0 5px;border-radius:3px;background:#{accent:06x};
                color:#{text:06x};font:700 12px/17px -apple-system,sans-serif;text-transform:uppercase;
                white-space:nowrap;box-shadow:0 0 0 1px #fff,0 1px 4px #0006}}b.off{{display:none}}`;
            inside.append(look);
            const links = self[Symbol.for('lens links')] ?? [];
            const shown = letters.map(([code, ix]) => {{
                const letter = make('b');
                letter.textContent = code;
                inside.append(letter);
                return [code, letter, links[ix]];
            }});
            // The page can still move, such as when an image arrives. A letter must never be on
            // another link than its own.
            const move = () => {{
                for (const [, letter, link] of shown) {{
                    const at = link && place(link);
                    letter.style.visibility = at ? '' : 'hidden';
                    if (!at) continue;
                    const right = scrollX + innerWidth - 40;
                    letter.style.left = Math.min(Math.max(at[0] - 12, scrollX + 2), right) + 'px';
                    letter.style.top = Math.max(at[1] - 14, scrollY + 2) + 'px';
                }}
            }};
            move();
            get(document, 'documentElement').append(host);
            host.showPopover();
            self[kept] = {{ host, shown, moving: setInterval(move, 50) }};
        }})()"
    )
}

/// Leaves only the letters that can still be meant after these. Takes nothing but plain letters.
pub fn dim_letters(typed: &str) -> String {
    format!(
        "for (const [code, letter] of self[Symbol.for('lens letters')]?.shown ?? []) {{
            letter.className = code.startsWith('{typed}') ? '' : 'off';
        }}"
    )
}

/// Whether some of the page is selected.
pub fn selected() -> String {
    format!(
        "(() => {{ {OURS}
            return [self, ...all(document, 'iframe').map(it => it.contentWindow)]
                .some(it => String(it?.getSelection() ?? ''));
        }})()"
    )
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

/// Renames the tags that act as soon as they are read: `<link>`, which can have WebKit connect to a
/// server, and `<meta http-equiv>`, which can load another page. The other layers stop both too,
/// except that WebKit goes around the proxy for addresses of this Mac. `<basefont>` can be in the
/// same places and does nothing.
fn without_actions(html: &str) -> String {
    // The same length, so places in one are places in the other.
    let lower = html.to_ascii_lowercase();
    let mut kept = String::with_capacity(html.len());
    let mut at = 0;
    for (start, _) in lower.match_indices('<') {
        let rest = &lower[start..];
        // Too much rather than too little: up to the next one, wherever this one ends.
        let acts = |rest: &str| {
            let end = rest.find("<meta").unwrap_or(rest.len());
            rest[..end].contains("http-equiv")
        };
        if rest.starts_with("<link") || rest.strip_prefix("<meta").is_some_and(acts) {
            kept += &html[at..start];
            kept += "<basefont";
            at = start + "<link".len();
        }
    }
    kept + &html[at..]
}

/// Sender HTML as it came, after defaults for mail that brings no style of its own.
/// `:where` lets any rule of the sender's win.
pub fn html_page(html: &str) -> String {
    format!(
        "<!doctype html><meta charset=utf-8><style>
html{{padding-bottom:40px}}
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

/// Knows which page the app asked for. WebKit may load that one and nothing else.
#[derive(Clone, Default)]
pub struct Gate(Arc<Mutex<Asked>>);

#[derive(Default)]
struct Asked {
    url: String,
    at: Option<Instant>,
    /// The page of a conversation, once it is there. It names the messages in its frames.
    frames: Option<String>,
    /// The user wants to see the images from the web.
    images: bool,
}

/// WebKit asks right after the app does.
const LOADING: Duration = Duration::from_secs(1);

impl Gate {
    /// Only this page from now on. Returns its address.
    pub fn open(&self, page: &Page) -> String {
        let url = page.url();
        let (Page::Message { images, .. } | Page::Conversation { images, .. }) = page;
        *self.0.hold() = Asked {
            url: url.clone(),
            at: Some(Instant::now()),
            frames: None,
            images: *images,
        };
        url
    }

    /// Lets the messages in this page load too, if it is the one that the app asked for.
    fn serves(&self, page: &Page, html: &str) {
        let mut asked = self.0.hold();
        if matches!(page, Page::Conversation { .. }) && page.url() == asked.url {
            asked.frames = Some(html.into());
        }
    }

    /// The user asked for them while the page was already here.
    pub fn allow_images(&self) {
        self.0.hold().images = true;
    }

    fn allows_images(&self) -> bool {
        self.0.hold().images
    }

    fn lets(&self, url: &str) -> bool {
        let asked = self.0.hold();
        let (page, place) = match url.split_once('#') {
            Some((page, _)) => (page, true),
            None => (url, false),
        };
        if page == asked.url {
            // Not later: a message can ask to be loaded again, over and over.
            return place || asked.at.is_some_and(|at| at.elapsed() < LOADING);
        }
        let page = page.strip_prefix(URL_PREFIX).and_then(Page::parse);
        let (Some(Page::Message { key, images }), Some(frames)) = (page, &asked.frames) else {
            return false;
        };
        // A frame cannot be told from the page here, but only our own page has any, and what is in
        // them cannot navigate by itself.
        let is_in = |images| {
            let key = key.clone();
            frames.contains(&frame_source(&Page::Message { key, images }))
        };
        (!images || asked.images) && (is_in(true) || is_in(false))
    }
}

/// Control run for the blocking test: turns all protections off so the fixture can prove
/// it would phone home. Never available in release builds.
pub fn unsafe_control() -> bool {
    cfg!(debug_assertions) && std::env::var_os("MAIL_UNSAFE_CONTROL").is_some()
}

fn show_image(responder: wry::RequestAsyncResponder) -> impl FnOnce(Option<Image>) + Send {
    move |image| {
        let status = if image.is_some() { 200 } else { 404 };
        let (kind, bytes) = image.map_or_else(Default::default, |it| (it.kind, it.bytes));
        let response = Response::builder()
            .status(status)
            .header("Content-Type", kind)
            .body(bytes);
        // A server can send a kind that is no valid header.
        responder.respond(response.unwrap_or_default());
    }
}

pub fn build(
    Sources {
        pages,
        pictures,
        images,
    }: Sources,
    log: Rc<RefCell<LoadLog>>,
    gate: Gate,
    loaded: impl Fn(bool) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> wry::Result<WebView> {
    let unprotected = unsafe_control();

    let may_load = gate.clone();
    let mut builder = WebViewBuilder::new()
        .with_incognito(true)
        .with_devtools(false)
        // Messages load while the view is hidden. Suspended, WebKit may never paint the first.
        .with_background_throttling(BackgroundThrottlingPolicy::Disabled)
        .with_background_color((255, 255, 255, 255))
        .with_asynchronous_custom_protocol("mail".into(), move |_, request, responder| {
            let key = request.uri().path().trim_start_matches('/');
            if key.starts_with(IMAGE_PATH) {
                let show = show_image(responder);
                match image_address(key).filter(|_| may_load.allows_images()) {
                    Some(address) => images.get(address, show),
                    None => show(None),
                }
                return;
            }
            if let Some(path) = key.strip_prefix(PICTURE_PATH) {
                let show = show_image(responder);
                match path.split_once('/') {
                    Some((key, part)) => pictures(key, part, Box::new(show)),
                    None => show(None),
                }
                return;
            }
            let page = Page::parse(key);
            let csp = match page {
                Some(Page::Conversation { .. }) => CONVERSATION_CSP.into(),
                Some(Page::Message { ref key, images }) => message_csp(key, images),
                None => CSP.into(),
            };
            let html = page.as_ref().and_then(|page| pages(page));
            if let (Some(page), Some(html)) = (&page, &html) {
                may_load.serves(page, html);
            }
            let (status, body) = match (html, &page) {
                (Some(html), Some(Page::Message { images, .. })) if !unprotected => {
                    let html = without_actions(&html);
                    (200, if *images { with_images(&html) } else { html })
                }
                (Some(html), _) => (200, html),
                (None, _) => (404, String::new()),
            };
            let mut response = Response::builder()
                .status(status)
                .header("Content-Type", "text/html; charset=utf-8")
                .header("Referrer-Policy", "no-referrer")
                .header("X-DNS-Prefetch-Control", "off");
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

    #[cfg(target_os = "macos")]
    {
        // Pressing a link hard would load its page, outside this view and its proxy.
        builder = wry::WebViewBuilderExtDarwin::with_allow_link_preview(builder, false);
    }

    if !unprotected {
        builder = builder
            .with_javascript_disabled()
            // Nothing listens on the discard port, so every connection attempt fails locally.
            .with_proxy_config(ProxyConfig::Http(ProxyEndpoint {
                host: "127.0.0.1".into(),
                port: "9".into(),
            }))
            .with_navigation_handler(move |url| {
                let allowed = gate.lets(&url);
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
    use super::*;

    #[test]
    fn finds_images() {
        let found = |html: &str| -> Vec<String> {
            let found = mail_core::web_images(html).into_iter();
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

    #[test]
    fn pictures_come_from_the_same_message() {
        let file = |part: &str, name: &str| File {
            part: part.into(),
            shown_as: Some(name.into()),
            ..File::default()
        };
        let files = [file("0.1", "logo"), file("2", "photo")];
        assert_eq!(
            with_pictures(
                "<img src=cid:photo><img src='cid:logo'>cid:<img src=cid:x>",
                "a1",
                &files
            ),
            "<img src=mail://message/picture/a1/2><img src='mail://message/picture/a1/0.1'>cid:<img src=cid:x>"
        );
        let csp = message_csp("a1", false);
        assert!(
            csp.contains("img-src data: mail://message/picture/a1/;"),
            "{csp}"
        );
        assert!(message_csp("a1", true).contains("/a1/ mail://message/image/;"));
        for strange in ["", "a b", "a;script-src *", "../a"] {
            assert!(
                message_csp(strange, false).contains("img-src data:;"),
                "{strange}"
            );
        }
    }

    #[test]
    fn only_the_page_that_was_asked_for_loads() {
        let gate = Gate::default();
        let part = |key: &str, images| Page::Message {
            key: key.into(),
            images,
        };
        let image = "mail://message/image/68747470733a2f2f612e6578616d706c652f";
        assert!(!gate.lets(&part("1", false).url()));
        let url = gate.open(&part("1", false));
        assert!(gate.lets(&url) && gate.lets(&format!("{url}#place")));
        assert!(!gate.allows_images());
        let conversation = Page::Conversation {
            key: "1".into(),
            unfold_from: 0,
            images: true,
        };
        for other in [
            part("1", true).url(),
            part("2", false).url(),
            conversation.url(),
            image.into(),
            "https://a.example/".into(),
            "about:blank".into(),
            "about:srcdoc".into(),
            "file:///etc/passwd".into(),
            "javascript:1".into(),
        ] {
            assert!(!gate.lets(&other), "{other}");
        }
        // Later the same address can only be the message loading itself again.
        gate.0.lock().unwrap().at = None;
        assert!(!gate.lets(&url) && gate.lets(&format!("{url}#place")));

        let conversation = Page::Conversation {
            key: "1".into(),
            unfold_from: 0,
            images: false,
        };
        let url = gate.open(&conversation);
        assert!(gate.lets(&url) && !gate.lets(&part("2", false).url()));
        let shown = |key: &str| Shown {
            key: key.into(),
            sender: String::new(),
            subject: String::new(),
            about: String::new(),
            files: String::new(),
            snippet: String::new(),
            time: String::new(),
            full_time: String::new(),
            body: Body::Html,
        };
        let html = conversation_page(&[shown("1"), shown("2")], 0, false);
        gate.serves(&part("2", false), &html);
        assert!(!gate.lets(&part("2", false).url()));
        gate.serves(&conversation, &html);
        assert!(gate.lets(&part("2", false).url()) && gate.lets(&part("1", false).url()));
        // What a link in one of them could name.
        for other in ["3", "relative", "", "2\""] {
            assert!(!gate.lets(&part(other, false).url()), "{other}");
        }
        assert!(!gate.lets(&part("2", true).url()) && !gate.lets(image));
        gate.allow_images();
        assert!(gate.lets(&part("2", true).url()) && !gate.lets(image));
        gate.open(&part("1", false));
        assert!(!gate.allows_images());
    }

    #[test]
    fn nothing_acts_when_it_is_read() {
        let html = "<!doctype html><META name=viewport><meta name=\"color-scheme\" content=dark>\
            <LINK rel=preconnect href=//a.example>\
            <meta content='1;>url=//a.example' HTTP-Equiv=refresh><p>é &lt;link</p>";
        assert_eq!(
            without_actions(html),
            "<!doctype html><META name=viewport><meta name=\"color-scheme\" content=dark>\
            <basefont rel=preconnect href=//a.example>\
            <basefont content='1;>url=//a.example' HTTP-Equiv=refresh><p>é &lt;link</p>"
        );
    }

    #[test]
    fn plain_text_has_links() {
        let link = |address: &str| format!("<a href=\"{address}\">{address}</a>");
        assert_eq!(
            with_links("See https://a.example/x?a=1&b=\"2, (http://b.example/a_(c)). <b>"),
            format!(
                "See {}&quot;2, ({}). &lt;b>",
                link("https://a.example/x?a=1&amp;b="),
                link("http://b.example/a_(c)")
            )
        );
        for text in ["https://", "a.example javascript:alert(1)", "file:///x"] {
            assert_eq!(with_links(text), text);
        }
    }

    fn file(part: usize, name: &str) -> File {
        File {
            part: part.to_string(),
            shown_as: Some(name.into()),
            ..File::default()
        }
    }

    #[test]
    fn a_picture_inside_the_name_of_another_does_no_harm() {
        assert_eq!(
            with_pictures(
                "<img src=cid:=cid:x>",
                "a1",
                &[file(1, "=cid:x"), file(2, "x")]
            ),
            "<img src=mail://message/picture/a1/1>"
        );
    }

    #[test]
    fn takes_anything_apart() {
        crate::hostile::each(|text| {
            // The sender names the files too, so every name can lead to one.
            let names = mail_core::places_of_pictures(text).into_iter().enumerate();
            let files: Vec<_> = names.map(|(ix, (_, name))| file(ix, &name)).collect();
            with_pictures(text, "a1", &files);
            with_images(text);
            with_links(text);
            without_actions(text);
        });
    }

    #[test]
    fn a_long_mail_takes_no_longer_than_it_should() {
        crate::hostile::long(|text| {
            with_pictures(text, "a1", &[]);
            with_images(text);
            with_links(text);
            without_actions(text);
        });
    }
}
