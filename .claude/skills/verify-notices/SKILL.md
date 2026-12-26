---
name: verify-notices
description: Checks with a TLA+ model that a new mail is told once, only if the user wants to hear of it, and that its notification goes when the mail was read, for every order of syncs, events, Gmail's sorting, reading elsewhere and restarts. Use after any change to notifications (app/src/macos/notify.rs), to what a sync reports as new (Outcome::new, UNSORTED in mail-core/src/mailbox/sync.rs), or to Event::NewMail.
---

# Verify notices

Gmail's history says that a mail came, and only a moment later its search says in which tab. Meanwhile the mail can be
read on a phone, a request can fail, and Lens can be closed. Tests try one order. This tries every order, in a small model of the code, `model/Notices.tla`. TLC, a
model checker, walks through all of its states.

## The rules

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `ToldOnce` | A mail is told once. | The same mail makes a sound twice. |
| `OnlyWanted` | When it is told, it is unread, in the inbox, and of the kind that the user chose. | A notification for something read already, or for advertising. |
| `GoesWhenRead` | A mail that was read has no notification. | The list of notifications is full of old mail. |
| `NotMissed` | What the user wants to hear of is told, unless it was read before. | They miss a mail. |
| `ListIsRight` | When nothing waits, the window shows what is on this Mac. | A mail read on the phone stays unread in the list. |

`TypeOK` only says that the model is well formed.

## Run it

```sh
.claude/skills/verify-notices/check.py
```

Less than half a minute. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run downloads TLC
1.7.4 to `target/model-check` and checks its checksum. The runs are in `target/verify-notices/runs`.

It says first whether the covered functions are still the ones the model describes, and then runs a table:

- `code-as-it-is…`: the model of the code. It has to hold.
- `broken-…`: one mistake each. They have to fail, which shows that each rule can.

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

- sends `Event::NewMail` from a new place,
- shows or removes a notification anywhere else, or
- changes when Lens asks for the primary tab.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. What one
   step is stands at the top of the model. Never join two of them that something else can come between.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and the
   commit. For a change in words only, steps 1 and 4 are enough.
5. Run the tests too, because the model does not know a wrong line of Rust:

   ```sh
   cargo test --locked -p app notify
   cargo test --locked -p mail-core --test engine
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

## Found and repaired

December 2026.

| Line | What was wrong | Now |
| --- | --- | --- |
| `broken-told-forgotten` | With “all mail” chosen, a mail was told, Lens was closed and opened, and Gmail then said that it belongs to the primary tab: it was told again. | `Outside::are_there` fills `told` too |
| the others | Not mistakes that Lens had. | The end of `follow`, `UNSORTED`, `is_news`, `told`, `show_outside` |

## What this does not say

A pass is about the model, within these bounds: one mail, read at most once on a phone, one restart, and 2 of the 4 questions about the tab.

Assumed:

- Gmail says within these questions where the mail belongs. If not, a mail for the primary tab is told as one of another kind, which may be not at all.
- macOS shows what it is given, and says at the start what is still there.

Left out: mail that came in the moment when Lens was closed: it can stay without a word, and no order of steps could prevent that.
The one notification for more than 3 mails, which is never taken away. The first sync, which tells nothing. The number
on the icon, clicks on a notification, muted conversations, and the permission of macOS.
