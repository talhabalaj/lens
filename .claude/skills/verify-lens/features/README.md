# What a user does in Lens

The maintained list of journeys. Read this before driving, then the file of the feature. When a feature changes, its file
changes in the same commit.

## Before each journey

- `lens start` and then `lens doctor` with exit 0. Never drive an instance that this run did not start.
- The made-up mailbox is the same each time. At the top of the inbox: `f0` “Room booked for Thursday” (Priya Shah,
  unread), `p4` “About the plan” (4 messages in the conversation `plan`), `files` “Scope and a picture” (Anna Lind,
  unread, 3 files), then “Dinner on the 27th?”. The user is `me@personal.example`, “Mia Berg”.
- `key escape` until the list is there, then `key home`, brings the window back to the start.

## Driving

- Commands are literal. Keep the quotes: `lens do 'type "two words"'`.
- A journey starts from the state above unless it says otherwise. One that changed mail needs a new `lens start`.
- The window is hidden, so macOS may not draw it again by itself. After `lens native 'press …'` take a picture before you
  ask `native list` what the toolbar says now.
- Take the picture before the state goes away: messages at the bottom stay for a few seconds.

## Proof, and what was not done

- For each journey: a picture of the action and of the result, the row in the database, and what Gmail was told.
- Name pictures after the ID of the sub-feature, such as `write-undo`.
- Say which way in was used. One way does not prove the others.
- If something cannot be reached, report the command and what was missing. Never call it verified by another way.

## Each file

A title and one paragraph, and then exactly four sections: `Sub-features`, `How to get to it (user POV)`,
`Driving it with lens`, `Gotchas`. No inner workings: only what the user does, commands, and what can be seen.

## Features

- [Sign in and sync](sign-in.md): the first start, new mail, offline.
- [Read](read.md): opening a conversation, its files and links.
- [Clear the inbox](triage.md): done, star, undo, several at once.
- [Write and send](write.md): a new mail, taking it back, lost answers, a crash.
- [Search](search.md): on this Mac and at Gmail.

Not mapped yet: labels and other places (`G`, `L`), settings (`⌘,`, which `lens native` can drive), unsubscribing (`⌘U` in the list), suggested replies and
summaries, mute and spam, the mouse.
