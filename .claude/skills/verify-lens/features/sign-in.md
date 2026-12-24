# Sign in and sync

At the first start Lens is empty and asks to sign in with Google in the browser. After that the inbox fills, new mail
arrives by itself, and everything goes on working without a connection.

## Sub-features

- `sign-in` fills an empty Lens.
- `sync-new` shows new mail without a key.
- `sync-offline` says that Gmail cannot be reached, keeps changes, and sends them later.
- `sign-in-again` goes on with the mail on this Mac after Lens ended.

## How to get to it (user POV)

- Enter, or a click on the button, in the empty window. `⌘I` while there is mail. Then “Allow” in the browser.
- `⌘R` asks Gmail now.

## Driving it with lens

Preconditions: none.

- **Sign in.** `lens start` presses Enter and answers the page as the user would. `lens db "SELECT value FROM meta WHERE key =
  'account'"` prints `me@personal.example`, and `lens shot sign-in` shows the inbox with “Synced” and the time at the bottom left.
- **New mail.** `lens gmail ''`, then `lens wait "SELECT count(*) FROM messages WHERE id = 'f1500'" 1`. `lens shot sync-new` shows
  “About the plan” at the top with 5 messages and no longer 4: `f1500` is a part of it.
- **Offline.** `lens gmail offline`, then `lens do 'key home' 'key s' 'wait 8500'`. `lens shot sync-offline` shows “Can't reach Gmail”
  in a capsule of glass at the bottom, “Offline” at the bottom left and the star. For the first 8 seconds “Starred” is in that place. `lens gmail changes` has no line with `STARRED`.
- **Online again.** `lens gmail online`, then `lens do 'key cmd-r' 'wait 3000'`. The last line of `lens gmail changes` has
  `"addLabelIds":["STARRED"]`.
- **After the end.** `lens crash`, then `lens start --keep`. The inbox is there at once, with the changes from before.

## Gotchas

- `lens gmail online` alone changes nothing for a while: Lens tries again on its own, less and less often. `⌘R` is quicker.
- Each second new mail joins the conversation “About the plan” and not a row of its own.
- The login page and Google's consent are made up. A change to `google/oauth.rs` needs a real sign-in by the user.
