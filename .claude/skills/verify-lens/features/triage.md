# Clear the inbox

One key takes a conversation out of the inbox, stars it or marks it, and the next one is highlighted. `Z` takes the last
change back. It shows at once and Gmail hears of it after that.

## Sub-features

- `triage-done` archives and goes to the next.
- `triage-undo` brings it back, here and at Gmail.
- `triage-star` stars and takes the star away.
- `triage-many` changes several with one key, and one `Z` takes that back.

## How to get to it (user POV)

- `E`, `S`, `U`, Delete (also `#`) on the highlighted row or in the open message. The buttons in the toolbar, and the menu of a row
  on a right click. A row has buttons of its own under the mouse if the message is not beside the list, as at 768: done, star, label, trash. `⌘K` and the name.
- `Space`, `X`, `⇧` with an arrow, or `⌘A` to select several.

## Driving it with lens

Preconditions: a fresh `lens start`. `f0` is the first row.

- **Done.** `lens do 'key home' 'key e' 'wait 500'`. `lens shot triage-done` shows “Done, Room booked for Thursday” at the bottom, and
  “About the plan” highlighted. `lens gmail changes` has `/messages/f0/modify` that removes `INBOX`.
- **Undo.** `lens do 'key z' 'wait 800'`. `f0` is back at the top, `lens gmail changes` ends with a line that adds `INBOX` to `f0`, and
  `lens db "SELECT count(*) FROM message_labels WHERE message_id = 'f0' AND label_id = 'INBOX'"` prints `1`.
- **Star.** `lens do 'key s' 'wait 500'`: the star in the row, and `STARRED` for `f0` in the database and in the changes.
- **Several.** `lens do 'key home' 'key shift-down' 'key shift-down' 'wait 300'`, `lens shot triage-many` with “3 selected” under the title.
  `lens do 'key e' 'wait 800'`: all three are gone, and “Done, 3 conversations” is at the bottom. `lens do 'key z' 'wait 800'`: all three are back.

## Gotchas

- `lens gmail changes` lists everything since the start. Look at the last lines.
- A conversation is changed with all of its messages. Several go to Gmail as one line, `/messages/batchModify` with their `ids`.
- After a second on an unread row beside its message, there is a line that removes `UNREAD` too.
- `Z` right after sending takes back the mail, and not the change before it.
