------------------------------- MODULE Search -------------------------------
(* The search field and the list of results: what is on this Mac, what Gmail adds, what the index    *)
(* finds later, and mail that changes meanwhile. Answers come late and in any order.                 *)
(*                                                                                                  *)
(* One step here is one turn of the window's thread, one look at the database on another thread, or  *)
(* one answer. ../covered.json names the function of each.                                           *)
EXTENDS Naturals

CONSTANTS
    MaxTurns,    \* how often the words change, a new search included
    MaxChanges,  \* how often the mail changes meanwhile
    Broken       \* mistakes, see Mistakes

Mistakes == {"any_turn",        \* an answer is taken whatever words it is for
             "tasks_live_on",   \* what was asked for goes on when the words change or the search ends
             "gmail_first",     \* Gmail's answer does not wait for what is on this Mac
             "starts_again",    \* a later look at the index replaces the list, also below the user
             "opens_old",       \* Enter opens the first row, also of the results of a letter ago
             "enter_stays",     \* an Enter is still waiting after other words were typed
             "behind",          \* results that were read before a change and shown after it are not looked at again
             "once"}            \* the results are not looked at again when the mail changes
ASSUME Broken \subseteq Mistakes
Is(mistake) == mistake \in Broken

No == [turn |-> 0, when |-> 0]   \* turn 0: nothing asked. When 0: the thread has not read yet, or the mail it saw plus 1
Fresh == [here |-> 0, far |-> 0]

VARIABLES
    open, typing,   \* the search is there, and the keyboard is in its field
    turn,           \* counts up with the words. 0 while there is no search
    turns,          \* TURNS
    rows,           \* what the list shows: for which words, and whether from this Mac (here) or Gmail (far)
    here_turn,      \* Here::turn
    left,           \* the index did not have everything at the last look
    open_first,     \* Enter was pressed before the results were there: for which words, 0 if not
    looking,        \* look_here: a task, and what it read
    gmail,          \* the question to Gmail: "unasked", "asked", "adding", "answered"
    answer,         \* Event::Found on its way: for which words
    adding,         \* receive_found: a task, and what it read
    updating,       \* refresh_results: a task, what it read, and which rows it asked for
    behind,         \* the mail changed while one of the first two was on its way
    mail, event,    \* how often the mail changed, and Event::MailChanged is on its way
    shown,          \* the state of the mail that the rows show, those from this Mac and those from Gmail
    opened, pressed, moved,   \* which words the opened mail was found for, and which Enter was for; whether the
                              \* list was replaced below the user
    changes

vars == <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, adding, updating, behind,
          mail, event, shown, opened, pressed, moved, changes>>
end == <<opened, pressed, moved>>
store == <<mail, event, changes>>

Empty == [turn |-> 0, here |-> FALSE, far |-> FALSE]
Idle == [when |-> 0, rows |-> Empty, on |-> FALSE]

TypeOK ==
    /\ {open, typing, left, event, moved, behind, updating.on} \subseteq BOOLEAN
    /\ turn <= turns /\ turns <= MaxTurns /\ here_turn <= turns
    /\ gmail \in {"unasked", "asked", "adding", "answered"}

Init ==
    /\ open = FALSE /\ typing = FALSE /\ turn = 0 /\ turns = 0 /\ rows = Empty /\ here_turn = 0 /\ left = FALSE
    /\ open_first = 0 /\ looking = No /\ gmail = "unasked" /\ answer = 0 /\ adding = No /\ updating = Idle /\ behind = FALSE
    /\ mail = 0 /\ event = FALSE /\ shown = Fresh /\ opened = 0 /\ pressed = 0 /\ moved = FALSE /\ changes = 0

----------------------------------------------------------------------------
(* The user *)

(* Mail::open_search and Mail::search_for, up to the look at the database *)
Types ==
    /\ turns < MaxTurns /\ (typing \/ ~open)
    /\ open' = TRUE /\ typing' = TRUE /\ turns' = turns + 1 /\ turn' = turns + 1
    /\ gmail' = "asked"
    /\ open_first' = IF Is("enter_stays") THEN open_first ELSE 0
    /\ looking' = [turn |-> turns + 1, when |-> 0]
    /\ IF Is("tasks_live_on") THEN UNCHANGED <<adding, updating>> ELSE adding' = No /\ updating' = Idle
    /\ behind' = FALSE
    /\ UNCHANGED <<rows, here_turn, left, answer, shown, store, end>>

(* open_first_result, show_results, open_message *)
Enters ==
    /\ open /\ typing /\ pressed' = turn
    /\ IF here_turn # turn /\ ~Is("opens_old")
       THEN open_first' = turn /\ UNCHANGED <<typing, opened>>
       ELSE /\ (rows.here \/ rows.far) /\ typing' = FALSE /\ opened' = rows.turn /\ open_first' = 0
    /\ UNCHANGED <<open, turn, turns, rows, here_turn, left, looking, gmail, answer, adding, updating, shown, behind,
                   store, moved>>

(* open_search with the words of the last time *)
GoesBackToWords ==
    /\ open /\ ~typing /\ typing' = TRUE /\ opened' = 0 /\ pressed' = 0
    /\ UNCHANGED <<open, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, adding, updating,
                   shown, behind, store, moved>>

(* leave_search, end_search: everything of the search goes with it, and the inbox is in the list again *)
Leaves ==
    /\ open /\ open' = FALSE /\ typing' = FALSE /\ turn' = 0 /\ rows' = Empty /\ here_turn' = 0 /\ left' = FALSE
    /\ open_first' = 0 /\ gmail' = "unasked" /\ opened' = 0 /\ pressed' = 0 /\ shown' = Fresh /\ behind' = FALSE
    /\ IF Is("tasks_live_on") THEN UNCHANGED <<looking, adding, updating>>
       ELSE looking' = No /\ adding' = No /\ updating' = Idle
    /\ UNCHANGED <<turns, answer, store, moved>>

----------------------------------------------------------------------------
(* The look at this Mac, in look_here *)
Looks ==
    /\ looking # No /\ looking.when = 0 /\ looking' = [looking EXCEPT !.when = mail + 1]
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, gmail, answer, adding, updating,
                   shown, behind, store, end>>

(* What was just shown may be from before a change that refresh_results did not ask about *)
LooksAgain(pending) ==
    IF behind /\ ~Is("behind") THEN updating' = [when |-> 0, rows |-> rows', on |-> TRUE] /\ behind' = pending
    ELSE UNCHANGED <<updating, behind>>

HasLooked(rest) ==
    /\ looking # No /\ looking.when > 0 /\ looking' = No
    /\ IF (~open /\ ~Is("tasks_live_on")) \/ (looking.turn # turn /\ ~Is("any_turn"))
       THEN UNCHANGED <<typing, rows, here_turn, left, open_first, shown, opened, moved, updating, behind>>
       ELSE LET first == here_turn # turn
                keep == ~first /\ (~typing \/ gmail = "answered") /\ ~Is("starts_again")
            IN /\ here_turn' = turn /\ left' = rest
               /\ rows' = [turn |-> looking.turn, here |-> TRUE, far |-> keep /\ rows.far]
               /\ moved' = (moved \/ (~keep /\ ~first /\ ~typing))
               /\ shown' = IF keep THEN shown ELSE [shown EXCEPT !.here = looking.when - 1]
               /\ LooksAgain(adding # No)
               /\ open_first' = 0
               /\ IF open_first # 0 THEN typing' = FALSE /\ opened' = looking.turn ELSE UNCHANGED <<typing, opened>>
    /\ UNCHANGED <<open, turn, turns, gmail, answer, adding, store, pressed>>

(* receive_index *)
IndexGrows ==
    /\ open /\ left /\ here_turn = turn /\ looking = No
    /\ looking' = [turn |-> turn, when |-> 0] /\ left' = FALSE
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, open_first, gmail, answer, adding, updating,
                   shown, behind, store, end>>

----------------------------------------------------------------------------
(* search::answer on the thread mail-search. It drops a question for another *)
GmailAnswers ==
    /\ open /\ gmail = "asked" /\ answer = 0 /\ answer' = turn
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, adding, updating,
                   shown, behind, store, end>>

(* receive_found *)
HearsGmail ==
    /\ answer # 0 /\ answer' = 0
    /\ IF open /\ (answer = turn \/ Is("any_turn")) THEN adding' = [turn |-> answer, when |-> 0] /\ gmail' = "adding"
       ELSE UNCHANGED <<adding, gmail>>
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, updating, shown, behind,
                   store, end>>
(* Its task, which waits for the look at this Mac, and then reads what Gmail found *)
ReadsGmails ==
    /\ adding # No /\ adding.when = 0 /\ (here_turn = turn \/ Is("gmail_first") \/ Is("tasks_live_on") \/ Is("any_turn"))
    /\ adding' = [adding EXCEPT !.when = mail + 1]
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, updating,
                   shown, behind, store, end>>
AddsGmails ==
    /\ adding # No /\ adding.when > 0 /\ adding' = No
    /\ rows' = IF rows.turn = adding.turn THEN [rows EXCEPT !.far = TRUE]
               ELSE [turn |-> adding.turn, here |-> FALSE, far |-> TRUE]
    /\ shown' = [shown EXCEPT !.far = adding.when - 1]
    /\ gmail' = IF open THEN "answered" ELSE gmail
    /\ looking' = looking /\ LooksAgain(looking # No)
    /\ UNCHANGED <<open, typing, turn, turns, here_turn, left, open_first, answer, store, end>>

----------------------------------------------------------------------------
(* The user or a sync changes the mail, and says so after that *)
MailChanges ==
    /\ changes < MaxChanges /\ changes' = changes + 1 /\ mail' = mail + 1 /\ event' = TRUE
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, adding,
                   updating, shown, behind, end>>
(* Mail::reload and refresh_results. A newer one takes the place of the last *)
Hears ==
    /\ event /\ event' = FALSE
    /\ IF ~open THEN UNCHANGED <<updating, behind>>
       ELSE /\ updating' = IF Is("once") THEN updating ELSE [when |-> 0, rows |-> rows, on |-> TRUE]
            /\ behind' = (looking # No \/ adding # No)
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, adding,
                   shown, mail, changes, end>>
ReadsAgain ==
    /\ updating.on /\ updating.when = 0 /\ updating' = [updating EXCEPT !.when = mail + 1]
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, adding,
                   shown, behind, store, end>>
(* replace_results, only for the rows that it asked for *)
Refreshes ==
    /\ updating.on /\ updating.when > 0 /\ updating' = Idle
    /\ LET same == updating.rows.turn = rows.turn
           now(there, was) == IF same /\ there THEN updating.when - 1 ELSE was
       IN shown' = [here |-> now(updating.rows.here, shown.here), far |-> now(updating.rows.far, shown.far)]
    /\ UNCHANGED <<open, typing, turn, turns, rows, here_turn, left, open_first, looking, gmail, answer, adding,
                   behind, store, end>>

Next ==
    \/ Types \/ Enters \/ GoesBackToWords \/ Leaves
    \/ Looks \/ HasLooked(TRUE) \/ HasLooked(FALSE) \/ IndexGrows
    \/ GmailAnswers \/ HearsGmail \/ ReadsGmails \/ AddsGmails
    \/ MailChanges \/ Hears \/ ReadsAgain \/ Refreshes

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
Quiet == looking = No /\ answer = 0 /\ adding = No /\ ~updating.on /\ ~event /\ (open => gmail = "answered")

(* When the window says that the results are those of the words, they are. Mail::has_looked *)
OfTheseWords == open /\ here_turn = turn => rows.turn = turn

(* In the end the list has what is on this Mac and what Gmail found *)
NothingMissing == Quiet /\ open => rows = [turn |-> turn, here |-> TRUE, far |-> TRUE]

(* Enter opens a result of the words that were there when it was pressed *)
OpensWhatWasFound == opened # 0 => opened = pressed

(* Once the user is in the results, the list only grows below them *)
StaysPut == ~moved

(* After the search nothing of it comes into the inbox *)
NothingLeft == ~open => rows = Empty

(* The results show the mail as it is *)
UpToDate == Quiet /\ open => (rows.here => shown.here = mail) /\ (rows.far => shown.far = mail)
=============================================================================
