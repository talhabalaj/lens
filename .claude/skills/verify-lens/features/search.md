# Search

`/` goes to the field in the toolbar. Mail on this Mac shows while the user types, and Gmail adds what is not here.

## Sub-features

- `search-here` finds mail on this Mac.
- `search-gmail` adds what only Gmail has.
- `search-open` opens a result and comes back to the results.
- `search-none` says that there is nothing.

## How to get to it (user POV)

- `/`, or a click on the field at the top right. `⌘K` and “Search”.

## Driving it with lens

Preconditions: a fresh `lens start`, with the list in the window.

- **At Gmail.** `lens do 'key /' 'type "harbour papers"' 'wait 1200' 'find role:textinput'` has the field `Search mail` with that value. `lens
  shot search-gmail` shows “1 of 25” under the title, and above the list “Nothing found on this Mac. 25 from Gmail. Gmail has others, so
  add a word.”
- **Open.** `lens do 'key enter' 'wait 800'`. `lens shot search-open` shows “Harbour papers 0”. `lens do 'key escape' 'wait 300'` comes back to the
  results, and one more to the inbox.
- **On this Mac.** `lens gmail offline`, then `lens do 'key /' 'type "scope"' 'wait 800'`. `lens shot search-here` has “Scope and a picture”
  and “Can't reach Gmail, so Gmail was not searched.” The message beside it has to be that of Anna Lind, with the icon. `lens gmail online` after that.
- **Nothing.** `lens do 'key escape' 'key escape' 'key /' 'type "volcano"' 'wait 1200'`. `lens shot search-none` says “Nothing found on this Mac. Gmail has no others.”

## Gotchas

- The field that one sees is one of macOS, and `find` does not have it: `lens native list` does, as `SearchField`. `type` goes to one
  without a size that holds the same words, `Search mail`.
- What Gmail found is on this Mac after that, so the same words again say so. Begin with a new `lens start`.
- The results come in two steps. A picture too early has only the part from this Mac.
- `Tab` in the field asks Claude or Codex, if that is on. It does not go to the next field.
- Results are rows, so `find` does not see them.
