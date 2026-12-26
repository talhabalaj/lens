---
name: verify-search
description: Checks with a TLA+ model that the results of a search are those of the words in the field, complete, up to date and not moving under the user, that Enter opens the right one, and that nothing is left in the inbox after it, for every order of answers from this Mac, Gmail and the index. Use after any change to the search in the window (app/src/list/search.rs) or to who answers it (search::answer in mail-core).
---

# Verify search

Each letter asks this Mac and, after a pause, Gmail. The index can grow and the mail can change meanwhile, and each
answer comes when it comes. Tests try one order. This tries every order, in a small model of the code, `model/Search.tla`. TLC, a
model checker, walks through all of its states.

## The rules

| Rule | In one sentence | What a break does to the user |
| --- | --- | --- |
| `OfTheseWords` | When the window says that these are the results of the words, they are. | They read the results of a letter ago. |
| `NothingMissing` | In the end the list has what is on this Mac and what Gmail found. | A mail that is there is not found. |
| `OpensWhatWasFound` | Enter opens a result of the words that were there when it was pressed. | Another mail opens, and counts as read. |
| `StaysPut` | Once the user is in the results, the list only grows below them. | They archive the wrong mail. |
| `NothingLeft` | After the search nothing of it comes into the inbox. | Old mail in the inbox. |
| `UpToDate` | The results show the mail as it is. | An archived mail still looks like one in the inbox. |

`TypeOK` only says that the model is well formed.

## Run it

```sh
.claude/skills/verify-search/check.py
```

Less than half a minute. Needs Java 11 or later (`brew install openjdk`) and Python 3. The first run downloads TLC
1.7.4 to `target/model-check` and checks its checksum. The runs are in `target/verify-search/runs`.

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

- puts something into the list during a search in a new way,
- starts a task that `Search` does not own, or
- changes what `search_for` or `end_search` clears.

## After a change

1. Read each function that it names, and the steps of the model beside its name.
2. Change the model until it says what the code does now, **also if you think that the code is wrong**. What one
   step is stands at the top of the model. Never join two of them that something else can come between.
3. Run `check.py`. For a new failure, see below.
4. When the model says what the code does, and only then: `check.py --confirm`. It records the functions and the
   commit. For a change in words only, steps 1 and 4 are enough.
5. Run the tests too, because the model does not know a wrong line of Rust:

   ```sh
   cargo test --locked -p app search
   cargo test --locked -p mail-core search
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
| `broken-behind` | The database was read for a search, the mail changed, and the results showed after that. The refresh had only asked for what was in the list before, so they stayed old until something else changed. | `catch_up` |
| the others | Not mistakes that Lens had. | `turn`, the tasks in `Search`, `keep` in `look_here`, `open_first` |

## What this does not say

A pass is about the model, within these bounds: 3 times other words with 2 changes to the mail. Any number of growths of the index, Enter, and back to the field.

Assumed:

- Dropping a task ends it: what comes after its `await` does not run. This is what gpui says of `Task`.
- Events of the engine reach the window in the order in which they were sent.
- Gmail answers. If it says no, the window says so and the rest stays.

Left out: what matches the words, and in which order (tests in `mail-core/src/mailbox/search.rs`), sample mail, muted
conversations, a place such as Sent behind the search, and which row is selected after a refresh. Enter without a
result on this Mac opens nothing, also if Gmail then finds one. For the page beside the results use `verify-texts`, and
for a search in plain words `verify-helpers`.
