------------------------------ MODULE Notices ------------------------------
(* A new mail, from Gmail's history to the notification, and away again. Gmail's search says a       *)
(* moment later than its history in which tab the mail is, so Lens asks for that a few times.        *)
(*                                                                                                  *)
(* One step here is one transaction, one request, one event or one turn of the window's thread.      *)
(* ../covered.json names the function of each.                                                       *)
EXTENDS Naturals, Sequences

CONSTANTS
    All,         \* the setting: TRUE for all mail, FALSE for the primary tab only
    IsPrimary,   \* where the mail belongs
    MaxPhone, MaxCrashes,
    Broken       \* mistakes, see Mistakes

Mistakes == {"told_forgotten",  \* after a restart nobody knows that a mail was told, though its notification is there
             "history_first",   \* the place in the history is noted before the mail is saved
             "no_unsorted",     \* a mail that is not in the primary tab yet is not looked at again
             "tells_blindly",   \* the window does not look whether the mail is still new
             "tells_twice",     \* nor whether it was told
             "tells_rows_only", \* a sync only reports what it changed itself, not what a failed one before it did
             "never_withdrawn"} \* the notification of a mail that was read stays
ASSUME Broken \subseteq Mistakes
Is(mistake) == mistake \in Broken

ASKS == 2   \* ASK_UNSORTED, which is 4. The third and fourth do what the second does

VARIABLES
    arrived, unread,        \* at Gmail
    sorted,                 \* Gmail's search knows the tab
    history, place,         \* how long Gmail's history is, and up to where Lens has it
    has, new, primary,      \* in the database: the message, whether it is unread there, its tab
    unsorted, left,         \* `unsorted` and `ask_primary` in the table `meta`
    untold,                 \* the same: a sync changed something here that the window has not heard of
    pc, upto, found,        \* thread mail-sync: what it will report
    changed,                \* and whether it reports that anything changed
    events,                 \* on their way to the window
    list,                   \* what the window shows: whether there is such an unread mail
    told, announced,        \* Outside. In memory
    shown, count,           \* the notification is there, and how often it came
    unwanted,               \* it came for a mail that was read by then, or of another kind
    phone, crashes, lost    \* lost: Lens ended while it had something to tell

vars == <<arrived, unread, sorted, history, place, has, new, primary, unsorted, left, untold, pc, upto, found, changed, events, list,
          told, announced, shown, count, unwanted, phone, crashes, lost>>
gmail == <<arrived, unread, sorted, history>>
disk == <<place, has, new, primary, unsorted, left, untold>>
sync == <<pc, upto, found, changed>>
window == <<list, told, announced, shown, count, unwanted>>
bounds == <<phone, crashes, lost>>

TypeOK ==
    /\ {arrived, unread, sorted, has, new, primary, unsorted, untold, found, changed, list, told, announced, shown, unwanted, lost} \subseteq BOOLEAN
    /\ place <= history /\ left <= ASKS /\ Len(events) <= 3
    /\ pc \in {"idle", "save", "note", "remember", "tab", "sort", "report"}

Init ==
    /\ arrived = FALSE /\ unread = FALSE /\ sorted = FALSE /\ history = 0
    /\ place = 0 /\ has = FALSE /\ new = FALSE /\ primary = FALSE /\ unsorted = FALSE /\ left = 0 /\ untold = FALSE
    /\ pc = "idle" /\ upto = 0 /\ found = FALSE /\ changed = FALSE /\ events = <<>>
    /\ list = FALSE /\ told = FALSE /\ announced = FALSE /\ shown = FALSE /\ count = 0 /\ unwanted = FALSE
    /\ phone = 0 /\ crashes = 0 /\ lost = FALSE

----------------------------------------------------------------------------
Arrives ==
    /\ ~arrived /\ arrived' = TRUE /\ unread' = TRUE /\ history' = history + 1
    /\ UNCHANGED <<sorted, disk, sync, events, window, bounds>>
GmailSorts ==
    /\ arrived /\ ~sorted /\ sorted' = TRUE
    /\ UNCHANGED <<arrived, unread, history, disk, sync, events, window, bounds>>
PhoneReads ==
    /\ arrived /\ unread /\ phone < MaxPhone /\ phone' = phone + 1
    /\ unread' = FALSE /\ history' = history + 1
    /\ UNCHANGED <<arrived, sorted, disk, sync, events, window, crashes, lost>>
(* In the window, or with the button of the notification. The change is sent, which is verify-changes *)
UserReads ==
    /\ has /\ new /\ new' = FALSE /\ list' = FALSE
    /\ unread' = FALSE /\ history' = IF unread THEN history + 1 ELSE history
    /\ UNCHANGED <<arrived, sorted, place, has, primary, unsorted, left, untold, sync, events, told, announced, shown, count, unwanted, bounds>>

----------------------------------------------------------------------------
(* Thread mail-sync *)

(* At most two reports wait for the window *)
Room == Len(events) < 2

(* sync::follow asks for the history, and for the mail in it *)
SyncAsks ==
    /\ pc = "idle" /\ Room
    /\ place < history \/ left > 0 \/ unsorted   \* or for no reason, which changes nothing
    /\ pc' = "save" /\ upto' = history /\ found' = FALSE /\ changed' = FALSE
    /\ place' = IF Is("history_first") THEN history ELSE place
    /\ UNCHANGED <<gmail, has, new, primary, unsorted, left, untold, events, window, bounds>>
(* save, add_labels, remove_labels, and Store::news. A request can fail before that. `untold` is noted in the     *)
(* same transaction, and only if a row changed: Gmail also tells what the user did here                          *)
SyncSaves ==
    /\ pc = "save"
    /\ IF place < upto \/ Is("history_first")
       THEN /\ has' = (upto > 0) /\ new' = (upto > 0 /\ unread)
            /\ found' = (upto > 0 /\ unread /\ IF Is("history_first") THEN ~has ELSE place = 0)
            /\ left' = IF upto > 0 /\ left < 1 THEN 1 ELSE left
       ELSE UNCHANGED <<has, new, found, left>>
    /\ untold' = ((untold /\ ~Is("tells_rows_only")) \/ has' # has \/ new' # new)
    /\ pc' = "note"
    /\ UNCHANGED <<gmail, place, primary, unsorted, upto, changed, events, window, bounds>>
SyncFails ==
    /\ pc \in {"save", "note"} /\ pc' = "idle" /\ found' = FALSE /\ changed' = FALSE /\ upto' = 0
    /\ UNCHANGED <<gmail, disk, events, window, bounds>>
(* The end of follow: the place in the history. Then what is not told yet, in another transaction *)
SyncNotes ==
    /\ pc = "note" /\ pc' = "remember" /\ place' = upto
    /\ changed' = untold /\ untold' = FALSE
    /\ UNCHANGED <<gmail, has, new, primary, unsorted, left, upto, found, events, window, bounds>>
SyncRemembers ==
    /\ pc = "remember" /\ pc' = "tab"
    /\ IF ~found THEN UNCHANGED <<unsorted, left>> ELSE unsorted' = TRUE /\ left' = ASKS
    /\ UNCHANGED <<gmail, place, has, new, primary, untold, upto, found, changed, events, window, bounds>>
(* sort_primary. Not worth failing for *)
AsksForTab ==
    /\ pc = "tab" /\ pc' = "sort"
    /\ \/ left = 0 /\ UNCHANGED <<primary, left>>
       \/ left > 0 /\ left' = left - 1 /\ primary' = (has /\ sorted /\ IsPrimary)
    /\ changed' = (changed \/ primary' # primary)
    /\ UNCHANGED <<gmail, place, has, new, unsorted, untold, upto, found, events, window, bounds>>
(* The function `sorted`, and Store::news again. Found again if it is in its tab by now *)
SyncSorts ==
    /\ pc = "sort" /\ pc' = "report"
    /\ found' = (found \/ (unsorted /\ primary /\ new /\ ~Is("no_unsorted")))
    /\ unsorted' = (unsorted /\ ~primary /\ left > 0)
    /\ UNCHANGED <<gmail, place, has, new, primary, left, untold, upto, changed, events, window, bounds>>
(* Worker::sync: Event::MailChanged if anything changed, then Event::NewMail *)
SyncReports ==
    /\ pc = "report" /\ pc' = "idle" /\ upto' = 0 /\ found' = FALSE /\ changed' = FALSE
    /\ events' = events \o (IF changed THEN <<"changed">> ELSE <<>>) \o (IF found THEN <<"new">> ELSE <<>>)
    /\ UNCHANGED <<gmail, disk, window, bounds>>

----------------------------------------------------------------------------
(* The window *)

(* Mail::is_news and is_wanted, which look into the database. The split is 0 for the primary tab *)
IsWanted == has /\ new /\ (All \/ primary)

(* Mail::announce *)
Announces ==
    /\ events # <<>> /\ Head(events) = "new" /\ events' = Tail(events)
    /\ IF (IsWanted \/ Is("tells_blindly")) /\ (~told \/ Is("tells_twice"))
       THEN told' = TRUE /\ announced' = TRUE /\ shown' = TRUE /\ count' = count + 1
            /\ unwanted' = (unwanted \/ ~IsWanted)
       ELSE UNCHANGED <<told, announced, shown, count, unwanted>>
    /\ UNCHANGED <<gmail, disk, sync, list, bounds>>
(* Mail::reload, and the list that it reads *)
Reloads ==
    /\ events # <<>> /\ Head(events) = "changed" /\ events' = Tail(events)
    /\ list' = (has /\ new)
    /\ UNCHANGED <<gmail, disk, sync, told, announced, shown, count, unwanted, bounds>>
(* Mail::show_outside *)
Withdraws ==
    /\ announced /\ ~list /\ ~(has /\ new) /\ ~Is("never_withdrawn")
    /\ announced' = FALSE /\ shown' = FALSE
    /\ UNCHANGED <<gmail, disk, sync, events, list, told, count, unwanted, bounds>>

(* And the next start: Mail::find_announced asks macOS which notifications are there *)
LensEnds ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ lost' = (lost \/ (pc \in {"tab", "remember", "sort", "report"} /\ found) \/ \E i \in 1..Len(events): events[i] = "new")
    /\ pc' = "idle" /\ upto' = 0 /\ found' = FALSE /\ changed' = FALSE /\ events' = <<>> /\ list' = (has /\ new)
    /\ announced' = shown /\ told' = (shown /\ ~Is("told_forgotten"))
    /\ UNCHANGED <<gmail, disk, shown, count, unwanted, phone>>

Next ==
    \/ Arrives \/ GmailSorts \/ PhoneReads \/ UserReads
    \/ SyncAsks \/ SyncSaves \/ SyncFails \/ SyncNotes \/ SyncRemembers \/ AsksForTab \/ SyncSorts \/ SyncReports
    \/ Announces \/ Reloads \/ Withdraws \/ LensEnds

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
Quiet == pc = "idle" /\ events = <<>> /\ place = history /\ left = 0 /\ ~unsorted

(* The window shows what is here. A sync that failed says so later, but the next one that works must *)
ListIsRight == Quiet => list = (has /\ new)

(* A mail is told once *)
ToldOnce == count <= 1

(* When it is told, it is unread, in the inbox, and of the kind that the user chose *)
OnlyWanted == ~unwanted

(* A mail that was read has no notification *)
GoesWhenRead == Quiet /\ ~ENABLED Withdraws /\ shown => new

(* What the user wants to hear of is told, if it is still unread and Gmail said in time where it is. Only *)
(* if Lens ended just between finding and telling it, the mail waits in the inbox without a word *)
NotMissed == Quiet /\ IsWanted /\ ~lost => count > 0
=============================================================================
