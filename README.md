# Lens

A fast Gmail client for the Mac, in Rust. It looks and works like Mail, everything has a key, and the mouse
can do it all too. Website: [lens.apps.balaj.me](https://lens.apps.balaj.me).

![Lens showing a conversation with sample mail](site/public/images/conv-light.webp)

- **UI:** [GPUI](https://www.gpui.rs/) (Zed's GPU-accelerated UI framework) via [GPUI Kit](https://gpui-kit.com) 1.1, with mail bodies in a locked-down webview.
- **Local first:** your newest mail is kept in SQLite on your Mac. There is no server.
- **All your mail:** `G` and a letter goes to Starred, Sent, Drafts, All Mail, a label, Spam or Trash.
  What is on your Mac shows at once, and older mail comes from Gmail when you get near the end.
- **Works offline:** what you change shows at once and goes to Gmail when it can be reached. `Z` takes the last change back.
- **Write:** `R` replies, `A` replies to all, `F` forwards and `C` starts a new mail, in a window of its own. Plain text, with
  files, address suggestions, your signature, and 10 seconds to take a sent mail back. Drafts are
  kept on your Mac and at Gmail.
- **Help from AI, if you want it:** with Claude Code or Codex on your Mac, `R` shows a reply in grey, and
  `Tab` takes it. `B` sums a conversation up and finds its dates, packages, amounts, numbers, places and
  tasks, to put in your calendar, track, show on a map or copy. In a search, `Tab` turns plain words
  into a search that you can still change. This is off until you turn it on in the settings, because
  what you ask about then goes to Anthropic or OpenAI. It never sends or changes mail.
- **Search:** press `/`. Results come from your Mac while you type, then Gmail adds what is not here.
  It takes Gmail's words, such as `from:`, `has:attachment` and `newer_than:7d`.
- **Many at once:** `Space` or `X`, `Shift` with the arrows, `⌘A` or `⇧X` (all from one sender) select
  conversations. One key then changes all of them, and one `Z` takes it back.
- **Mouse:** point at a conversation for its buttons, right-click for its menu, and use the toolbar, where
  each button tells its key. The side button of a mouse goes back.
- **Quieter:** `⌘U` unsubscribes from a list, after asking you. `M` mutes a conversation, so replies
  stay out of the inbox. Gmail offers no mute to other apps, so this works only while Lens runs.
- **At home on the Mac:** the toolbar, search field and sidebar of macOS, settings on `⌘,`, all commands on `⌘K`,
  all keys on `?`, a menu bar, unread mail on the Dock icon, and
  notifications that can archive or mark as read.
- **Private:** no scripts, and nothing loads from the web until you ask for a message's images.

> **Early days.** Lens reads, searches and writes mail, opens links and attached files, and archives,
> stars, labels, mutes, trashes and reports it as spam, one conversation or many. It can unsubscribe you
> from lists. You write in plain text. See the [roadmap](ROADMAP.md).

## Run

You need macOS 14 or later, Xcode, and Rust through [rustup](https://rustup.rs).

```sh
# Sample mail, no account needed
MAIL_DEMO=1 cargo run -p app

# target/Lens.app, signed with your Apple Development certificate
app/macos/bundle.sh
```

Signing keeps the login in the keychain usable after a rebuild, and notifications need the bundle.
Set `SIGN_IDENTITY` to use another certificate.

## Your own Gmail

Google reviews every app that offers Gmail access to the public, and Lens has not been through
that. So you make a sign-in client in your own Google Cloud project:

1. Create a project and turn on the Gmail API and the Pub/Sub API.
2. Set up the OAuth consent screen as *External*, and add your own address as a test user. While the
   app is in testing, Google ends the login every 7 days.
3. Create an OAuth client of type *Desktop app*, download its JSON file and save it as
   `~/.config/mail-client/oauth_client.json`. Never commit it.
4. For new mail to arrive at once, create the topic and the subscription. Without them Lens checks
   every 20 seconds.

   ```sh
   gcloud pubsub topics create gmail-inbox
   gcloud pubsub topics add-iam-policy-binding gmail-inbox --role=roles/pubsub.publisher \
       --member=serviceAccount:gmail-api-push@system.gserviceaccount.com
   gcloud pubsub subscriptions create quillbox-mac --topic=gmail-inbox \
       --ack-deadline=10 --message-retention-duration=10m --expiration-period=never
   ```

   (`quillbox-mac` is left over from an earlier name.)

Mail is stored in `~/Library/Application Support/mail-client`: the newest 200 messages of each inbox
tab with their conversations, and what you reach by scrolling, searching or going to another place.
For older mail and other places that is only who, when, the subject and the first line, until you stop
at a message. Signing out in Lens deletes it,
together with changes and mail that have not reached Gmail by then. It tries to save drafts at Gmail
first. Attached files stay at Gmail until you ask
for one. Files you only looked at or opened are deleted at the next start, and files you saved are
yours.

Settings are in `settings.json` in the same folder and stay after signing out: they are about you and
this Mac, not about the mail. So does `lens.log`, a file of at most 128 KB that says when Lens started,
what failed and where it crashed. It holds nothing from your mail, and nothing sends it anywhere.

Lens can be the default mail app (`⌘,`). An email link then opens a new mail to look at. Nothing is sent
until you say so.

## Help from AI

Choose Claude or Codex in the settings (`⌘,`), and then which login, model and effort. Lens runs the
`claude` or `codex` program that you installed and signed in to yourself, and never reads its login. If
there are several logins on this Mac, it asks nobody until you choose one, and shows whose it is.

Only four keys ask. `R`, `A` and `B` tell the subject and the last 8 messages of that conversation, with
names and dates, but no addresses in the headers, no files and no pictures. `Tab` in a search tells only
the words you typed and today's date. Mail can contain tricks aimed at an AI, so the program runs
without tools in an empty folder, and can only give text back. Lens drops numbers, amounts and addresses
that are not in the conversation, and makes the tracking links itself. A summary can still be wrong.
`cargo run -p mail-core --example suggest -- claude ~/.claude sonnet` tries it on made-up mail.

## Layout

```
app/src/     GPUI app. main.rs holds the window's state and what each key does, and mailbox.rs where
             the mail comes from
  list/      the rows, other places, search, several at once
  reading/   the open conversation: its text, links, files, summary, unsubscribing
  writing/   the editor and suggested replies
  window/    the bars, commands, keys, menus and settings
  look/      colors, sizes and movement
  macos/     what only macOS has
  samples/   sample mail and the checks that run on it
app/macos/   Info.plist, icon, bundle script
mail-core/src/  no UI. engine.rs runs everything else on threads of its own
  google/    the login, the Gmail API and its limits
  mailbox/   the copy of the mail in SQLite, sync, changes, search
  writing/   making mail, drafts, sending
  content/   HTML, pictures, files, ways to unsubscribe
  ai/        asking Claude or Codex
mail-core/examples/  fake_gmail.rs is a stand-in server, search_speed.rs times a search in 50,000
             made-up messages, list_speed.rs the lists
app/speed.sh  times the whole app with 20,000 made-up messages, or as many as you say
site/        lens.apps.balaj.me (Cloudflare Worker)
```

The stand-in for Gmail keeps everything in the folder of `MAIL_FAKE_DATABASE`, also settings and the log:
`MAIL_FAKE_GMAIL=http://127.0.0.1:PORT MAIL_FAKE_DATABASE=/tmp/fake/mail.db`. macOS shows notifications
only for an app with a certificate, outside of `/tmp`.

## Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo deny check   # brew install cargo-deny
```

The rules for Clippy are in `Cargo.toml`, with `pedantic` on. The ones that matter most here:

- No `unwrap`. Use `?`, or `expect` with why it cannot fail. Locks are taken with `hold`, so that a panic
  in one thread does not stop the others.
- No slices of text by position (`&text[a..b]`), which panic in the middle of a letter. The files that
  take mail apart may use them, and `mail-core/src/hostile.rs` feeds them what a stranger could send. New
  code that reads mail gets such a test too.
- An exception is an `#[expect(…, reason = "…")]`, which warns once it is not needed any more.
- `unsafe` says above it why it is sound.

`cargo deny` looks for known holes in the crates, licenses that do not fit, and crates from elsewhere.

`MAIL_DEMO=1 MAIL_SELFTEST=blocking MAIL_PROBE_ORIGIN=http://127.0.0.1:PORT cargo run -p app` opens a
hostile message, presses everything in it and quits. A server of yours on that port sees what got out:
nothing but four images, and only in the second half, which allows them. WebKit does not use its
blocked proxy for addresses of this Mac, so pressing links also makes a few empty connections there.

More, for people and for coding agents, are in `.claude/skills`. Each `check.py` tries every order of events on a
model of one part, such as crashes and lost answers while a mail is sent. `verify-lens/lens` drives the real window
against the made-up Gmail, `journeys` goes the same ways through it each time, and `wander` goes at random.

On GitHub, `mac.yml` runs what needs a Mac, when more than documentation or the website changed. That Mac is a
[Namespace](https://namespace.so) one and paid by the minute. `ci.yml` runs the models, `cargo deny` and the checks
of the website on Linux, on every push. `site-deploy.yml` deploys `site/` from `main` once
the repository has the variables `CLOUDFLARE_CI_ENABLED=true` and `CLOUDFLARE_ACCOUNT_ID`, and the
secret `CLOUDFLARE_API_TOKEN`.

## License

[MIT](LICENSE). Not affiliated with Google. Gmail is a trademark of Google LLC.
