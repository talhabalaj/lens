# Lens: missing features and roadmap

Written 22 December 2026. What is missing, and in which order to build it.

**In short:** Lens is a fast, private way to read, search, clear and answer Gmail, in the inbox and everywhere else. You write in plain text, and it knows one account. Milestones 4 and 5 make it better than the Gmail tab.

Sizes compare the work with each other: **S** is one contained change, **M** touches several parts, **L** is a new subsystem.

## What works today

- Sign-in with Google; login in the keychain; mail in a local SQLite database, readable offline
- The newest 200 messages of each Gmail tab, sorted as Gmail sorts them, with new mail pushed at once
- Conversations with your replies and archived messages, folding, and full keyboard control
- Opening marks as read in Gmail
- Archive, star, read and unread, labels (also new ones), trash and spam, for a whole conversation, with undo of the last change
- Several conversations at once: selected by keyboard or mouse, also in search results, then changed and undone together
- Unsubscribe on ⌘U, always after asking: with one request where the sender supports it safely, otherwise on their page or by an email that you look at and send. Then it offers to clear their mail from the inbox
- Mute on M, on this Mac: replies leave the inbox again, without a notification, while Lens runs
- Changes made offline: kept on disk, shown at once, sent when Gmail can be reached
- Search on `/`: the mail on this Mac while typing, then the rest from Gmail, with Gmail's operators
- Untrusted HTML locked down: no scripts, no direct network access; images only on request, fetched without cookies
- Links open in the browser, on a click or by typing the letter that V puts on them. The real address shows on hover, and nothing opens by itself
- Pictures that come with a message show without asking, and attached files can be looked at, opened and saved (D), with a warning before programs and web pages
- Starred, Sent, Drafts, All Mail, each label, Spam and Trash on `G` and a letter. The same actions work there, and E puts mail back from Spam and Trash
- Older mail, 25 messages at a time, on getting near the end of any list. Offline, the list says that Gmail may have more
- Light and dark, layouts from 375 px up, a command list on ⌘K and all keys on ?
- Settings on ⌘,: appearance, six accents, one thing at a time or three columns, text size of the window and of messages, images, notifications, Dock icon, account, default mail app, log
- Notifications for all mail, for Primary or for none, with Archive and Mark as read. They go when the mail is read elsewhere, and mail that is already read gets none
- A menu bar, the number of unread conversations in Primary on the Dock icon, and a local log of errors and crashes without anything from the mail
- Reply, reply all, forward and new mail (R, A, F, C) in plain text, with files, address suggestions, signature and aliases
- Sending waits 10 seconds with undo; offline mail waits. A mail is never sent twice, and when it is unclear whether one was sent, Lens says so
- Drafts kept on this Mac at once and at Gmail soon after
- Suggested replies in grey from Claude or Codex on this Mac, off until turned on, with the login, model and effort in the settings
- With the same setting, on a key press only: a summary with dates, packages, amounts, numbers, places and tasks to use (B), and plain words turned into a search (Tab in the search)
- Everything by mouse too: buttons on the row under the pointer, a menu on the right button, every key hint can be clicked

## What is missing

Compared with Gmail, Mimestream (native Gmail app for Mac) and Superhuman. "Yes" means their own pages say so; "?" means the pages I could read do not say.

| Feature | Gmail | Mimestream | Superhuman | Lens | Milestone |
|---|---|---|---|---|---|
| Open links | Yes | Yes | Yes | Yes | Done |
| Archive, star, unread, label | Yes | Yes | ? | Yes | Done |
| Trash, spam | Yes | Yes | ? | Yes | Done |
| Pictures attached inside a message | Yes | ? | ? | Yes | Done |
| Open and save attachments | Yes | Yes | ? | Yes, no dragging out | Done |
| Search | Yes | Yes | ? | Yes | Done |
| Sent, Drafts, Starred, All Mail, labels | Yes | Yes | ? | Yes | Done |
| Mail older than the newest 200 per tab | Yes | Yes | ? | Yes | Done |
| Reply, reply all, forward, compose | Yes | Yes | Yes | Plain text | Done |
| Drafts, signature, address suggestions | Yes | Yes | ? | Yes | Done |
| Undo send | Yes | Yes | ? | Yes | Done |
| Select several conversations | Yes | ? | ? | Yes | Done |
| Snooze | Yes | Local only | Yes | No | 4 |
| Reminder if nobody replies | ? | ? | Yes | No | 4 |
| Send later | Yes | ? | Yes | No | 4 |
| Unsubscribe | Yes | ? | Yes | Yes | Done |
| Mute a conversation | Yes | ? | ? | Yes, while Lens runs | Done |
| Reusable text (templates, snippets) | Yes | Yes | Yes | No | 4 |
| Several accounts | Yes | Yes | ? | No | 5 |
| Settings screen, Dock badge | n/a | ? | ? | Yes | Done |
| Updates | n/a | ? | ? | No | 5 |
| Calendar invitations | Yes | Yes | Yes | No | 6 |
| Filters, vacation responder | Yes | Yes | ? | No | 6 |

Most HTML mail uses images from the web and mentions "unsubscribe"; few messages have attachments. So links and unsubscribe matter daily; attachments matter rarely, but then a lot.

## Roadmap

### 1. Act on mail
*Done when a day's inbox can be cleared without opening Gmail.*

| Item | Size | Notes |
|---|---|---|
| Open links in the browser | S | **Done.** Only on a real click. Automatic redirects stay blocked. Shows the address on hover. |
| Links by keyboard | S | **Done.** V puts a letter on every visible link. |
| Queue of changes | M | **Done.** Stored on disk, applied at once in the interface, sent when online. |
| Archive, star, unread, label | M | **Done.** Per conversation, with undo. |
| Trash and spam | S | **Done.** Gmail never deletes at once with our permission, so undo always works. |
| Create a label | S | **Done.** From the label list, by typing its name. |
| Pictures inside messages | S | **Done.** They come from Gmail, so they show without asking. |
| Open and save attachments | M | **Done.** Quick Look, open, save. Warns before opening programs. |
| Drag attachments out | S | |

No new sign-in is needed: the app already asked for `gmail.modify`, which covers changing **and sending** mail.

### 2. Find mail
*Done when any mail can be found from the keyboard.*

| Item | Size | Notes |
|---|---|---|
| Search on this Mac | M | **Built.** SQLite FTS5, results while typing. `from:`, `to:`, `subject:`, `has:attachment`, `is:unread`, `is:read`, `is:starred`, `label:`, `before:`, `after:`, `newer_than:`, `older_than:`. Other operators, such as `cc:` and `larger:`, are answered by Gmail only. |
| Search the rest in Gmail | M | **Built.** The same words go to Gmail, and its results follow the local ones. At most 25 conversations that are not on this Mac are added per search. Tried only against a stand-in for Gmail so far. |
| Other places | M | **Built.** Starred, Sent, Drafts, All Mail, Spam, Trash, each label. `G` then a letter, as in Gmail. Drafts can only be read until milestone 3. All Mail leaves drafts out. Tried only against a stand-in for Gmail so far. |
| Older mail | M | **Built.** The next 25 messages come on getting near the end of a list, the inbox tabs included. Tried only against a stand-in for Gmail so far. |
| Faster first sync | M | See "Gmail's speed limit" below. |

### 3. Write mail
*Done when replying needs no other app. This is the largest step.*

| Item | Size | Notes |
|---|---|---|
| Editor | L | **Done, plain text.** Native, not a webview: emoji, input methods, undo, paste and long text work, and nothing of a stranger's HTML gets into it. Bold, lists and links are missing. |
| Reply, reply all, forward | M | **Done.** Quotes are plain text. A forward takes the files along, but not the sender's design. |
| Outbox with undo | M | **Done.** Goes out as a draft of Gmail's, which can be sent only once, and is looked for by its Message-ID when the answer gets lost. |
| Drafts in Gmail | M | **Done.** When a draft changes in two places, both are kept. |
| Address suggestions | S | **Done.** From mail already here. |
| Suggested replies | M | **Done.** Off until turned on. `Tab` takes one, `Down` shows another. Claude answers in about 3 seconds, Codex in about 6. Tried with made-up mail only. |
| Summary with things to use | M | **Done.** `B`. Dates go to Calendar as a file, parcels of a few carriers to their page. Values that are not in the conversation are dropped. About 3 to 6 seconds. Tried with made-up mail only. |
| Search in plain words | S | **Done.** `Tab` in the search. The search it makes can be changed, and `Tab` brings your own words back. |
| Signature and aliases | S | **Done.** `gmail.modify` is enough to read them. Signatures are used as plain text. |
| Send attachments | M | **Done.** Up to 25 MB, by picker, paste or drop. |
| Send and archive | S | |

### 4. Get to zero faster
*Done when it is quicker than Gmail for a full inbox.*

| Item | Size | Notes |
|---|---|---|
| Select several | M | **Built.** Space or `X`, Shift with the arrows or J and K, `⌘A`, `⇧X` for all from this sender in the list, or the mouse. Then any action, with one undo. More than 5 conversations go to Gmail together. Tried only against a stand-in for Gmail so far, also moving many to the trash at once. |
| Unsubscribe | S | **Built.** `⌘U`, then Y. One request when the sender supports it (RFC 8058) and Gmail's checks show that the headers are really theirs. Otherwise their page, or an email that you look at and send. Tried only against made-up senders so far. |
| Snooze | M | **On this Mac only.** Gmail offers no snooze to other apps. |
| Remind if no reply | M | Same mechanism as snooze. |
| Send later | M | Found nothing for it in Gmail's API guides, so the Mac must be awake. Say so in the interface. |
| Snippets | S | |
| Mute | S | **Built, on this Mac only.** `M`; again on a result of `is:muted` to unmute. Gmail's API has no mute, so Lens takes new replies out of the inbox itself. While Lens is closed they stay in the inbox, on your phone too, until it runs again. |
| Own splits | M | Such as "People" or "GitHub", by sender or label. |
| Notification actions | S | **Archive and Mark as read done.** Reply needs milestone 3. |

### 5. Ready for every day
*Can be mixed in earlier wherever it starts to hurt.*

| Item | Size | Notes |
|---|---|---|
| Settings | M | **Done**, except for choosing your own keys. |
| Several accounts | L | Touches storage, sync and every list. Get the design right before milestone 3 grows. |
| VoiceOver and larger text | M | **Larger text done**, up to 130% for the window and 150% for messages. Settings, commands and keys have names for VoiceOver, but nobody has listened to them. The list of mail has none yet. |
| Updates and notarization | M | Only needed once others install it. |
| Menu bar, Dock badge, default mail app | S | **Done**. |
| Crash and error log, kept local | S | **Done.** `lens.log`, at most 128 KB. |
| Encrypt the database | M | Mail is protected only by the Mac's own disk encryption today. |

### 6. Later, if wanted
Calendar invitations, filters and vacation responder, print, Windows and Linux.

### Left out on purpose
- **Read receipts:** the tracking that Lens blocks in others' mail.
- **Team features and chat:** they need a server; there is none, by design.
- **AI that reads mail by itself:** no sorting, summaries or drafts in the background. AI suggests a reply, sums up or makes a search only when the user presses the key for it, with their own Claude or Codex, and only after they turned it on. Before others use Lens, check that against Google's rules for Gmail data, which may ask for a yearly security assessment, and against Anthropic's and OpenAI's rules for apps that use a plan. A model running on the Mac would avoid all of that.

## Things that limit the plan

**Google login.** The author's Google app is published, so its login no longer ends every 7 days, as it does for an app in testing. Google allows personal use by a few people you know without verification. A public release needs verification, and a security assessment if mail passes through a server.

**Gmail's speed limit.** Gmail allows 6,000 units per minute per user. Costs that matter:

| Request | Units |
|---|---|
| Message, summary / complete | 20 / 60 |
| Conversation, summary / complete | 40 / 120 |
| List of up to 500 messages | 5 |
| Archive or label one conversation | 10 |
| Trash one conversation | 20 |
| Change up to 1,000 messages together | 50 |
| One search that adds 25 conversations | up to 505 |
| The next 25 messages of a list | from 505 |
| Send | 100 |

Lens counts what it spent in the last minute. Downloads in the background wait at 4,800 units and lists of older mail at 5,500, so new mail and your own changes find room.

By these numbers, a first sync of 889 messages in 755 conversations costs about 101,000 units, so at least 17 minutes however fast the line is. Two changes should bring it to about 9:
1. Learn which conversations have more messages from cheap lists, instead of asking for all 755. Saves about 30,000.
2. After the first screen, get messages complete in one go instead of summary first. Saves up to 18,000.

Google has announced new quota tiers and prices for 1 April 2027. Check them again before then.

**Snooze has a Gmail bug.** Mimestream reports that mail snoozed in Gmail itself can stay in the inbox after another app archives it.

## Keys to reserve now

Gmail's keys wherever possible, so nothing has to be relearned.

| Key | Meaning | Today |
|---|---|---|
| E, S, L, Z | Archive, star, label, undo | Works |
| R, A, F, C | Reply, reply all, forward, compose | Works |
| Tab, Down, Esc | Take a suggested reply, see another, or none | Works |
| / | Search | Works |
| # and ! | Trash, spam | Works |
| X, M | Select, mute | Works |
| ⌘U | Unsubscribe | Works |
| B | Snooze | Free |
| G then I, S, T, D, A, L, ! or # | Inbox, Starred, Sent, Drafts, All Mail, a label, Spam, Trash | Works |
| ? | All keys | Works |
| ⌘, | Settings | Works |

Where we differ from Gmail: `⇧X` selects all from one sender, `O` unfolds everything (Gmail: opens), `U` marks unread (Gmail: back to the list), `I` downloads images. Keep these unless they get in the way.

## Small debts

- The speed of fast J/K was not measured again after conversations, the new font and images.
- Notifications were tested with the stand-in for Gmail, in a signed app and through the call that macOS makes for a click. Nobody has clicked a real one yet, or started Lens with one.
- With the largest text, a window as narrow as a phone shows fewer keys at the bottom. All of them are on ?.
- In a conversation, Select All in the Edit menu does not copy the messages. Selecting with the mouse and copying is not checked there.
- A few conversations further down Primary sit up to 14 places from where Gmail has them.
- Sending and drafts were only tested against the stand-in for Gmail, not against a real mailbox.
- Changes to mail were only tested against the stand-in for Gmail, not against a real mailbox.
- Signing out forgets which conversations are muted.
- When a conversation is only partly in the trash, a star or unread set from Trash goes to the part that is not.
- Older mail and other places start over when Gmail no longer knows what changed since the last sync, such as after a long time offline.
- Undo reaches one change back, and not past quitting.
- Search finds the start of a word, not its middle. In Chinese, Japanese and Thai, which have no spaces, that misses matches inside a sentence.
- The Pub/Sub subscription is still called `quillbox-mac`, from an earlier name.

## Sources

- Gmail API: [quotas](https://developers.google.com/workspace/gmail/api/guides/quotas), [permissions](https://developers.google.com/workspace/gmail/api/auth/scopes), [sending](https://developers.google.com/workspace/gmail/api/guides/sending), [threads](https://developers.google.com/workspace/gmail/api/guides/threads), [labels](https://developers.google.com/workspace/gmail/api/guides/labels), [verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification)
- Gmail: [keyboard shortcuts](https://support.google.com/mail/answer/6594?hl=en&co=GENIE.Platform%3DDesktop), [search operators](https://support.google.com/mail/answer/7190?hl=en)
- Mimestream: [features](https://mimestream.com/), [snooze](https://mimestream.com/help/user-guide/snoozing), [releases](https://mimestream.com/releases) (read in part)
- Superhuman: [features](https://superhuman.com/mail) (its help pages could not be read)
- [RFC 8058, one-click unsubscribe](https://www.rfc-editor.org/rfc/rfc8058.html)
