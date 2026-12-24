---
name: verify-sending
description: Checks with a TLA+ model that Lens sends each mail at most once, only as asked, never loses one and never says "Sent" wrongly, for every order of crashes, lost answers, late answers and key presses. Use after any change to app/src/writing (how a draft is opened, saved and sent), mail-core/src/writing/outbox.rs, mail-core/src/writing/drafts.rs, mail-core/src/writing/sent.rs or how google/gmail.rs sends, and before you claim that a change to sending, undo, drafts or the outbox is safe.
---

# Verify sending

`mail-core/src/writing/outbox.rs` promises: “Sends mail, and never twice.” The tests in
`mail-core/tests/writing.rs` try some accidents. This tries every order of them, in a small model of the
code, `model/Sending.tla`. TLC, a model checker, walks through all of its states.

## The rules

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `NeverTwice` | Lens never sends a text that went out already, from here or from another device, unless the user was told that it may be out and sent it again. | Somebody gets the same mail twice. |
| `OnlyAsAsked` | Lens sends only what the user wants sent at that moment, in the words they saw last. | A mail goes out that was taken back, or with old words. |
| `NothingLost` | A mail leaves this Mac only if it was sent, the user said so, or another device removed it; and what the user says was not sent stays as a draft. | Written text is gone. |
| `SentMeansSent` | “Sent” is only said about a mail that went out. | The user believes that an answer is out, and it is not. |

## Run it

```sh
.claude/skills/verify-sending/check.py
```

Under a minute. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run downloads TLC
1.7.4 to `target/model-check` and checks its checksum. All else it writes is in `target/verify-sending`. What it
shares with `verify-texts` is in `../model_check.py`.

It says first whether the covered functions are still the ones the model describes, and then runs a table:

- `code-as-it-is`: the model of the code. `OnlyAsAsked` fails because of the bug under “Found, not repaired”.
- `opened-in-one-step`, also with more drafts and requests: the same without that bug. It has to hold. This is the line
  that shows a new bug.
- `phone-edits-while-sending`: without another thing that is assumed, see below. It fails.
- `broken-…`: a mistake put in on purpose, such as a claim that is not on disk before the request. Each rule
  fails in at least one of them, so each rule can fail.
- `gmail-acts-later`, `gmail-search-lags`: without what is assumed about Gmail, see below. They fail.

| Exit | Meaning |
| --- | --- |
| 0 | Everything as expected, and the code has not changed since the last sync. |
| 1 | The model says something new. |
| 2 | It could not run. |
| 3 | As expected, but covered code changed, so the model may be about code that is gone. |

`check.py --only NAME` runs one line of the table and prints the path of each failure.

## Does my change touch this?

Yes if `check.py` names a function: `covered.json` lists each one with the steps of the model that stand for
it, and the commit of the last sync. Also yes, even if it names none, if your change

- writes to the tables `drafts` or `outbox` from a new place,
- talks to Gmail about drafts from another thread, or repeats a request to send, or
- gives the user a new way to change, send, take back or throw away a mail that is on its way.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. One
   step of the model is one write to SQLite (one statement or one transaction) or one request to Gmail. If you
   put two writes in one transaction, make one step of them. If you reorder them, reorder the steps.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and
   the commit. For a change in words only (a name, a log line), steps 1 and 4 are enough.
5. Run `cargo test --locked -p mail-core --test writing` too. The model does not know a wrong SQL statement.

A new covered function goes into `covered.json` with its steps. If you repair a bug that this found: make the
repaired behaviour the only one in the model, keep the old one as a `broken-…` line, and turn its test in
`replay.rs` into a normal one in `mail-core/tests/writing.rs` that wants the right result.

## Reading a result

Read every result, also a pass, with the pstack `/statechart` skill. It tells each failure as its shortest path
in plain words, and draws how the system moves when the model is small enough. The runs are in
`target/verify-sending/runs`, each with its model and its setup.

A failure is either a bug in the code or a mistake in the model. To tell which:

1. Say each step of the path in the words of the code: which function, which statement, which request.
2. Look at the code for a condition that forbids a step. If there is one, the model lacks it: add it, with the
   name of the function. Never make a rule weaker, and never add a condition that the code does not have.
3. If every step is possible, walk the path with the real code: write it as a test in `replay.rs`, with the
   fake Gmail and one line for each step. For a crash, stop the engine and write to the database what the code
   had written until then.
4. If it happens there too, it is a bug. Tell the user the path. Do not repair it unless they asked for that. If
   it does not happen, the model is wrong until you know better.

```sh
.claude/skills/verify-sending/replay.sh                  # all, a few seconds
.claude/skills/verify-sending/replay.sh assumption_late  # one
```

It copies `replay.rs` to `mail-core/tests` while it runs. A test that passes means that the path
happens in the real code.

## Found, not repaired

`bug_opened_late` in `replay.rs` walks it with the real store and engine. Since 2892dfc, December 2026:

1. The user opens a draft, and `Mail::open_draft` reads it.
2. The window for it is made in a later turn. Only then does `Mail::fill` say with `set_open_draft` that it is open.
3. In between, `drafts::pull` finds that a phone has edited this draft, and `import` puts the new words into the same row.
4. The window shows the old words. The user sends without typing, so `save_written` saves nothing, and `send_draft` sends the row.

A mail goes out with words that the user did not see. Before that commit both were in one turn. To repair it, say that the
draft is open before it is read. Then remove `OpensLate` from the model, and make a normal test of the one in `replay.rs`.

## Found and repaired

The first run of this model found four bugs, repaired in December 2026. Each is now a `broken-…` line, and a
test in `mail-core/tests/writing.rs` that wants the right result.

| Line | What was wrong | Test |
| --- | --- | --- |
| `broken-look` | The answer to saving a draft got lost, and a phone sent it. Lens did not look among the sent mail and sent it again. | `what_a_phone_has_sent_does_not_go_out_again_…` |
| `broken-not-there` | A draft was gone at Gmail. Forgetting it and taking the mail out of the outbox were two writes, and a crash between them sent it again. | `a_mail_that_is_gone_at_gmail_comes_back_whole_or_not_at_all` |
| `broken-quiet` | The first repair of `broken-look`: found while saving an open draft, it was only noted in the draft, and Send sent it again. The model took the note for telling the user; driving the real app showed it. | `an_open_draft_that_a_phone_has_sent_says_so_when_it_is_sent` |
| `broken-settle` | “It was not sent” was two writes, and a crash between them lost the text. | `a_mail_that_was_not_sent_is_a_draft_again_or_still_unclear` |
| `broken-look-for` | A late answer about an old try was used for new words: “Sent” was said, and the new words were lost. | `new_words_are_not_taken_for_a_mail_that_went_out_before` |

## What this does not say

A pass is about the model, within these bounds: one mail, 2 texts from here and one from a phone, 2 or 3 drafts at Gmail, 2 or 3 requests to send.
Any number of crashes, lost answers, take backs and tries that end before a request.

Assumed:

- Gmail deletes a draft and sends it in one step, so one draft goes out at most once.
- Gmail acts on a request within two minutes of `outbox.asked`, or never. `find_out` relies on that. Without it
  (`gmail-acts-later`), the user can take a mail back and it still goes out; `replay.sh assumption_late` shows it.
- Gmail's search knows within seconds what a phone has just sent. Without it (`gmail-search-lags`), a mail whose
  draft was saved without an answer, and which a phone sent right then, goes out twice.
- Nobody edits the draft on a phone between Lens's last look at it and the request to send: Gmail sends a draft as it is at
  that moment. Without it (`phone-edits-while-sending`), the words from the phone go out.
- What SQLite has committed survives a crash. `run` asks for `synchronous=FULL` and `fullfsync` for this.
- The one thread “mail-outbox” does all of the sending.
- The guess in `sent::find` by recipients and text is right when it finds something.

Left out: a text that is changed and changed back while the answer to saving it is lost (it counts as new), signing out and changing the account, throwing away and bringing back, editing the draft elsewhere more than once,
attached files, `due` and the undo time (the model may send at any moment), several mails at once, and whether
anything ever gets done: these rules say that nothing bad happens, not that the mail leaves.
