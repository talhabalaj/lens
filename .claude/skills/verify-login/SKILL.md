---
name: verify-login
description: Checks with a TLA+ model that nothing of an account stays on this Mac after signing out, and that nothing gets from one account into the mailbox of another, for every order of sign-out, sign-in, ended logins, late threads and crashes. Use after any change to signing in or out (mail-core/src/engine.rs), to the threads of a session (session.rs), to Store::clear, or when something new is saved from an answer of Gmail.
---

# Verify login

Signing out deletes the mail while other threads of the session are still in a request. Their answers come after
that, perhaps when somebody else has signed in. Tests try one order. This tries every order, in a small model of the code, `model/Login.tla`. TLC, a
model checker, walks through all of its states.

## The rules

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `NothingStays` | Once Lens says that the user is signed out, nothing of theirs is on this Mac, also not a moment later. | The next person at this Mac can find it. |
| `OneMailbox` | Everything in the database is of the one person that it names. | Names and mail of somebody else. |
| `OwnMail` | A session shows only the mail of whoever signed in. | They read, or answer, the mail of somebody else. |
| `StaysOut` | A login that was given up never comes back by itself. | Signed in again after a restart. |

`TypeOK` only says that the model is well formed.

## Run it

```sh
.claude/skills/verify-login/check.py
```

Less than half a minute. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run downloads TLC
1.7.4 to `target/model-check` and checks its checksum. The runs are in `target/verify-login/runs`.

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

- saves something of an answer in a new table or key,
- starts a new thread in `Session::start`, or
- changes the order of the steps of `sign_out`.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. What one
   step is stands at the top of the model. Never join two of them that something else can come between.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and the
   commit. For a change in words only, steps 1 and 4 are enough.
5. Run the tests too, because the model does not know a wrong line of Rust:

   ```sh
   cargo test --locked -p mail-core --test engine
   cargo test --locked -p mail-core --test writing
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
| `broken-names` | The names of the labels, or the addresses to send from, were on their way when the user signed out, and were saved after that. With somebody else signed in they were in their mailbox. | `set_label_names` and `set_senders` look at the account (`is_mailbox_of`) |
| `broken-clears-last` | Lens ended while it signed out: at the next start it said “signed out”, and the mail was still there. | `sign_out` deletes the mail first, then the login |
| `broken-mail`, `broken-no-clear`, `broken-rereads-account` | Not mistakes that Lens had. | `save_from`, `log_in`, and the account that each thread notes before it asks |

## What this does not say

A pass is about the model, within these bounds: two people, up to 3 sign-ins, 2 crashes and 2 other threads that each wait for one answer.

Assumed:

- A thread asks nothing more once its session is over: its channel is closed, and each looks there before the next question. The outbox does that while it holds `writing`.
- SQLite and the Keychain keep what they were told.

Left out: what a draft or a mail to send does (`verify-sending`; `sign_out` waits for `writing`, and each draft carries its
account), files that were opened and pictures, what the window still has in memory, an old answer that comes after
signing in again as the same person, and whether what is deleted can be read from the disk.
