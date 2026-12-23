# Search

`/` opens a field above the list. Mail on this Mac shows while the user types, and Gmail adds what is not here.

## Sub-features

- `search-here` finds mail on this Mac.
- `search-gmail` adds what only Gmail has.
- `search-open` opens a result and comes back to the results.
- `search-none` says that there is nothing.

## How to get to it (user POV)

- `/`, or “search” at the top. `⌘K` and “Search”.

## Driving it with lens

Preconditions: a fresh `lens start`, with the list in the window.

- **At Gmail.** `lens do 'key /' 'type "harbour papers"' 'wait 1200' 'find role:textinput'` has the field `Search mail` with that value. `lens
  shot search-gmail` shows “25 found” and “Nothing found on this Mac. 25 from Gmail.”
- **Open.** `lens do 'key enter' 'wait 800'`. `lens shot search-open` shows “Harbour papers 0”. `lens do 'key escape' 'wait 300'` comes back to the
  results, and `lens do 'key escape' 'key escape'` to the inbox.
- **On this Mac.** `lens gmail offline`, then `lens do 'key /' 'type "scope"' 'wait 800'`. `lens shot search-here` has “Scope and a picture”,
  without Gmail. `lens gmail online` after that.
- **Nothing.** `lens do 'key escape' 'key escape' 'key /' 'type "volcano"' 'wait 1200'`. `lens shot search-none` says “Nothing found on this Mac. Gmail has no others.”

## Gotchas

- The results come in two steps. A picture too early has only the part from this Mac.
- `Tab` in the field asks Claude or Codex, if that is on. It does not go to the next field.
- Results are rows, so `find` does not see them.
