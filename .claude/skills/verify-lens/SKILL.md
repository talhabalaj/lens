---
name: verify-lens
description: Drives the real Lens app (the Mac mail window, not its tests) with keys against a made-up Gmail, and captures pictures, database rows and what reached Gmail as proof. Use to show that a change to the window, reading, writing, sending, search, sync or offline behaviour works for a user, to reproduce a bug by hand, or before you call visible work done.
---

# Verify Lens

Lens is a Mac app in Rust with GPUI: `app/` is the window, `mail-core/` the mail. A debug build can be driven from
a script without taking the focus, and `mail-core/examples/fake_gmail.rs` stands in for Gmail and Google's login. The
helper `lens` in this folder joins them. The Gmail server is the only stand-in: window, database, sync and sending
are the real ones. The website in `site/` is another surface and not covered.

```sh
export PATH="$PWD/.claude/skills/verify-lens:$PATH"   # in the root of the repository
lens                                                   # lists all commands
```

**Never** use the Lens in Applications, `~/Library/Application Support/mail-client`, or a real account for this.
Never run `cargo run -p app` without `MAIL_DEMO` or the variables that `lens start` sets: it opens the real mailbox.

## Launch

```sh
lens start                 # light. Also --theme dark, --attach FILE (what ⌘U attaches), --name NAME
```

It builds the app with its `driver` feature and the made-up Gmail, starts both with an empty database, signs in as the
user does, and waits until the inbox and the first texts are on disk. “`one` is ready” means that you can press keys. A
build without changes takes about ten seconds; the first one takes minutes.

`--demo` shows sample mail without any server or database: good for looks, useless as proof of sync or sending.

Several instances can run side by side, each with its `--name` (or `LENS_RUN`): own ports, database, socket and window.
They share only the build in `target/debug`, so do not change code while another one is being driven.

## Doctor

```sh
lens doctor                # first, whenever something looks odd. It only looks
```

Exit 0 if the process is ours and answers, the build is newer than the code, the port belongs to our server, the made-up
account is signed in, and macOS allows pictures of the window. Each line that begins with WRONG says what is not.

## Drive

```sh
lens do 'key c' 'wait 300' 'type "Cy <cy@x.example>"' 'key tab'      # each argument is one command
lens do 'find role:textinput'                                        # label, value and focus of each field
lens gmail outgoing                                                  # what Gmail was given to send
lens db "SELECT state FROM outbox"                                   # what is on disk
lens wait "SELECT count(*) FROM outbox" 0 20                         # until it is so, at most 20 seconds
```

- **Keys are the handles.** Everything in Lens has one. `?` in the app lists them, and `app/src/main.rs` binds them
  (`KeyBinding::new`). Write `cmd-enter`, `shift-tab`, `escape`, `?`.
- Fields have labels: `To`, `Cc`, `Subject`, `Message`. `click label:…` works for them.
- Rows of the list and buttons are **not** found by `find`. Which row is highlighted, and what a bar says, you see in a
  picture; what a row is, in the database.
- **Windows.** A mail is written in a window of its own. Keys and pictures go to the newest window by themselves, so after
  `key c` or `key r` wait 700 before you type. `lens do windows` lists them.
- **What macOS draws** (the toolbar, its search field, the settings) does not hear `lens do`. `lens native list` says what is
  there, and `lens native 'press Star'`, `'choose Appearance Light'`, `'type SearchField room'` use it, without the mouse. Once `lens do
  'key cmd-,' 'wait 700'` has opened the settings, `lens shot NAME settings` takes them. `lens shot NAME now` leaves all of that out.
  It needs Accessibility for the program that runs it (System Settings, Privacy & Security), and an unlocked screen.
- After a key that changes the window, `wait 300`. For anything that goes to disk or to Gmail, use `lens wait`.
- The driver of GPUI Kit knows more: `move`, `drag`, `scroll`, `record start FILE.mp4`. An unknown command
  answers with what it expected.

The journeys are in [features/README.md](features/README.md). Read the one for your change before you drive.

## The same ways each time

```sh
journeys                             # all of them, three at a time, in less than a minute
journeys mailto_while_writing        # one
```

Each goes one way through the real window and looks at what came of it: the settings with every value, each button of
the toolbar, a mail that another app asks for while one is being written, the current row at each size, whom drafts go to,
and that Claude ends when it is turned off. Add one for each bug that you repair in the window, and see it fail without the
repair. GitHub runs them on each push, with three walks.

## At random

```sh
wander --seconds 60                                  # three new walks side by side, or give the seeds
wander --replay target/verify-lens/walks/SEED.json   # the same steps again, after a repair
wander --shorten target/verify-lens/walks/SEED.json  # which of the steps are needed
```

It presses keys, clicks, resizes, presses the toolbar, changes the settings, opens `mailto:` addresses, loses the network, changes mail at Gmail and kills the app, in an order nobody thought
of. After each step it compares what the app reports about itself (`app/src/samples/report.rs`) with rules, such as: a
key does something or says why not, the page is that of the current mail, `Z` brings back what a key did, an empty list
says so once, and in the end the mail here is that of Gmail. Exit 1 if a rule is broken, with a picture beside the steps.

Take it after a change to the list, the keys, search or undo. Do not change code while it runs: each walk builds first. A
walk without a finding proves little by itself, so use several. If you add a rule, show that it can fail: break the app in a
copy of the repository and walk there. It does not cover how anything looks, nor what leads out of Lens: the default mail
app, the log, the folders to choose and signing out. Where the Mac does not let it press or take pictures it says NOT TESTED.

## Evidence

```sh
lens shot after-send 1240 768 390 375      # one picture for each width
```

Everything goes to `target/verify-lens/evidence/NAME/`: the pictures, and `transcript.txt` with each command and its
answer. `lens stop` leaves it alone, `cargo clean` does not: copy what has to last.

A new size makes Lens ask where the real mouse is, and what `move` pointed at is no longer under it. To show a hover,
take `lens shot NAME now` right after two `move`s.

What counts as proof:

- The way of the user: keys and clicks in the window. Never write to the database, and call no function instead.
- The action and what came of it: a picture before and after, not only the end.
- The side effect beside the picture: the row (`lens db`) **and** what reached Gmail (`lens gmail outgoing`, `changes`).
  “Sent to Cy” in the bar alone proves nothing.
- Look at each picture yourself. For a visible change, take all four widths, and `--theme dark` too.
- A journey that fails is a result. Say which command, what you expected and what came. Do not take an easier way.

What the test setup really skips, seen by looking: links are printed as `open …` in
`target/verify-lens/runs/NAME/app.log` and not opened, `⌘S` saves in `runs/NAME/saved`, `⌘U` takes the file of
`--attach`, and notifications are only printed. **Not** skipped: `R`, `A` and `B` start the Claude or Codex of this Mac
if somebody turned that on in the settings of that instance (it is off at first), unless `--helper FILE` names a program for
its place, as `wander` and `journeys` do. And `I` loads pictures from the web.

## Cleanup

```sh
lens stop                  # also after a run that failed
```

It ends the two processes that `start` started, by their number and their start time, and deletes their mail. Never
`pkill app` or `killall`: the user's own Lens may be open. `lens --name NAME stop` for each name.

`lens crash` ends the app like a power cut and leaves the server and the mail; `lens start --keep` goes on from there. It
signs in again, because the login of the made-up Gmail is only in memory.

## Helpers

- `lens`: the command above. Needs Python 3, Xcode's `swift`, and Screen Recording for the program that runs it
  (System Settings, Privacy & Security).
- `journeys`: the fixed ways. It uses what `wander` knows about the window.
- `wander`: the walks at random. `words.swift` reads the words in a picture for it.
- `runs/NAME/open`: what is written into this file opens as if another app asked for it, such as `mailto:bo@x.example`.
- `active.m`: `lens start` loads it into the test app, so that its windows look as if somebody used them. macOS
  draws glass flat and grey in other windows, and a picture of that says nothing about the design. It also keeps them
  behind the picture of the desktop, out of the Dock and away from the keyboard, so nobody is disturbed while it runs.
  To watch, `LENS_SHOW=1 lens start`.
- `native.swift`: used by `lens native`.
- `window-id.swift`: used by `lens shot`. `target/verify-lens/window-id PID` prints the number of a window, and with a width and a height that of the one with this size.

For what cannot be seen by driving, use the skills that try each order of events in a model: `verify-sending` (crashes
while sending), `verify-texts` (texts that arrive), `verify-changes` (archive, star, undo and the sync), `verify-login`
(signing out and in), `verify-notices` (notifications), `verify-search` (results) and `verify-helpers` (answers of Claude
or Codex).
