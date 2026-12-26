------------------------------- MODULE Texts -------------------------------
(* How the text of one message gets from Gmail to the window, and every order in which that can     *)
(* happen: while the list is read again, while a search is on, while the user comes and goes.        *)
(*                                                                                                  *)
(* One step here is one step there: one look at the database, one write to it, one event sent to     *)
(* the window, or one turn of the window's own thread. ../covered.json names the function of each.   *)
EXTENDS Naturals, Sequences

CONSTANTS
    MaxChanges,  \* how often a sync says that something changed
    MaxEvents,   \* how many events wait for the window at most
    Broken       \* mistakes put in on purpose, see Mistakes

Mistakes == {"list_forgets",      \* a list read before the text came takes the place of one that has it
             "silent_if_here",    \* asking for a text that is on the disk already says nothing
             "asks_once",         \* coming to a message whose page is loaded already asks for nothing
             "results_no_page",   \* the first result is in front of the user, and the page is of another message
             "late_no_page",      \* it comes to be the first one in another way than as the answer to the words
             "again_no_page",     \* typing on in a search goes to the first result, and the page stays that of another
             "notice_no_page",    \* a click on a notification opens the message without loading its page
             "page_stays"}        \* the page is only loaded again by the event, and only if it is news

ASSUME Broken \subseteq Mistakes

VARIABLES
    disk,     \* the text is in the database
    pre,      \* thread mail-prefetch: "idle", "has" asked Gmail, "saved" and yet to tell
    asked,    \* thread mail-body, the same
    want,     \* the window's question to it waits
    failed,   \* that thread got no answer once
    events,   \* on their way to the window: "body", "changed"
    changes,
    view,     \* the list shows the "inbox" or a "search"
    row,      \* what the row of the message says: "none" there, "no" text yet, "yes"
    aside,    \* the same in the inbox, while a search is on
    looked,   \* it is the current message and can be seen
    beside,   \* it is the first result while the user types, and the third column shows its name
    loaded,   \* what the row said when the page was loaded, "out" if the page is about another message
    page,     \* what the page shows, "no" is an empty one
    timer,    \* the window waits for the user to stay before it asks
    lists,    \* reading the list in the background: "off", "asked", or what was found
    stale, again,
    found,    \* looking for the words, the same
    fresh     \* reading the results again, the same

vars == <<disk, pre, asked, want, failed, events, changes, view, row, aside, looked, beside, loaded, page,
          timer, lists, stale, again, found, fresh>>
gmail  == <<disk, pre, asked, want, failed, changes>>
shown  == <<looked, beside, loaded, page>>
reads  == <<lists, stale, again>>

Found == {"none", "no", "yes"}
Reading == {"off", "asked", "no", "yes"}
OnDisk == IF disk THEN "yes" ELSE "no"
Is(mistake) == mistake \in Broken

TypeOK ==
    /\ disk \in BOOLEAN /\ want \in BOOLEAN /\ failed \in BOOLEAN /\ looked \in BOOLEAN /\ beside \in BOOLEAN
    /\ timer \in BOOLEAN /\ stale \in BOOLEAN /\ again \in BOOLEAN
    /\ pre \in {"idle", "has", "saved"} /\ asked \in {"idle", "has", "saved"}
    /\ view \in {"inbox", "search"} /\ row \in Found /\ aside \in Found
    /\ loaded \in {"out", "no", "yes"} /\ page \in {"no", "yes"}
    /\ lists \in Reading /\ found \in Reading /\ fresh \in Reading

Init ==
    /\ disk = FALSE /\ pre = "idle" /\ asked = "idle" /\ want = FALSE /\ failed = FALSE
    /\ events = <<>> /\ changes = 0
    /\ view = "inbox" /\ row \in {"none", "no"} /\ aside = "none"  \* "none": it came in just now
    /\ looked = FALSE /\ beside = FALSE /\ loaded = "out" /\ page = "no" /\ timer = FALSE
    /\ lists = "off" /\ stale = FALSE /\ again = FALSE /\ found = "off" /\ fresh = "off"

----------------------------------------------------------------------------
(* The threads that talk to Gmail *)

PrefetchAsks ==
    /\ pre = "idle" /\ ~disk
    /\ pre' = "has"
    /\ UNCHANGED <<disk, asked, want, failed, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

PrefetchFails ==
    /\ pre = "has"
    /\ pre' = "idle"
    /\ UNCHANGED <<disk, asked, want, failed, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

PrefetchSaves ==
    /\ pre = "has"
    /\ pre' = "saved" /\ disk' = TRUE
    /\ UNCHANGED <<asked, want, failed, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

PrefetchTells ==
    /\ pre = "saved"
    /\ pre' = "idle" /\ events' = Append(events, "body")
    /\ UNCHANGED <<disk, asked, want, failed, changes, view, row, aside, shown, timer, reads, found, fresh>>

WantedLooks ==
    /\ asked = "idle" /\ want
    /\ want' = FALSE
    /\ asked' = IF ~disk THEN "has" ELSE IF Is("silent_if_here") THEN "idle" ELSE "saved"
    /\ UNCHANGED <<disk, pre, failed, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

WantedFails ==
    /\ asked = "has"
    /\ asked' = "idle" /\ failed' = TRUE
    /\ UNCHANGED <<disk, pre, want, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

WantedSaves ==
    /\ asked = "has"
    /\ asked' = "saved" /\ disk' = TRUE
    /\ UNCHANGED <<pre, want, failed, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

WantedTells ==
    /\ asked = "saved"
    /\ asked' = "idle" /\ events' = Append(events, "body")
    /\ UNCHANGED <<disk, pre, want, failed, changes, view, row, aside, shown, timer, reads, found, fresh>>

SyncTells ==
    /\ changes < MaxChanges
    /\ changes' = changes + 1 /\ events' = Append(events, "changed")
    /\ UNCHANGED <<disk, pre, asked, want, failed, view, row, aside, shown, timer, reads, found, fresh>>

----------------------------------------------------------------------------
(* The window. Everything in one of these happens in one turn *)

(* Mail::load_current, once the row says `now`. The page reads the text from the disk itself. *)
LoadCurrent(now) ==
    IF (looked \/ beside) /\ now # "none" /\ loaded # now /\ ~Is("page_stays")
    THEN loaded' = now /\ page' = OnDisk
    ELSE UNCHANGED <<loaded, page>>

ReadAgain(touched) ==
    IF lists = "off"
    THEN lists' = "asked" /\ stale' = FALSE /\ again' = FALSE
    ELSE lists' = lists /\ stale' = (stale \/ touched) /\ again' = TRUE

(* It may be the first result from now on, beside the list. Mail::show_page then loads it before that is drawn *)
ComesBeside(now) ==
    /\ beside' \in {beside, view = "search" /\ ~looked /\ now # "none"}
    /\ beside => beside'
    /\ IF beside' /\ loaded # now /\ ~Is("late_no_page")
       THEN loaded' = now /\ page' = OnDisk /\ timer' = TRUE
       ELSE LoadCurrent(now) /\ UNCHANGED timer

Keeps(old, new) == IF old = "yes" /\ ~Is("list_forgets") THEN "yes" ELSE new

HearsBody ==
    /\ events # <<>> /\ Head(events) = "body"
    /\ events' = Tail(events)
    /\ row' = IF row = "no" THEN "yes" ELSE row
    /\ IF Is("page_stays")
       THEN IF looked /\ row = "no" THEN page' = OnDisk /\ loaded' = "yes" ELSE UNCHANGED <<loaded, page>>
       ELSE IF beside /\ loaded = "out" THEN UNCHANGED <<loaded, page>>  \* `is_loaded`
       ELSE LoadCurrent(row')
    /\ UNCHANGED <<gmail, view, aside, looked, beside, timer, reads, found, fresh>>

HearsChanged ==
    /\ events # <<>> /\ Head(events) = "changed"
    /\ events' = Tail(events)
    /\ ReadAgain(FALSE)
    /\ fresh' = IF view = "search" /\ row # "none" THEN "asked" ELSE "off"
    /\ UNCHANGED <<gmail, view, row, aside, shown, timer, found>>

ListIsRead ==
    /\ lists = "asked"
    /\ lists' = OnDisk
    /\ UNCHANGED <<gmail, events, view, row, aside, shown, timer, stale, again, found, fresh>>

ListIsShown ==
    /\ lists \in Found
    /\ IF stale
       THEN lists' = "asked" /\ UNCHANGED <<row, aside, shown>>
       ELSE /\ lists' = IF again THEN "asked" ELSE "off"
            /\ IF view = "inbox"
               THEN row' = Keeps(row, lists) /\ LoadCurrent(row') /\ UNCHANGED <<aside, looked, beside>>
               ELSE aside' = lists /\ UNCHANGED <<row, shown>>
    /\ stale' = FALSE /\ again' = FALSE
    /\ UNCHANGED <<gmail, events, view, timer, found, fresh>>

(* The user stars or marks something, so a list that is being read is from before *)
UserChangesMail ==
    /\ lists # "off" /\ ~stale
    /\ stale' = TRUE
    /\ UNCHANGED <<gmail, events, view, row, aside, shown, timer, lists, again, found, fresh>>

SearchOpens ==
    /\ view = "inbox"
    /\ view' = "search" /\ aside' = row /\ row' = "none" /\ looked' = FALSE /\ beside' = FALSE
    /\ stale' = (lists # "off")
    /\ UNCHANGED <<gmail, events, loaded, page, timer, lists, again, found, fresh>>

(* `/` in a search: `open_search` once more, which goes to the first result. That is this message or another *)
SearchOpensAgain ==
    /\ view = "search" /\ row # "none"
    /\ looked' = FALSE /\ beside' \in BOOLEAN
    /\ IF Is("again_no_page")
       THEN UNCHANGED <<loaded, page, timer>>
       ELSE /\ timer' = TRUE
            /\ IF ~beside' THEN loaded' = "out" /\ page' = "no"
               ELSE IF loaded # row THEN loaded' = row /\ page' = OnDisk
               ELSE UNCHANGED <<loaded, page>>
    /\ UNCHANGED <<gmail, events, view, row, aside, reads, found, fresh>>

SearchLooks ==
    /\ view = "search"
    /\ found' = "asked"
    /\ UNCHANGED <<gmail, events, view, row, aside, shown, timer, reads, fresh>>

SearchIsRead ==
    /\ found = "asked"
    /\ found' = OnDisk
    /\ UNCHANGED <<gmail, events, view, row, aside, shown, timer, reads, fresh>>

(* While the words are typed the results are new ones. Later they are only added to *)
SearchIsShown ==
    /\ found \in Found
    /\ found' = "off"
    /\ \/ /\ ~looked /\ row' = found  \* `MailList::start`, then `load_current` if it shows
          /\ beside' \in {FALSE, found # "none"}
          /\ IF beside' /\ ~Is("results_no_page")
             THEN loaded' = found /\ page' = OnDisk /\ timer' = TRUE
             ELSE IF ~beside' /\ ~Is("results_no_page")
             THEN loaded' = "out" /\ page' = "no" /\ UNCHANGED timer
             ELSE UNCHANGED <<loaded, page, timer>>
          /\ UNCHANGED looked
       \/ /\ row' = IF row = "none" THEN found ELSE row  \* `MailList::add`, maybe to an empty list
          /\ ComesBeside(row')
          /\ UNCHANGED looked
    /\ UNCHANGED <<gmail, events, view, aside, reads, fresh>>

ResultsAreRead ==
    /\ fresh = "asked"
    /\ fresh' = OnDisk
    /\ UNCHANGED <<gmail, events, view, row, aside, shown, timer, reads, found>>

ResultsAreShown ==
    /\ fresh \in Found
    /\ fresh' = "off"
    /\ row' = IF row = "none" THEN "none" ELSE Keeps(row, fresh)
    /\ ComesBeside(row')  \* those above it may be gone
    /\ UNCHANGED <<gmail, events, view, aside, looked, reads, found>>

(* In a narrow window a result is only a row *)
WindowGetsWider ==
    /\ view = "search" /\ row # "none" /\ ~looked /\ ~beside
    /\ ComesBeside(row) /\ beside'
    /\ UNCHANGED <<gmail, events, view, row, aside, looked, reads, found, fresh>>

SearchCloses ==
    /\ view = "search"
    /\ view' = "inbox" /\ row' = aside /\ aside' = "none" /\ looked' = FALSE /\ beside' = FALSE
    /\ found' = "off" /\ fresh' = "off"
    /\ ReadAgain(TRUE)
    /\ UNCHANGED <<gmail, events, loaded, page, timer>>

(* Mail::arrive: by a key, a click, or because the one above it left *)
UserArrives ==
    /\ row # "none"
    /\ looked' = TRUE /\ beside' = FALSE
    /\ IF loaded = "out" \/ (loaded # row /\ ~Is("page_stays"))
       THEN loaded' = row /\ page' = OnDisk
       ELSE UNCHANGED <<loaded, page>>
    /\ timer' = (timer \/ loaded = "out" \/ ~Is("asks_once"))
    /\ UNCHANGED <<gmail, events, view, row, aside, reads, found, fresh>>

UserLeaves ==
    /\ looked
    /\ looked' = FALSE /\ beside' = FALSE /\ loaded' = "out" /\ page' = "no"
    /\ UNCHANGED <<gmail, events, view, row, aside, timer, reads, found, fresh>>

(* A click on a notification: Mail::open_by_key, all in one turn. It ends a search, puts the message
   into the list if that was read before it came in, and then comes to it and opens it *)
NotificationIsOpened ==
    LET list == IF view = "search" THEN aside ELSE row
        now == IF list = "none" THEN OnDisk ELSE list
        ends == view = "search"
    IN /\ view' = "inbox" /\ aside' = "none" /\ row' = now /\ looked' = TRUE /\ beside' = FALSE
       /\ IF loaded # now /\ ~Is("notice_no_page") THEN loaded' = now /\ page' = OnDisk ELSE UNCHANGED <<loaded, page>>
       /\ timer' = TRUE /\ want' = (want \/ now = "no")
       /\ IF ends \/ list = "none" THEN ReadAgain(TRUE) ELSE UNCHANGED reads
       /\ found' = IF ends THEN "off" ELSE found
       /\ fresh' = IF ends THEN "off" ELSE fresh
       /\ UNCHANGED <<disk, pre, asked, failed, changes, events>>

TimerEnds ==
    /\ timer
    /\ timer' = FALSE /\ want' = (want \/ ((looked \/ beside) /\ row = "no"))
    /\ UNCHANGED <<disk, pre, asked, failed, events, changes, view, row, aside, shown, reads, found, fresh>>

UserOpens ==
    /\ looked /\ row = "no" /\ ~want
    /\ want' = TRUE
    /\ UNCHANGED <<disk, pre, asked, failed, events, changes, view, row, aside, shown, timer, reads, found, fresh>>

Next ==
    \/ PrefetchAsks \/ PrefetchFails \/ PrefetchSaves \/ PrefetchTells
    \/ WantedLooks \/ WantedFails \/ WantedSaves \/ WantedTells \/ SyncTells
    \/ HearsBody \/ HearsChanged \/ ListIsRead \/ ListIsShown \/ UserChangesMail
    \/ SearchOpens \/ SearchOpensAgain \/ SearchLooks \/ SearchIsRead \/ SearchIsShown
    \/ ResultsAreRead \/ ResultsAreShown \/ WindowGetsWider \/ SearchCloses
    \/ UserArrives \/ UserLeaves \/ TimerEnds \/ UserOpens \/ NotificationIsOpened

Spec == Init /\ [][Next]_vars
Few == Len(events) <= MaxEvents

----------------------------------------------------------------------------
(* The rules. Each is about a quiet moment: nothing is on its way that could still change it *)

Quiet ==
    /\ pre = "idle" /\ asked = "idle" /\ ~want /\ ~timer /\ events = <<>>
    /\ lists = "off" /\ found = "off" /\ fresh = "off"

(* A message whose text is on this Mac does not say that it is still on its way *)
TextIsNoticed == Quiet /\ looked /\ disk => row = "yes"

(* A message that says it has a text shows it, and not an empty page *)
PageHasText == Quiet /\ looked /\ row = "yes" => page = "yes"

(* The text below a name is the text of that mail *)
PageIsOfThisMail == Quiet /\ beside /\ row # "none" => loaded # "out"

(* A text that is missing was asked for *)
TextIsAskedFor == Quiet /\ looked /\ ~disk => failed
=============================================================================
