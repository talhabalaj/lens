---
name: verify-changes
description: Checks with a TLA+ model that what the user does to mail (archive, star, read, label, undo) reaches Gmail, and that this Mac and Gmail agree in the end, for every order of syncs, changes on a phone, lost answers, refusals and crashes. Use after any change to how changes are kept, sent or undone (mail-core/src/mailbox/changes.rs), to the sync (sync.rs), or to who saves an answer of Gmail (store.rs save_from, places.rs, search.rs ask_gmail).
---

# Verify changes

What the user does to mail takes effect here at once and goes to Gmail later. Meanwhile a sync brings what happened on
a phone, other threads bring whole conversations that may be a moment old, and Lens can be closed. Tests try one order. This tries every order, in a small model of the code, `model/Changes.tla`. TLC, a
model checker, walks through all of its states.

## The rules

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `SameAsGmail` | When nothing waits, a mail has the same label here as at Gmail. | An archived mail stays in the inbox here, or a mail is missing. |
| `WishCounts` | What the user did last, or took back, is what Gmail has in the end. | A star that is only on this Mac. |
| `WishStays` | It never looks undone in the meantime. | An archived mail comes back for a moment. |
| `CanGoOn` | A sync can go on from whatever a crash left. | No new mail, at every start. |

`TypeOK` only says that the model is well formed.

## Run it

```sh
.claude/skills/verify-changes/check.py
```

Less than half a minute. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run downloads TLC
1.7.4 to `target/model-check` and checks its checksum. The runs are in `target/verify-changes/runs`.

It says first whether the covered functions are still the ones the model describes, and then runs a table:

- `code-as-it-is…`: the model of the code. It has to hold.
- `broken-…`: one mistake each. They have to fail, which shows that each rule can.

| Exit | Meaning |
| --- | --- |
| 0 | Everything as expected, and the code has not changed since the last sync. |
| 1 | The model says something new. |
| 2 | It could not run. |
| 3 | As expected, but covered code changed, so the model may be about code that is gone. |

`check.py --only NAME` runs one line of the table and prints the path of each failure. A run that finished is
kept, and only runs again when the model or its line changed. `--again` runs them all.

## Does my change touch this?

Yes if `check.py` names a function: `covered.json` lists each one with the steps of the model that stand for it.
Also yes, even if it names none, if your change

- saves labels from a new place, or without `is_fresh`,
- writes to the table `changes`, or to `history` or `complete` in the table `meta`, or
- asks Gmail for messages on a new thread.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. What one
   step is stands at the top of the model. Never join two of them that something else can come between.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and the
   commit. For a change in words only, steps 1 and 4 are enough.
5. Run the tests too, because the model does not know a wrong line of Rust:

   ```sh
   cargo test --locked -p mail-core --test changes
   cargo test --locked -p mail-core --lib store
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
| `broken-undo` | A star without a connection, the same star again (alone or with other mail), and `Z`: the star stayed here and never reached Gmail. The same for each other act that changed nothing. | `undo` has Gmail told of what was the same already (`Before::same`) |
| `broken-deaf` | Lens asked for a conversation, it was archived on the phone, a sync heard of that, and then the old answer was saved. The mail stayed in the inbox here for good. | A sync calls `Gmail::next_moment` before it saves what is newer, and each saved answer is checked against it |
| `broken-two-writes` | Lens ended between forgetting what Gmail refused and putting it right. | `put_right` is one transaction |
| `broken-restart-apart` | Gmail forgot the place in its history, and each table was cleared by itself. An answer in between counted as new, and after a crash no sync worked any more. | `start_over` asks for the new place first and writes all in one transaction. `sync` repairs what an older Lens left |
| `broken-in-parts` | For moments an older change from the phone showed, and an undo just then remembered that. | `follow` saves the history at once |
| `broken-not-fresh`, `broken-sync-wins`, `broken-forgets-newer`, `broken-history-first` | Not mistakes that Lens had. | `is_fresh`, `NOT EXISTS (… changes …)`, `seq`, the last line of `follow` |

## What this does not say

A pass is about the model, within these bounds: one label of one message, 2 acts of the user with one change on the phone and one crash, or 3 with 2 and none. One
other thread that asks. Any number of syncs, lost answers and refusals.

Assumed:

- SQLite: a transaction is there as a whole or not at all, also after a crash.
- Gmail does a change before it answers, and its history has each change once and in order.
- A message is on this Mac all the time.

Left out: labels that were made here and wait for an id (`settle_label`), muted conversations, older messages that join a change
to a whole conversation (`keep`), the trash with its own requests, the primary tab, several labels in one request that
is split, deleted mail, and a thread of the last session after signing in again. For what happens when an account
leaves, use `verify-login`.
