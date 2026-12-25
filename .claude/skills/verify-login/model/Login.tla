------------------------------- MODULE Login -------------------------------
(* Signing out, a login that ends by itself, and signing in as the same or as somebody else, while  *)
(* threads of the last session are still in a request, and Lens is closed at any moment.             *)
(*                                                                                                  *)
(* One step here is one step there: one transaction in the database, one change of the Keychain, or  *)
(* one request. ../covered.json names the function of each.                                          *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Threads,     \* that ask Gmail beside mail-sync: mail-prefetch, mail-search, mail-places, mail-outbox
    MaxLogins, MaxCrashes,
    Broken       \* mistakes, see Mistakes

Mistakes == {"names_unchecked",  \* names of labels and own addresses are saved without a look at whose mailbox this is
             "clears_last",      \* signing out deletes the login first and the mail after that
             "mail_unchecked",   \* the same for mail
             "no_clear",         \* signing in as somebody else keeps the mail that is here
             "rereads_account"}  \* a thread asks whose mailbox this is when the answer is there, not before the question
ASSUME Broken \subseteq Mistakes
Is(mistake) == mistake \in Broken

People == {"ann", "bo"}
Nobody == "nobody"

VARIABLES
    token,    \* whose login is in the Keychain
    valid,    \* the logins that Google still takes
    account,  \* `account` in the table `meta`
    mail,     \* whose mail is in the database
    names,    \* whose label names and addresses are
    session,  \* whose threads are at work
    pc, who,  \* thread mail-sync, and who signs in
    asks,     \* what each other thread waits for
    left,     \* the user signed out, and has not signed in since
    logins, crashes

vars == <<token, valid, account, mail, names, session, pc, who, asks, left, logins, crashes>>
disk == <<account, mail, names>>
bounds == <<logins, crashes>>

NoAsk == [by |-> Nobody, account |-> Nobody, what |-> "nothing"]

TypeOK ==
    /\ token \in People \cup {Nobody} /\ account \in People \cup {Nobody} /\ session \in People \cup {Nobody}
    /\ mail \subseteq People /\ names \subseteq People
    /\ pc \in {"idle", "out", "out_revoked", "out_forgotten", "out_cleared", "in", "in_known", "in_ready", "full"}

Init ==
    /\ token = "ann" /\ valid = {"ann"} /\ account = "ann" /\ mail = {"ann"} /\ names = {"ann"} /\ session = "ann"
    /\ pc = "idle" /\ who = Nobody /\ asks = [it \in Threads |-> NoAsk]
    /\ left = FALSE /\ logins = 0 /\ crashes = 0

Clears == account' = Nobody /\ mail' = {} /\ names' = {}

----------------------------------------------------------------------------
(* Worker::sync, which is on the same thread as signing in and out *)
Syncs ==
    /\ pc = "idle" /\ session # Nobody /\ session \in valid
    /\ account = Nobody \/ mail = {} \/ names = {}
    /\ account' = session /\ mail' = mail \cup {session} /\ names' = names \cup {session}
    /\ UNCHANGED <<token, valid, session, pc, who, asks, left, bounds>>

(* Google ends the login, or it lacks a permission. Worker::end_login: the mail stays readable *)
GoogleEnds ==
    /\ session # Nobody /\ session \in valid /\ valid' = valid \ {session}
    /\ UNCHANGED <<token, disk, session, pc, who, asks, left, bounds>>
LoginEnds ==
    /\ pc = "idle" /\ session # Nobody /\ session \notin valid
    /\ session' = Nobody /\ token' = Nobody
    /\ UNCHANGED <<valid, disk, pc, who, asks, left, bounds>>

(* Worker::sign_out *)
SignsOut ==
    /\ pc = "idle" /\ session # Nobody /\ session' = Nobody /\ pc' = "out"
    /\ UNCHANGED <<token, valid, disk, who, asks, left, bounds>>
Revokes ==
    /\ pc = (IF Is("clears_last") THEN "out" ELSE "out_cleared") /\ pc' = "out_revoked"
    /\ \/ valid' = valid \ {token} \/ valid' = valid   \* without a connection
    /\ UNCHANGED <<token, disk, session, who, asks, left, bounds>>
ForgetsLogin ==
    /\ pc = "out_revoked" /\ token' = Nobody
    /\ pc' = (IF Is("clears_last") THEN "out_forgotten" ELSE "idle")
    /\ left' = TRUE
    /\ UNCHANGED <<valid, disk, session, who, asks, bounds>>
ClearsMail ==
    /\ \/ pc = "out_forgotten" /\ pc' = "idle"
       \/ pc = "out" /\ ~Is("clears_last") /\ pc' = "out_cleared"
    /\ Clears
    /\ UNCHANGED <<token, valid, session, who, asks, left, bounds>>

(* Worker::sign_in, log_in *)
SignsIn(person) ==
    /\ pc = "idle" /\ session = Nobody /\ logins < MaxLogins /\ logins' = logins + 1
    /\ pc' = "in" /\ who' = person /\ valid' = valid \cup {person}
    /\ UNCHANGED <<token, disk, session, asks, left, crashes>>
MakesRoom ==
    /\ pc = "in" /\ pc' = "in_known"
    /\ IF account = who \/ Is("no_clear") THEN UNCHANGED disk ELSE Clears
    /\ UNCHANGED <<token, valid, session, who, asks, left, bounds>>
KeepsLogin ==
    /\ pc = "in_known" /\ pc' = "in_ready" /\ token' = who /\ left' = FALSE
    /\ UNCHANGED <<valid, disk, session, who, asks, bounds>>
Connects ==
    /\ pc = "in_ready" /\ pc' = "idle" /\ session' = who /\ who' = Nobody /\ account' = who
    /\ UNCHANGED <<token, valid, mail, names, asks, left, bounds>>

(* And the start of the next run, Worker::run *)
LensEnds ==
    /\ crashes < MaxCrashes /\ crashes' = crashes + 1
    /\ pc' = "idle" /\ who' = Nobody /\ session' = token /\ asks' = [it \in Threads |-> NoAsk]
    /\ UNCHANGED <<token, valid, disk, left, logins>>

----------------------------------------------------------------------------
(* The other threads. Each ends before its next question once the session is over *)
Asks(it, what) ==
    /\ asks[it] = NoAsk /\ session # Nobody /\ session \in valid
    /\ asks' = [asks EXCEPT ![it] = [by |-> session, account |-> account, what |-> what]]
    /\ UNCHANGED <<token, valid, disk, session, pc, who, left, bounds>>

(* Store::save_from, Store::set_label_names, Store::set_senders *)
Saves(it) ==
    LET ask == asks[it]
        mine == account # Nobody /\ (Is("rereads_account") \/ account = ask.account)
    IN /\ ask # NoAsk /\ asks' = [asks EXCEPT ![it] = NoAsk]
       /\ mail' = IF ask.what = "mail" /\ (mine \/ Is("mail_unchecked")) THEN mail \cup {ask.by} ELSE mail
       /\ names' = IF ask.what = "names" /\ (mine \/ Is("names_unchecked")) THEN names \cup {ask.by} ELSE names
       /\ UNCHANGED <<token, valid, account, session, pc, who, left, bounds>>

Next ==
    \/ Syncs \/ GoogleEnds \/ LoginEnds
    \/ SignsOut \/ Revokes \/ ForgetsLogin \/ ClearsMail
    \/ \E person \in People: SignsIn(person)
    \/ MakesRoom \/ KeepsLogin \/ Connects \/ LensEnds
    \/ \E it \in Threads: Saves(it) \/ \E what \in {"mail", "names"}: Asks(it, what)

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
(* Once Lens says that the user is signed out, nothing of theirs is on this Mac, also not a moment later *)
NothingStays == left /\ pc = "idle" => mail = {} /\ names = {}

(* Everything in the database is of one person, the one it names *)
OneMailbox == pc \notin {"in", "out_forgotten"} => mail \cup names \subseteq {account}

(* A session shows the mail of whoever signed in *)
OwnMail == session # Nobody => mail \subseteq {session}

(* A login that was given up in Lens never signs in again by itself *)
StaysOut == left => session = Nobody
=============================================================================
