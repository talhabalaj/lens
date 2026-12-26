---
name: verify-helpers
description: Checks with a TLA+ model that what Claude or Codex answers (a suggested reply, a summary, the words for a search) is shown only for the mail or words it was asked for, never replaces what the user wrote, and that no program runs for nobody, for every order of answers and moves. Use after any change to app/src/writing/replies.rs, app/src/reading/brief.rs, ask_what_is_meant in app/src/list/search.rs, or to a new use of a helper.
---

# Verify helpers

An answer of Claude or Codex takes seconds. Meanwhile the user writes, opens another mail, closes the letter or turns
helpers off. Tests try one order. This tries every order, in a small model of the code, `model/Helpers.tla`. TLC, a
model checker, walks through all of its states.

## The rules

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `OfThisMail` | An answer is shown beside the mail or the words that it is about. | A reply to somebody else is offered here, one Tab from the letter. |
| `KeepsWords` | What the user wrote is never replaced. | Their text is gone. |
| `OnlyWhenBlank` | Nothing is offered beside words of their own. | Grey text in the way. |
| `NobodyInVain` | A program runs only while somebody waits for it. | It uses up their plan. |
| `OnlyOnAKey` | There is one question for each key at most. | Mail goes to a helper without being asked for. |
| `OffMeansOff` | Once it is turned off, no program runs and no new answer shows. | They turned it off, and it goes on. |

`TypeOK` only says that the model is well formed.

## Run it

```sh
.claude/skills/verify-helpers/check.py
```

Less than half a minute. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run downloads TLC
1.7.4 to `target/model-check` and checks its checksum. The runs are in `target/verify-helpers/runs`.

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

- asks a helper from a new place,
- keeps a `Leash` or its task anywhere else than in what asked, or
- asks something without a key. That is against what the user was promised: do not.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. What one
   step is stands at the top of the model. Never join two of them that something else can come between.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and the
   commit. For a change in words only, steps 1 and 4 are enough.
5. Run the tests too, because the model does not know a wrong line of Rust:

   ```sh
   cargo test --locked -p app
   cargo test --locked -p mail-core helper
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
| `broken-off-later` | The user turned helpers off, or chose another one, while one was thinking. It went on, and its answer showed. | `stop_helpers` |
| the others | Not mistakes that Lens had. | `Leash`, the tasks in `Offer`, `Briefing` and `Asked`, `typed`, `take_offer`, `leave_old_brief` |

## What this does not say

A pass is about the model, within these bounds: one of the three uses at a time, 4 questions and 4 moves.

Assumed:

- Dropping a task ends it, and dropping a `Leash` ends its program (tests in `mail-core`).
- Changing the helper or its login while one is thinking is like not changing it: the answer is of the one that was asked.

Left out: what the helper is told and that its tools are off, what it says, and that mail is never an instruction to it (tests
in `mail-core`), two uses at the same time, a mail that joins the conversation while its summary is open, and what the
window looks like.
