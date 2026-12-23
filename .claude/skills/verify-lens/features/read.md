# Read

Enter opens a conversation in the place of the list. It is marked as read here and at Gmail. Files and links in it open
only when asked, and nothing loads from the web by itself.

## Sub-features

- `read-open` shows a message and marks it as read.
- `read-next` goes to the next and the previous one.
- `read-conversation` shows all messages of one conversation.
- `read-files` lists files, warns about those that can run software, and saves them.
- `read-links` opens a link by its letters.

## How to get to it (user POV)

- Enter, or a click on a row. `J` and `K` go on from there, Esc or “Back” goes back.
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
  the list, with that row highlighted.
- **Conversation.** From the list, `lens do 'key home' 'key down' 'key enter' 'wait 1200'` and `lens shot read-conversation`: “About the
  plan” with 4 messages.

## Gotchas

- The text of a mail is a web view. The driver's own `screenshot` leaves it out, `lens shot` has it.
- `find` does not see what is in a mail. Its text on disk: `lens db "SELECT text FROM bodies WHERE message_id = 'files'"`.
- Every made-up mail has a `report.html` that says 1.3 MB and is 10 bytes.
