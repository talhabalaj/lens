------------------------------ MODULE Changes ------------------------------
(* One label of one message, such as the star or "in the inbox": here, at Gmail, and on a phone.    *)
(* The user changes it, takes that back, and opens the mail, while a sync and other questions to    *)
(* Gmail are on their way, answers get lost and Lens is closed at any moment.                       *)
(*                                                                                                  *)
(* One step here is one step there: one transaction in the database, or one request to Gmail.       *)
(* ../covered.json names the function of each.                                                      *)
EXTENDS Naturals, Sequences

CONSTANTS
    MaxActs,     \* how often the user does something
    MaxPhone,    \* how often it changes on the phone
    MaxCrashes,
    Broken       \* mistakes, see Mistakes

Mistakes == {"undo_forgets",   \* undoing a change that made no difference drops the older one that waited in its place
             "deaf",           \* an answer from before a change on the phone is saved after the sync told of that change
             "two_writes",     \* what Gmail refuses is forgotten first, and put right after that
             "restart_apart",  \* when Gmail forgot the place in its history, each table is cleared by itself
             "in_parts",       \* what Gmail's history says is saved one change at a time
             "not_fresh",      \* an answer from before a change of the user is saved after Gmail has the change
             "sync_wins",      \* a sync takes back what still waits
             "forgets_newer",  \* a change that got through clears the newer one too
             "history_first"}  \* the place in Gmail's history is noted before what it says is saved
ASSUME Broken \subseteq Mistakes
Is(mistake) == mistake \in Broken

None == [seq |-> 0, on |-> FALSE]
Nothing == {}   \* a value that may be missing is a set of one or none
NoUndo == [seq |-> 0, had |-> Nothing, want |-> Nothing]

VARIABLES
    there,     \* Gmail has the label on the message
    log,       \* Gmail's history after the place noted here: what it became, each time
    placed,    \* the place is noted: `history` in the table `meta`
    complete,  \* the same table: the list of the inbox was made
    here,      \* the database has the label on the message
    stale,     \* the message has to be downloaded again
    row,       \* the row in `changes`: what waits for Gmail
    seq,       \* `change` in the table `meta`
    last,      \* what Z would take back. In memory
    pc,        \* thread mail-sync
    list, upto, sending, truth,   \* what that thread has in its hands
    other, snap, fresh, heard,    \* a thread that gets conversations or lists: whether Lens has sent a change
                                  \* since it asked, and whether a sync has begun to save what is newer
    want,      \* what the user wants for sure, Nothing once the phone or Gmail had a say
    acts, phone, crashes

vars == <<there, log, placed, complete, here, stale, row, seq, last, pc, list, upto, sending, truth,
          other, snap, fresh, heard, want, acts, phone, crashes>>
place == <<placed, complete, stale>>
hands == <<list, upto, sending, truth>>
others == <<other, snap, fresh, heard>>
bounds == <<acts, phone, crashes>>

TypeOK ==
    /\ {there, placed, complete, here, stale, row.on, truth, snap, fresh, heard} \subseteq BOOLEAN
    /\ row.seq <= seq /\ upto <= Len(log) /\ want \in {Nothing, {TRUE}, {FALSE}}
    /\ pc \in {"idle", "apply", "send", "ask", "answered", "counted", "refused", "truth", "put_right",
               "restart", "forget_place", "forget_complete", "full", "list", "save", "end"}
    /\ other \in {"idle", "has"}

Init ==
    /\ there \in BOOLEAN /\ log = <<>> /\ placed = TRUE /\ complete = TRUE /\ here = there /\ stale = FALSE
    /\ row = None /\ seq = 0 /\ last = NoUndo
    /\ pc = "idle" /\ list = <<>> /\ upto = 0 /\ sending = None /\ truth = FALSE
    /\ other = "idle" /\ snap = FALSE /\ fresh = TRUE /\ heard = FALSE
    /\ want = Nothing /\ acts = 0 /\ phone = 0 /\ crashes = 0

(* Gmail notes only what is different *)
Becomes(on) == there' = on /\ log' = IF there = on THEN log ELSE Append(log, on)

(* Store::save_from: the labels as in the answer, and then `keep` *)
Saved(answer) == IF row # None THEN row.on ELSE answer

Rest == SubSeq(log, upto + 1, Len(log))

----------------------------------------------------------------------------
(* The user *)

(* Store::change_all. Also if the message is like that already *)
UserChanges(on) ==
    /\ acts < MaxActs /\ acts' = acts + 1
    /\ seq' = seq + 1 /\ here' = on /\ row' = [seq |-> seq + 1, on |-> on]
    /\ last' = [seq |-> seq + 1, had |-> IF here = on THEN Nothing ELSE {here}, want |-> want]
    /\ want' = {on}
    /\ UNCHANGED <<there, log, place, pc, hands, others, phone, crashes>>

(* Store::mark_read, for the label UNREAD. Z is still about the change before *)
UserOpens ==
    /\ acts < MaxActs /\ acts' = acts + 1 /\ here
    /\ seq' = seq + 1 /\ here' = FALSE /\ row' = [seq |-> seq + 1, on |-> FALSE]
    /\ want' = {FALSE} /\ last' = IF last = NoUndo THEN last ELSE [last EXCEPT !.want = {FALSE}]
    /\ UNCHANGED <<there, log, place, pc, hands, others, phone, crashes>>

(* Store::undo. What the act found as it should be stays, and waits for Gmail in any case *)
UserTakesBack ==
    /\ last # NoUndo /\ last' = NoUndo
    /\ LET mine == row.seq = last.seq
       IN IF last.had # Nothing
          THEN /\ seq' = seq + 1 /\ want' = last.had
               /\ here' = (last.had = {TRUE}) /\ row' = [seq |-> seq + 1, on |-> last.had = {TRUE}]
          ELSE /\ here' = here /\ seq' = seq + 1 /\ want' = last.want
               /\ row' = IF ~mine THEN row ELSE IF Is("undo_forgets") THEN None ELSE [row EXCEPT !.seq = seq + 1]
    /\ UNCHANGED <<there, log, place, pc, hands, others, bounds>>

PhoneChanges ==
    /\ phone < MaxPhone /\ phone' = phone + 1
    /\ Becomes(~there) /\ want' = Nothing /\ last' = [last EXCEPT !.want = Nothing]
    /\ UNCHANGED <<place, here, row, seq, pc, hands, others, acts, crashes>>

NoHands == list' = <<>> /\ upto' = 0 /\ sending' = None /\ truth' = FALSE
NoOther == other' = "idle" /\ snap' = FALSE /\ fresh' = TRUE /\ heard' = FALSE

LensEnds ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ pc' = "idle" /\ last' = NoUndo /\ NoHands /\ NoOther
    /\ UNCHANGED <<there, log, place, here, row, seq, want, acts, phone>>

----------------------------------------------------------------------------
(* Thread mail-sync *)

(* From here on, what others asked before may be older than what is saved here *)
Hears == heard' = (other = "has" /\ ~Is("deaf")) /\ UNCHANGED <<other, snap, fresh>>

(* sync::follow, Gmail::history *)
SyncAsks ==
    /\ pc = "idle" /\ complete /\ placed /\ log # <<>>
    /\ pc' = "apply" /\ list' = log
    /\ IF Is("history_first") THEN upto' = 0 /\ log' = <<>> ELSE upto' = Len(log) /\ log' = log
    /\ Hears
    /\ UNCHANGED <<there, place, here, row, seq, last, sending, truth, want, bounds>>

(* Store::add_labels, Store::remove_labels: in one transaction, or one statement each *)
SyncApplies ==
    /\ pc = "apply" /\ list # <<>>
    /\ LET now == IF Is("in_parts") THEN 1 ELSE Len(list)
       IN /\ list' = SubSeq(list, now + 1, Len(list))
          /\ here' = IF row = None \/ Is("sync_wins") THEN list[now] ELSE here
    /\ UNCHANGED <<there, log, place, row, seq, last, pc, upto, sending, truth, others, want, bounds>>

SyncEnds ==
    /\ pc = "apply" /\ list = <<>>
    /\ log' = Rest /\ upto' = 0 /\ pc' = "send"
    /\ UNCHANGED <<there, place, here, row, seq, last, list, sending, truth, others, want, bounds>>

(* sync::sync: Gmail has forgotten the place in its history, and Lens lists everything again. *)
(* First it asks for the new place *)
StartsOver ==
    /\ pc = "idle" /\ complete /\ placed /\ log # <<>>
    /\ IF Is("restart_apart") THEN pc' = "forget_place" /\ stale' = TRUE /\ upto' = 0
       ELSE pc' = "restart" /\ stale' = stale /\ upto' = Len(log)
    /\ UNCHANGED <<there, log, placed, complete, here, row, seq, last, list, sending, truth, others, want, bounds>>

(* Then in one transaction: the place, everything is stale, the list is not complete *)
NotesRestart ==
    /\ pc = "restart" /\ pc' = "full"
    /\ log' = Rest /\ upto' = 0 /\ stale' = TRUE /\ complete' = FALSE /\ Hears
    /\ UNCHANGED <<there, placed, here, row, seq, last, list, sending, truth, want, bounds>>

(* Only with the mistake *)
ForgetsPlace ==
    /\ pc = "forget_place" /\ pc' = "forget_complete" /\ placed' = FALSE
    /\ UNCHANGED <<there, log, complete, stale, here, row, seq, last, hands, others, want, bounds>>
ForgetsComplete ==
    /\ pc = "forget_complete" /\ pc' = "full" /\ complete' = FALSE
    /\ UNCHANGED <<there, log, placed, stale, here, row, seq, last, hands, others, want, bounds>>

(* sync::full, which goes on where it stopped *)
GoesOn ==
    /\ pc = "idle" /\ ~complete /\ pc' = "full"
    /\ UNCHANGED <<there, log, place, here, row, seq, last, hands, others, want, bounds>>
NotesPlace ==
    /\ pc = "full" /\ pc' = "list"
    /\ IF placed THEN UNCHANGED <<log, placed, others>> ELSE log' = <<>> /\ placed' = TRUE /\ Hears
    /\ UNCHANGED <<there, complete, stale, here, row, seq, last, hands, want, bounds>>
FullAsks ==
    /\ pc = "list"
    /\ IF stale THEN pc' = "save" /\ truth' = there ELSE pc' = "end" /\ truth' = truth
    /\ UNCHANGED <<there, log, place, here, row, seq, last, list, upto, sending, others, want, bounds>>
FullSaves ==
    /\ pc = "save" /\ pc' = "end" /\ here' = Saved(truth) /\ stale' = FALSE /\ truth' = FALSE
    /\ UNCHANGED <<there, log, placed, complete, row, seq, last, list, upto, sending, others, want, bounds>>
FullEnds ==
    /\ pc = "end" /\ pc' = "idle" /\ complete' = TRUE
    /\ UNCHANGED <<there, log, placed, stale, here, row, seq, last, hands, others, want, bounds>>

(* changes::send, by itself or after a sync. Store::deliveries *)
SendLooks ==
    /\ pc \in {"idle", "send"} /\ (pc = "send" \/ row # None)
    /\ sending' = row /\ pc' = IF row = None THEN "idle" ELSE "ask"
    /\ UNCHANGED <<there, log, place, here, row, seq, last, list, upto, truth, others, want, bounds>>

GmailTakes ==
    /\ pc = "ask" /\ pc' = "answered" /\ Becomes(sending.on)
    /\ UNCHANGED <<place, here, row, seq, last, hands, others, want, bounds>>

(* The request, or the answer *)
IsLost ==
    /\ pc \in {"ask", "answered", "refused"} /\ pc' = "idle" /\ NoHands
    /\ UNCHANGED <<there, log, place, here, row, seq, last, others, want, bounds>>

(* Gmail::next_moment *)
IsCounted ==
    /\ pc = "answered" /\ pc' = "counted" /\ fresh' = (other = "idle" \/ Is("not_fresh"))
    /\ UNCHANGED <<there, log, place, here, row, seq, last, hands, other, snap, heard, want, bounds>>

(* Store::forget *)
IsForgotten ==
    /\ pc = "counted" /\ pc' = "idle" /\ NoHands
    /\ row' = IF row.seq = sending.seq \/ Is("forgets_newer") THEN None ELSE row
    /\ UNCHANGED <<there, log, place, here, seq, last, others, want, bounds>>

(* Gmail will never take it, and the user is told. The next step asks how it is there *)
GmailRefuses ==
    /\ pc = "ask" /\ pc' = "refused"
    /\ want' = IF row = sending THEN Nothing ELSE want
    /\ last' = [last EXCEPT !.want = Nothing]
    /\ UNCHANGED <<there, log, place, here, row, seq, hands, others, bounds>>

AsksForTruth ==
    /\ pc = "refused" /\ pc' = "truth" /\ truth' = there
    /\ UNCHANGED <<there, log, place, here, row, seq, last, list, upto, sending, others, want, bounds>>

ForgetsRefused ==
    /\ pc = "truth"
    /\ LET rest == IF row.seq = sending.seq THEN None ELSE row
       IN /\ row' = rest
          /\ IF Is("two_writes") THEN pc' = "put_right" /\ UNCHANGED <<here, stale, hands>>
             ELSE pc' = "idle" /\ here' = (IF rest # None THEN rest.on ELSE truth) /\ stale' = FALSE /\ NoHands
    /\ UNCHANGED <<there, log, placed, complete, seq, last, others, want, bounds>>

(* Only with the mistake *)
PutsRight ==
    /\ pc = "put_right" /\ pc' = "idle" /\ here' = Saved(truth) /\ stale' = FALSE /\ NoHands
    /\ UNCHANGED <<there, log, placed, complete, row, seq, last, others, want, bounds>>

----------------------------------------------------------------------------
(* The threads mail-prefetch, mail-search, mail-places and mail-outbox: sync::complete, places::get, *)
(* search::ask_gmail, Post::show *)

OtherAsks ==
    /\ other = "idle"
    /\ other' = "has" /\ snap' = there /\ fresh' = TRUE /\ heard' = FALSE
    /\ UNCHANGED <<there, log, place, here, row, seq, last, pc, hands, want, bounds>>

(* Store::save_if, Store::save_found. If it is not fresh, it asks again *)
OtherSaves ==
    /\ other = "has" /\ NoOther
    /\ IF fresh /\ ~heard THEN here' = Saved(snap) /\ stale' = FALSE ELSE UNCHANGED <<here, stale>>
    /\ UNCHANGED <<there, log, placed, complete, row, seq, last, pc, hands, want, bounds>>

Next ==
    \/ \E on \in BOOLEAN: UserChanges(on)
    \/ UserOpens \/ UserTakesBack \/ PhoneChanges \/ LensEnds
    \/ SyncAsks \/ SyncApplies \/ SyncEnds
    \/ StartsOver \/ NotesRestart \/ ForgetsPlace \/ ForgetsComplete
    \/ GoesOn \/ NotesPlace \/ FullAsks \/ FullSaves \/ FullEnds
    \/ SendLooks \/ GmailTakes \/ IsLost \/ IsCounted \/ IsForgotten
    \/ GmailRefuses \/ AsksForTruth \/ ForgetsRefused \/ PutsRight
    \/ OtherAsks \/ OtherSaves

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
(* Nothing waits or is on its way, and the sync has read all of Gmail's history *)
Quiet == pc = "idle" /\ complete /\ placed /\ log = <<>> /\ row = None /\ other = "idle"

(* The mail here is that of Gmail *)
SameAsGmail == Quiet => here = there

(* What the user did last, or took back, is what Gmail has, unless the phone or Gmail had a say after that *)
WishCounts == Quiet /\ want # Nothing => want = {there}

(* It never looks undone in the meantime *)
WishStays == want # Nothing => want = {here}

(* A sync can go on from whatever a crash left *)
CanGoOn == complete => placed \/ pc = "forget_complete"
=============================================================================
