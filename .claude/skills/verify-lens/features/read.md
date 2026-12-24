# Read

A conversation shows beside the list, or in its place if the window is narrower than 1000 or the settings say so. It is marked as read here and at Gmail. Files and links in it open
only when asked, and nothing loads from the web by itself.

## Sub-features

- `read-open` shows a message and marks it as read.
- `read-next` goes to the next and the previous one.
- `read-conversation` shows all messages of one conversation.
- `read-loading` shows what is still on its way.
- `read-files` lists files, warns about those that can run software, and saves them.
- `read-links` opens a link by its letters.
- `read-columns` shows the message beside the list.
- `read-notifications` announces new mail.

## How to get to it (user POV)

- Enter, or a click on a row. `J` and `K` go on from there, and Esc goes back. “Back” in the toolbar is only there if the message has the
  place of the list.
- Beside the list, a click marks as read and the keys stay in the list.
- `D` or a click on a file for the files. `V` for letters on the links, or a click on a link.

## Driving it with lens

Preconditions: a fresh `lens start`. `files` is the third row.

- **Open.** `lens do 'key home' 'key down' 'key down' 'key enter' 'wait 1200'`. `lens shot read-open` shows “Scope and a picture” with the
  icon in the text. `lens db "SELECT count(*) FROM message_labels WHERE message_id = 'files' AND label_id = 'UNREAD'"` prints `0`,
  and `lens gmail changes` has `/messages/files/modify` that removes `UNREAD`.
- **Files.** `lens do 'key d' 'wait 400'`. `lens shot read-files` shows three files, and “Can run software” beside `install.command`.
- **Save.** `lens do 'key cmd-s' 'wait 700' 'key escape'`. `target/verify-lens/runs/one/saved/report.html` is there.
- **Links.** `lens do 'key v' 'wait 400'`. `lens shot read-links` shows A and S on the two links. `lens do 'key a' 'wait 400'`, and the last
  line of `target/verify-lens/runs/one/app.log` is `open https://studio.example/scope?from=mail`.
- **Next and back.** `lens do 'key j' 'wait 800'` and `lens shot read-next`: the message below, “Dinner on the 27th?”. `lens do 'key escape'`:
  the keys are in the list again, with that row highlighted.
- **Conversation.** From the list, `lens do 'key home' 'key down' 'key enter' 'wait 1200'` and `lens shot read-conversation`: “About the
  plan” with 4 messages, each on a card with the initials, the sender and the time. An accent ring is around the one for the keys: Up and Down
  move it, and Enter folds.
- **Loading.** `lens gmail 'slow 60000'`, then `lens do 'key g' 'key !' 'wait 900'`: `lens shot read-loading` has gray rows in the place of
  the list. In All Mail a message without its text has gray lines, or turning spokes and “Loading…” on a card. `lens gmail fast` ends it.
- **Three columns.** The usual layout. From the list, `lens do 'key home' 'key down' 'wait 1500'` and
  `lens shot read-columns 1240 768`: at 1240 the list with the message beside it, at 768 only the list. Down moves in the list, and a
  message counts as read after a second on it or a click. Enter gives the keys to the message, and the row turns from the accent to gray; Esc gives them back.
- **Notifications.** `lens do 'key cmd-,' 'wait 900'` and `lens native 'choose Notifications Primary only'`. `lens gmail '' late`, `sleep 12`: `target/verify-lens/runs/one/app.log` has a `notify` for
  each of the two, the second a few seconds late, and no `withdraw`. `lens gmail 'labels f1500 INBOX' ''`: now there is one, for `f1500`.

## Gotchas

- macOS does not draw a hidden window, so nothing turns between two pictures. That is not a bug.
- The text of a mail is a web view. The driver's own `screenshot` leaves it out, `lens shot` has it. The same goes for the glass,
  which is black in a `lens shot NAME now`.
- `find` does not see what is in a mail. Its text on disk: `lens db "SELECT text FROM bodies WHERE message_id = 'files'"`.
- Every made-up mail has a `report.html` that says 1.3 MB and is 10 bytes.
