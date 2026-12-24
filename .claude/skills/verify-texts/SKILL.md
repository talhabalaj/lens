---
name: verify-texts
description: Checks with a TLA+ model that an open mail shows its text once that is on this Mac, and never stays on "Getting the rest of this message" or an empty page, for every order of downloads, list reads, searches and moves of the user. Use after any change to how texts are downloaded (mail-core/src/session.rs), how the list is read or replaced (app/src/list), or when a page is loaded (load_current, receive_bodies, arrive in app/src/main.rs).
---

# Verify texts

The list of mail comes first and the texts later, on other threads. Meanwhile the window reads its list again and
again in the background. If a text arrives between such a read and its result, an old list can take the place of
one that knows better. Tests try one order. This tries every order, in a small model of the code,
`model/Texts.tla`. TLC, a model checker, walks through all of its states.

## The rules

Each is about a quiet moment, when nothing is on its way that could still change it.

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `TextIsNoticed` | If the text of the mail in front of the user is on this Mac, the window knows it. | “Getting the rest of this message” stays for good. |
| `PageHasText` | If the window says that there is a text, the page has it. | An empty mail. |
| `PageIsOfThisMail` | The text below a name is the text of that mail. | They read the mail of somebody else under this name. |
| `TextIsAskedFor` | A text that is missing was asked for, unless Gmail did not answer. | A mail that waits for something nobody gets. |

`TypeOK` only says that the model is well formed.

## Run it

```sh
.claude/skills/verify-texts/check.py
```

About a minute and a half. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run of this or of
`verify-sending` downloads TLC 1.7.4 to `target/model-check` and checks its checksum. The runs are in
`target/verify-texts/runs`.

It says first whether the covered functions are still the ones the model describes, and then runs a table:

- `code-as-it-is`: the model of the code. `PageIsOfThisMail` fails because of the bug under “Found, not repaired”.
- `results-load-their-page`, also with more changes: the same without that bug. It has to hold. This line shows a new bug.
- `as-it-was`, `after-the-first-repair`, `broken-…`: mistakes that Lens had. They have to fail, which shows that
  each rule can.

| Exit | Meaning |
| --- | --- |
| 0 | Everything as expected, and the code has not changed since the last sync. |
| 1 | The model says something new. |
| 2 | It could not run. |
| 3 | As expected, but covered code changed, so the model may be about code that is gone. |

`check.py --only NAME` runs one line of the table and prints the path of each failure.

## Does my change touch this?

Yes if `check.py` names a function: `covered.json` lists each one with the steps of the model that stand for it.
Also yes, even if it names none, if your change

- puts messages into the list in a new way, or reads them from the disk on another thread,
- sends or hears `Event::BodiesArrived`, or saves to the table `bodies`, from a new place, or
- shows a message in a new way, or loads its page at another moment.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. One step
   is one look at the database, one write to it, one event, or one turn of the window's thread. What a
   `background_spawn` finds and what the window does with it are two steps, always.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and the
   commit. For a change in words only, steps 1 and 4 are enough.
5. Run the tests of the two ends too, because the model does not know a wrong line of Rust:

   ```sh
   cargo test --locked -p app a_text_that_arrived_is_not_forgotten
   cargo test --locked -p mail-core --test engine whoever_asks_for_a_text
   ```

A new covered function goes into `covered.json` with its steps. A repaired bug becomes a word in `Mistakes` and a
`broken-…` line, and the repaired behaviour the only one without it.

## Reading a result

Read every result, also a pass, with the pstack `/statechart` skill. It tells each failure as its shortest path in
plain words.

A failure is either a bug in the code or a mistake in the model. To tell which:

1. Say each step of the path in the words of the code: which function, on which thread, what it had read by then.
2. Look for a condition in the code that forbids a step. If there is one, add it to the model with the name of the
   function. Never make a rule weaker, and never add a condition that the code does not have.
3. If every step is possible, it is a bug. Show it with a test where you can, and tell the user the path.

## Found, not repaired

Since the message shows beside the list (b1a8626, December 2026), the first result of a search does so too, while the user
still types. `Mail::look_here` puts the results into the list with `MailList::start`, and nothing calls `load_current`. So
the name, subject and buttons are of the first result, and the text and the files are of the mail that was open before. It stays so
until the user goes to a result or a sync changes something. To see it: `verify-lens`, `search-here`.

To repair it, load the page there. Then remove `results_no_page` from `code-as-it-is`, and keep it as a `broken-…` line.

## Found and repaired

In December 2026 a mail stayed on “Getting the rest of this message” while its text was on the disk. The first
repair was only the first line here. This model found the others.

| Line | What was wrong | Now |
| --- | --- | --- |
| `broken-list` | A list read before the text came took the place of the one that had heard of it. | `keep_bodies` |
| `broken-silent` | Whoever then asked for the text got no answer, because it was on the disk already. After a search this was the only way to hear of it. | `fetch_wanted` tells of it |
| `broken-asks-once` | Coming back to a mail whose page was still loaded asked for nothing. | `arrive` always asks |
| `broken-notice` | Not a mistake that Lens had: a click on a notification without loading the page. | `open_by_key` calls `arrive` |
| `broken-page` | The list heard of the text from the disk before the event came. The event was then no news, and the page stayed empty. | `load_current` compares `loaded_texts` |

## What this does not say

A pass is about the model, within these bounds: one message, 2 changes from a sync, 3 events that wait for the window.
Any number of failed downloads, searches, list reads and moves.

Assumed:

- Events reach the window in the order in which they were sent, and none is lost (`async_channel` in `mailbox::open`).
- A text that is on the disk stays there while the message does. Signing out empties the list too.
- The page finds in the database what is there when it is loaded.

Left out: other places than the inbox (they are read and shown in one turn), a conversation of which only some
texts are here, attached files, what the page looks like, bringing mail back with `Z`, and how long anything takes:
these rules are about where it ends, not when. To see the window itself, use the skill `verify-lens`.
