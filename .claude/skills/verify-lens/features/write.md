# Write and send

`C` begins a mail, `⌘ Enter` sends it, and for 10 seconds `Z` takes it back. What is written is kept on this Mac and at
Gmail. A mail goes out once, whatever happens on the way.

## Sub-features

- `write-send` sends a mail and says so.
- `write-undo` takes it back into the editor.
- `write-draft` keeps what was written when the editor is closed.
- `write-discard` throws drafts away from the list of drafts, and brings them back.
- `write-lost` finds out what became of a mail when the answer is lost.
- `write-unclear` says so if nobody can know.
- `write-phone` says so if a phone has sent it already, and does not send it again.
- `write-crash` goes on after Lens ended while a mail waited.

## How to get to it (user POV)

- `C` or the pencil in the toolbar. `R`, `A`, `F` on a conversation. `⌘K` and the name. A `mailto:` link.
- `⌘ Enter` or the round arrow at the top right of the window for writing.

## Driving it with lens

Preconditions: a fresh `lens start`, with the list in the window.

- **Write.** `lens do 'key c' 'wait 700' 'type "Cy <cy@x.example>"' 'key tab' 'key tab' 'type "Verify"' 'key tab' 'type "Hello Cy"' 'wait 300'`. `lens do
  'find role:textinput'` has both values, `lens do 'find label:Message'` the text with the signature. `lens shot write-before 740 390`.
- **Send.** `lens do 'key cmd-enter' 'wait 500'`. `lens shot write-waiting` shows “Sending in 10, Cy: Verify” and `Z` undo.
  `lens db "SELECT state FROM outbox"` prints `waiting`, and `lens gmail outgoing` prints nothing.
- **Undo.** Within 10 seconds, `lens do 'key z' 'wait 700' 'find role:textinput'`: the window is back with both values, and
  `lens db "SELECT count(*) FROM outbox"` prints `0`.
- **Send for good.** `lens do 'key cmd-enter'`, then `lens wait "SELECT count(*) FROM outbox" 0 20`. `lens gmail outgoing` has the mail
  **once**, `lens gmail drafts` prints `0`, and `lens shot write-sent` shows “Sent to Cy”. It is there for 8 seconds.
- **Draft.** Write again with the subject `Kept`, then `lens do 'key escape' 'wait 700'`. `lens shot write-draft` shows “Draft saved”, and
  `lens db "SELECT subject, is_open FROM drafts"` has `Kept` with `0`.
- **Throw away.** With that draft, `lens wait "SELECT count(*) FROM drafts WHERE saved_seq = seq" 1 20`, then `lens do 'key g' 'key d' 'wait 2500' 'key home'
  'key delete' 'wait 600'`. `lens shot write-discard` shows “Draft thrown away” and the row is gone. `lens do 'key z' 'wait 600'`: it is
  back in the list, and no window opens. Delete again, then `lens wait "SELECT count(*) FROM drafts" 0 25`, and `lens gmail drafts` prints one less.
- **Lost answer.** `lens gmail unanswered` first, then write and send again. After `lens wait "SELECT count(*) FROM outbox" 0 30`, the mail
  is in `outgoing` once.
- **Unclear.** `lens gmail vanish` first, then write and send again. `lens wait "SELECT state FROM outbox" unclear 30`. The bottom says “It may have been
  sent or not. Look in Gmail.” with “It was sent” and “It was not”, and `outgoing` does not have it.
- **Phone.** `lens gmail phone` first, then write and send again. `lens wait "SELECT count(*) FROM outbox" 0 20`. The bottom says “Not sent” and “It was
  already sent in Gmail”, with “Open it”, `outgoing` has it once, and `lens db "SELECT failure FROM drafts"` has the reason.
- **Crash.** Write and send with the subject `Crash`, then at once `lens crash`, `lens start --keep`, `lens wait "SELECT count(*) FROM
  outbox" 0 25`. `lens gmail outgoing | grep -c "Subject: Crash"` prints `1`.

## Gotchas

- A new address needs no Enter: `Tab` goes to Cc, and again to the subject. With a known name, `Tab` takes the suggestion first.
- “Draft 0” to “Draft 2” are in the list of drafts, but the made-up Gmail has no draft for them, so Delete says that they are on their way.
- After a restart the 10 seconds begin again, on purpose.
- `vanish`, `lost`, `unanswered` and `reject` and `phone` are for the next mail only. `phone` is for the next draft that is saved, which
  can be before `⌘ Enter`.
- `outgoing` has all mail since the start, so give each its own subject.
- “Two minutes” of waiting for a lost answer are 0.6 seconds with the made-up Gmail.
- Orders of crashes and other devices cannot be hit on purpose from here. The skill `verify-sending` goes through them.
