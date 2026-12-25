------------------------------ MODULE Helpers ------------------------------
(* What Claude or Codex is asked: a suggested reply, a summary, or what is meant by the words of a   *)
(* search. The answer takes seconds, and the user goes on meanwhile.                                 *)
(*                                                                                                  *)
(* All three have the same shape: a place in the window owns the question, a leash and a task.       *)
(*   place         the letter (Compose), the overlay of the summary (Briefing), the field (Search)   *)
(*   its words     the mail that is answered, the conversation on the page, the words of the search   *)
(* One step here is one turn of the window's thread, or the end of the program.                      *)
(* ../covered.json names the function of each.                                                       *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Kind,        \* "reply", "summary" or "search"
    MaxAsks, MaxMoves,
    Broken       \* mistakes, see Mistakes

Mistakes == {"detached",        \* the question does not end with the place that asked
             "no_leash",        \* its task ends, but not the program
             "keeps_offer",     \* what is offered stays when the user writes something else
             "takes_anyway",    \* it is put in without a look at what was written
             "asks_by_itself",  \* something is asked without a key
             "off_later",       \* turning helpers off does not end what is asked already
             "any_page"}        \* a summary stays open over another conversation
ASSUME Broken \subseteq Mistakes
Is(mistake) == mistake \in Broken

VARIABLES
    on,        \* the user turned it on in the settings
    subject,   \* what is in front of the user: counts up with each other mail, or other words
    open,      \* the place is there
    owner,     \* what the place is about
    state,     \* "none", "thinking", "ready"
    about,     \* what the question of this place was about
    answer,    \* what the answer that is shown is about
    programs,  \* those at work: the number of the question, and what it is about
    tasks,     \* the questions somebody still waits for
    asked,     \* counts the questions
    keys,      \* and the keys that were pressed for them
    written,   \* the user wrote something of their own
    spoiled,   \* and it was overwritten
    off_ran,   \* something new was shown after it was turned off
    moves

vars == <<on, subject, open, owner, state, about, answer, programs, tasks, asked, keys, written, spoiled, off_ran, moves>>
rest == <<on, subject, keys, asked, spoiled, off_ran>>

TypeOK ==
    /\ {on, open, written, spoiled, off_ran} \subseteq BOOLEAN /\ state \in {"none", "thinking", "ready"}
    /\ tasks \subseteq 1..MaxAsks /\ asked <= MaxAsks

Init ==
    /\ on \in BOOLEAN /\ subject = 1 /\ open = FALSE /\ owner = 0 /\ state = "none" /\ about = 0 /\ answer = 0
    /\ programs = {} /\ tasks = {} /\ asked = 0 /\ keys = 0 /\ written = FALSE /\ spoiled = FALSE /\ off_ran = FALSE
    /\ moves = 0

(* The fields `_leash` and `_task` go with what owns them *)
Drops ==
    /\ tasks' = IF Is("detached") THEN tasks ELSE {}
    /\ programs' = IF Is("detached") \/ Is("no_leash") THEN programs ELSE {}

----------------------------------------------------------------------------
(* ask_for_replies in `begin`, sum_up, ask_what_is_meant *)
Asks ==
    /\ keys < MaxAsks /\ asked < MaxAsks
    /\ Kind = "reply" => ~open
    /\ ~(open /\ state # "none" /\ owner = subject)   \* it is being asked, or there already
    /\ open' = TRUE /\ owner' = subject /\ about' = subject /\ answer' = 0 /\ keys' = keys + 1 /\ written' = FALSE
    /\ IF on
       THEN /\ asked' = asked + 1 /\ state' = "thinking"
            /\ tasks' = (IF Is("detached") THEN tasks ELSE {}) \cup {asked + 1}
            /\ programs' = (IF Is("detached") \/ Is("no_leash") THEN programs ELSE {}) \cup {<<asked + 1, subject>>}
       ELSE state' = "none" /\ asked' = asked /\ Drops
    /\ UNCHANGED <<on, subject, spoiled, off_ran, moves>>

(* Only with the mistake *)
AsksByItself ==
    /\ Is("asks_by_itself") /\ on /\ asked < MaxAsks /\ asked' = asked + 1
    /\ programs' = programs \cup {<<asked + 1, subject>>}
    /\ UNCHANGED <<on, subject, open, owner, state, about, answer, tasks, keys, written, spoiled, off_ran, moves>>

(* The program ends by itself, and the task takes its answer to whatever place is there *)
Answers(program) ==
    /\ program \in programs /\ programs' = programs \ {program} /\ tasks' = tasks \ {program[1]}
    /\ IF program[1] \in tasks /\ open /\ (state = "thinking" \/ Is("detached"))
       THEN /\ state' = "ready" /\ answer' = program[2] /\ off_ran' = (off_ran \/ ~on)
       ELSE UNCHANGED <<state, answer, off_ran>>
    /\ UNCHANGED <<on, subject, open, owner, about, asked, keys, written, spoiled, moves>>

(* It writes, or types on in the search *)
Writes ==
    /\ open /\ moves < MaxMoves /\ moves' = moves + 1 /\ Kind # "summary"
    /\ written' = TRUE
    /\ IF Kind = "search" THEN subject' = subject + 1 /\ owner' = subject + 1 ELSE UNCHANGED <<subject, owner>>
    /\ IF Is("keeps_offer") THEN UNCHANGED <<state, answer, programs, tasks>>
       ELSE state' = "none" /\ answer' = 0 /\ Drops
    /\ UNCHANGED <<on, open, about, asked, keys, spoiled, off_ran>>
(* Everything that was written is deleted again. The offer does not come back *)
DeletesWords ==
    /\ open /\ written /\ Kind = "reply" /\ written' = FALSE
    /\ UNCHANGED <<rest, open, owner, state, about, answer, programs, tasks, moves>>

(* take_offer; for a search the words are put in at once *)
Takes ==
    /\ open /\ state = "ready" /\ Kind # "summary"
    /\ LET puts == ~written \/ Is("takes_anyway")
       IN /\ spoiled' = (spoiled \/ (puts /\ written)) /\ written' = (written \/ puts)
    /\ state' = "none" /\ answer' = 0 /\ Drops
    /\ UNCHANGED <<on, subject, open, owner, about, asked, keys, off_ran, moves>>

(* The letter or the search is closed; close_overlay with stop_brief, which keeps an answer *)
Closes ==
    /\ open /\ open' = FALSE /\ written' = FALSE
    /\ IF Kind = "summary" /\ state = "ready" THEN UNCHANGED <<state, answer, owner, programs, tasks>>
       ELSE state' = "none" /\ answer' = 0 /\ owner' = 0 /\ Drops
    /\ UNCHANGED <<rest, about, moves>>
(* sum_up again, on the same conversation: what was said is still there *)
OpensAgain ==
    /\ Kind = "summary" /\ ~open /\ state = "ready" /\ owner = subject /\ open' = TRUE
    /\ UNCHANGED <<rest, owner, state, about, answer, programs, tasks, written, moves>>

(* The mail on the page is another one, by a key or because a sync took it away: leave_old_brief *)
Moves ==
    /\ moves < MaxMoves /\ moves' = moves + 1 /\ Kind = "summary" /\ subject' = subject + 1
    /\ IF open /\ ~Is("any_page")
       THEN /\ open' = FALSE
            /\ IF state = "ready" THEN UNCHANGED <<state, answer, owner, programs, tasks>>
               ELSE state' = "none" /\ answer' = 0 /\ owner' = 0 /\ Drops
       ELSE UNCHANGED <<open, state, answer, owner, programs, tasks>>
    /\ UNCHANGED <<on, about, asked, keys, written, spoiled, off_ran>>

(* In the window of the settings, which can be beside all of this *)
TurnsOff ==
    /\ on /\ on' = FALSE
    /\ IF state = "thinking" /\ ~Is("off_later") THEN state' = "none" /\ Drops ELSE UNCHANGED <<state, programs, tasks>>
    /\ UNCHANGED <<subject, open, owner, about, answer, asked, keys, written, spoiled, off_ran, moves>>

Next ==
    \/ Asks \/ AsksByItself \/ (\E program \in programs: Answers(program))
    \/ Writes \/ DeletesWords \/ Takes \/ Closes \/ OpensAgain \/ Moves \/ TurnsOff

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
(* An answer is shown beside the mail or the words that it is about *)
OfThisMail == open /\ state = "ready" => answer = subject \/ (Kind = "reply" /\ answer = owner)

(* What the user wrote is never replaced *)
KeepsWords == ~spoiled

(* Nothing is offered beside words of their own *)
OnlyWhenBlank == Kind = "reply" /\ written => state = "none"

(* A program runs only while somebody waits for it *)
NobodyInVain == \A program \in programs: open /\ state = "thinking" /\ program[1] = asked

(* One question for each key, and none while it is turned off *)
OnlyOnAKey == asked <= keys
OffMeansOff == ~on => programs = {} /\ ~off_ran
=============================================================================
