------------------------------ MODULE Sending ------------------------------
\* How Lens sends one mail: outbox.rs, sent.rs and the parts of drafts.rs it uses,
\* all in mail-core/src/writing.
\* Each action names the code it stands for. One action is one write to SQLite, or one request to
\* Gmail. The user, Gmail and a crash can come between any two.
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    MaxVersion,  \* how many texts the user writes (drafts.seq)
    MaxDrafts,   \* how many drafts are made at Gmail
    MaxAsks,     \* how many requests to send go out
    Late,        \* TRUE: Gmail may act on a request after the two minutes that find_out waits
    Lags,        \* TRUE: Gmail's search may not know yet what a phone has just sent
    Broken       \* one mistake put into the code, or "nothing"

VARIABLES
    row,       \* the row of `drafts`: here, seq, saved (saved_seq), tried (tried_seq), tok (token),
               \*   gd (gmail_draft, 0 is NULL), name (message_id)
    out,       \* the row of `outbox`: state ("none": no row) and tries,
               \*   as 0 or 1, because the code only asks whether it is 0
    quiet,     \* two minutes have passed since outbox.asked
    gm,        \* the drafts at Gmail, by number: st is "there", "sent" or "deleted"; name
    flying,    \* requests to send that Gmail has not acted on: <<number, draft>>
    asks,      \* how many requests to send went out
    post,      \* where the thread "mail-outbox" is, and its local variables
    ui,        \* "idle", or "settled" with the mistake "settle_apart"
    copies,    \* how often each text went out
    may,       \* how often each text may go out. More than once only if the user was told
    asked,     \* the text the user wants sent, 0 if none
    twice,     \* Lens sent a text once more than it may go out
    wrong,     \* Lens sent something that the user did not ask for
    misled,    \* Lens said "Sent" about a text that never went out
    saidSent,  \* the user said that it was sent
    kept,      \* the user said that it was not sent, so the draft has to stay
    elsewhere  \* the draft was sent or deleted from another device, or Gmail lost it

vars == <<row, out, quiet, gm, flying, asks, post, ui, copies, may, asked, twice, wrong, misled,
          saidSent, kept, elsewhere>>
ghosts == <<copies, may, asked, twice, wrong, misled, saidSent, kept, elsewhere>>
gmail == <<gm, flying, asks>>

Nowhere == <<0, 0>>
NoRow == [here |-> TRUE, seq |-> 1, saved |-> 0, tried |-> 0, tok |-> 1, gd |-> 0, name |-> Nowhere]
Idle == [pc |-> "idle", mode |-> "idle", t |-> 0, p |-> NoRow, seen |-> 0, name |-> Nowhere,
         d |-> 0, ans |-> "none"]

Init ==
    /\ row = NoRow
    /\ out = [state |-> "none", tries |-> 0]
    /\ quiet = FALSE
    /\ gm = <<>> /\ flying = {} /\ asks = 0
    /\ post = Idle /\ ui = "idle"
    /\ copies = [v \in 1..MaxVersion |-> 0] /\ may = [v \in 1..MaxVersion |-> 1]
    /\ asked = 0 /\ twice = FALSE /\ wrong = FALSE /\ misled = FALSE /\ saidSent = FALSE
    /\ kept = FALSE /\ elsewhere = FALSE

\* drafts::detach
Detached(r) ==
    [r EXCEPT !.gd = 0, !.name = Nowhere, !.saved = 0, !.tried = 0, !.tok = @ + 1]
\* The same, for a thread that keeps no name. A token that Gmail never saw is as good as a new one,
\* and counting those would never end.
DetachedAnew(r) ==
    IF \E d \in 1..Len(gm) : gm[d].name[1] = r.tok THEN Detached(r) ELSE [Detached(r) EXCEPT !.tok = r.tok]
\* drafts::saved
Saved(r, seq, name, d) == [r EXCEPT !.saved = seq, !.name = name, !.gd = d]
IsThere(d) == d # 0 /\ gm[d].st = "there"
\* The user hears that the mail may be out already. Sending it again is their choice after that.
Told == may' = [may EXCEPT ![row.seq] = copies[row.seq] + 1]

----------------------------------------------------------------------------
\* The user, on the main thread

\* Store::save_draft. While the draft is in the outbox this makes another draft, which is not here.
UserEdits ==
    /\ ui = "idle" /\ row.here /\ out.state = "none" /\ row.seq < MaxVersion
    /\ row' = [row EXCEPT !.seq = @ + 1]
    /\ UNCHANGED <<out, quiet, gmail, post, ui, ghosts>>

\* Store::send_draft
UserSends ==
    /\ ui = "idle" /\ row.here /\ out.state = "none"
    /\ out' = [state |-> "waiting", tries |-> 0]
    /\ asked' = row.seq /\ kept' = FALSE
    /\ UNCHANGED <<row, quiet, gmail, post, ui, copies, may, twice, wrong, misled, saidSent, elsewhere>>

\* Store::take_back, when it answers `true`
UserTakesBack ==
    /\ ui = "idle"
    /\ out.state \in (IF Broken = "take_back_sending" THEN {"waiting", "sending"} ELSE {"waiting"})
    /\ out' = [state |-> "none", tries |-> 0]
    /\ asked' = 0
    /\ UNCHANGED <<row, quiet, gmail, post, ui, copies, may, twice, wrong, misled, saidSent, kept, elsewhere>>

\* Store::settle_unclear(id, true)
UserSaysSent ==
    /\ ui = "idle" /\ out.state = "unclear"
    /\ out' = [state |-> "none", tries |-> 0] /\ row' = [row EXCEPT !.here = FALSE]
    /\ saidSent' = TRUE /\ asked' = 0
    /\ UNCHANGED <<quiet, gmail, post, ui, copies, may, twice, wrong, misled, kept, elsewhere>>

\* Store::settle_unclear(id, false), one transaction
UserSaysNotSent ==
    /\ ui = "idle" /\ out.state = "unclear"
    /\ out' = [state |-> "none", tries |-> 0]
    /\ asked' = 0 /\ kept' = TRUE /\ Told
    /\ IF Broken = "settle_apart"
       THEN row' = row /\ ui' = "settled"
       ELSE row' = Detached(row) /\ ui' = "idle"
    /\ UNCHANGED <<quiet, gmail, post, copies, twice, wrong, misled, saidSent, elsewhere>>

\* Only for that mistake
SettleDetaches ==
    /\ ui = "settled" /\ ui' = "idle"
    /\ row' = Detached(row)
    /\ UNCHANGED <<out, quiet, gmail, post, ghosts>>

----------------------------------------------------------------------------
\* Gmail and the world

\* Gmail deletes a draft by sending it, in one step.
GmailSends(r) ==
    /\ flying' = flying \ {r}
    /\ LET d == r[2]
           is_heard == post.pc = "asked" /\ r[1] = asks
           text == gm[d].name[2]
       IN IF gm[d].st = "there"
          THEN /\ gm' = [gm EXCEPT ![d].st = "sent"]
               /\ copies' = [copies EXCEPT ![text] = @ + 1]
               /\ twice' = (twice \/ copies[text] >= may[text])
               /\ wrong' = (wrong \/ asked # text)
               /\ post' = IF is_heard THEN [post EXCEPT !.ans = "sent"] ELSE post
          ELSE /\ UNCHANGED <<gm, copies, twice, wrong>>
               /\ post' = IF is_heard THEN [post EXCEPT !.ans = "missing"] ELSE post
    /\ UNCHANGED <<row, out, quiet, asks, ui, may, asked, misled, saidSent, kept, elsewhere>>

RequestIsLost(r) ==
    /\ flying' = flying \ {r}
    /\ UNCHANGED <<row, out, quiet, gm, asks, post, ui, ghosts>>

\* A rate limit, or an answer for which is_refusal is true
GmailRefuses(r, why) ==
    /\ post.pc = "asked" /\ r[1] = asks
    /\ flying' = flying \ {r}
    /\ post' = [post EXCEPT !.ans = why]
    /\ UNCHANGED <<row, out, quiet, gm, asks, ui, ghosts>>

SentElsewhere(d) ==
    /\ IsThere(d)
    /\ gm' = [gm EXCEPT ![d].st = "sent"]
    /\ copies' = [copies EXCEPT ![gm[d].name[2]] = @ + 1]
    /\ elsewhere' = TRUE /\ kept' = FALSE
    /\ UNCHANGED <<row, out, quiet, flying, asks, post, ui, may, asked, twice, wrong, misled, saidSent>>

DeletedElsewhere(d) ==
    /\ IsThere(d)
    /\ gm' = [gm EXCEPT ![d].st = "deleted"]
    /\ elsewhere' = TRUE /\ kept' = FALSE
    /\ UNCHANGED <<row, out, quiet, flying, asks, post, ui, copies, may, asked, twice, wrong, misled, saidSent>>

\* `is_quiet` in Post::find_out. It assumes that Gmail acts on a request within two minutes of
\* outbox.asked or never. `Late` takes that assumption away.
TwoMinutesPass ==
    /\ out.state = "sending" /\ ~quiet
    /\ Late \/ (flying = {} /\ post.pc # "claimed")
    /\ quiet' = TRUE
    /\ UNCHANGED <<row, out, gmail, post, ui, ghosts>>

\* Power fails, or Lens ends. What is on disk and what is under way stays.
Crash ==
    /\ post # Idle \/ ui # "idle"
    /\ post' = Idle /\ ui' = "idle"
    /\ UNCHANGED <<row, out, quiet, gmail, ghosts>>

----------------------------------------------------------------------------
\* The thread "mail-outbox": drafts::upload

At(pc) == post.pc = pc
Goto(pc) == post' = [post EXCEPT !.pc = pc]
AfterUpload == IF post.mode = "send" THEN "ready" ELSE "idle"
\* What the thread does not read any more is cleared, so that TLC has fewer states to look at.
Rest(pc) == IF pc = "idle" THEN Idle ELSE [Idle EXCEPT !.pc = pc, !.mode = post.mode, !.t = post.t]

\* Post::work takes a mail that waits. That it is due is left out: it may go at any time.
SendBegins ==
    /\ At("idle") /\ row.here /\ out.state = "waiting"
    /\ post' = [Idle EXCEPT !.pc = "check", !.mode = "send", !.t = out.tries, !.p = row]
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

\* Post::work saves a draft that has changed.
SaveBegins ==
    /\ At("idle") /\ row.here /\ row.seq # row.saved
    /\ post' = [Idle EXCEPT !.pc = "check", !.mode = "save", !.p = row]
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

\* gmail.find_draft or gmail.draft
UploadAsks ==
    /\ At("check")
    /\ LET p == post.p
           named == {d \in 1..Len(gm) : IsThere(d) /\ gm[d].name = <<p.tok, p.tried>>}
           seen == IF p.gd # 0 THEN IF IsThere(p.gd) THEN p.gd ELSE 0
                   ELSE IF p.tried > 0 /\ named # {} THEN CHOOSE d \in named : TRUE
                   ELSE 0
       IN post' = [post EXCEPT !.pc = "decide", !.seen = seen,
                               !.name = IF seen = 0 THEN Nowhere ELSE gm[seen].name]
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

\* Gmail was given the draft as it is now, nobody heard so, and it is not there.
MaySent(p) == p.tried = p.seq /\ p.saved # p.seq /\ post.seen = 0 /\ Broken # "no_look_among_sent"

\* drafts::is_sent, by name or by text. With `Lags` Gmail's search may not know the mail yet.
UploadLooks ==
    /\ At("decide") /\ MaySent(post.p)
    /\ LET p == post.p
           is_out == \/ copies[p.seq] > 0
                     \/ \E d \in 1..Len(gm) : gm[d].st = "sent" /\ gm[d].name = <<p.tok, p.tried>>
           \* Found while saving: drafts::set_refused. Nobody is told, so nothing is forgotten.
           found == IF post.mode = "send" \/ Broken = "forgets_quietly" THEN "sent" ELSE "idle"
       IN \/ is_out /\ post' = Rest(found)
          \/ (~is_out \/ Lags) /\ Goto("decide_after")
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

UploadDecides ==
    /\ \/ At("decide") /\ ~MaySent(post.p)
       \/ At("decide_after")
    /\ LET p == post.p
           ours == <<p.tok, p.tried>>
           gone == p.gd # 0 /\ post.seen = 0 /\ p.saved = p.seq /\ Broken # "gone_is_ignored"
           now == IF p.gd = 0 THEN IF post.seen # 0 THEN Saved(row, p.tried, ours, post.seen) ELSE row
                  ELSE IF post.seen = 0 THEN Detached(row)
                  ELSE IF post.name = p.name THEN row
                  ELSE IF post.name = ours THEN Saved(row, p.tried, ours, post.seen)
                  ELSE Detached(row)
       IN IF gone
          THEN row' = row /\ post' = Rest(IF post.mode = "send" THEN "gone" ELSE "idle")
          ELSE /\ row' = now
               /\ post' = IF now.saved = now.seq THEN Rest(AfterUpload)
                          ELSE [Rest("try") EXCEPT !.p.seq = p.seq, !.p.tok = now.tok, !.p.gd = now.gd]
    /\ UNCHANGED <<out, quiet, gmail, ui, ghosts>>

\* tried_seq, before the request
UploadTries ==
    /\ At("try") /\ Goto("save")
    /\ row' = [row EXCEPT !.tried = post.p.seq]
    /\ UNCHANGED <<out, quiet, gmail, ui, ghosts>>

\* gmail.save_draft. The answer may get lost.
UploadSaves(heard) ==
    /\ At("save")
    /\ LET p == post.p
           name == <<p.tok, p.seq>>
           d == IF p.gd = 0 THEN Len(gm) + 1 ELSE p.gd
       IN /\ p.gd = 0 => Len(gm) < MaxDrafts
          /\ p.gd # 0 => IsThere(p.gd)
          /\ gm' = IF p.gd = 0 THEN Append(gm, [st |-> "there", name |-> name])
                   ELSE [gm EXCEPT ![d].name = name]
          /\ post' = IF heard
                      THEN [Rest("record") EXCEPT !.p.seq = p.seq, !.seen = d, !.name = name]
                      ELSE Idle
    /\ UNCHANGED <<row, out, quiet, flying, asks, ui, ghosts>>

UploadRecords ==
    /\ At("record")
    /\ row' = Saved(row, post.p.seq, post.name, post.seen)
    /\ post' = IF row.seq = post.p.seq THEN Rest(AfterUpload) ELSE Idle
    /\ UNCHANGED <<out, quiet, gmail, ui, ghosts>>

\* Offline, or a stumble: tried again later. Post::later leaves the state as it is.
UploadFails ==
    /\ post.pc \in {"check", "decide", "save"}
    /\ post' = Idle
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

----------------------------------------------------------------------------
\* The same thread: Post::send

\* Store::give_back
GivenBack == out' = [state |-> "none", tries |-> 0] /\ asked' = 0 /\ post' = Idle

\* Post::returned: a refusal while saving, too many stumbles, or wanted_elsewhere
SendGivesUp ==
    /\ post.mode = "send" /\ post.pc \in {"check", "decide", "save", "ready"}
    /\ GivenBack
    /\ UNCHANGED <<row, quiet, gmail, ui, copies, may, twice, wrong, misled, saidSent, kept, elsewhere>>

\* Post::not_there: Upload::Sent, or Upload::Gone and tries is 0. Store::give_back_as_new writes it
\* all in one transaction, and nothing if the user has taken it back, because then nobody is told.
NotThere ==
    /\ At("sent") \/ (At("gone") /\ post.t = 0)
    /\ IF Broken \in {"not_there_apart", "forgets_quietly"}
       THEN /\ row' = DetachedAnew(row) /\ UNCHANGED <<out, asked, may>>
            /\ IF post.mode = "send" THEN Goto("not_there_later") ELSE post' = Idle
       ELSE IF out.state = "waiting"
       THEN row' = DetachedAnew(row) /\ GivenBack /\ Told
       ELSE post' = Idle /\ UNCHANGED <<row, out, asked, may>>
    /\ UNCHANGED <<quiet, gmail, ui, copies, twice, wrong, misled, saidSent, kept, elsewhere>>

\* Only for that mistake
NotThereLater ==
    /\ At("not_there_later") /\ GivenBack /\ Told
    /\ UNCHANGED <<row, quiet, gmail, ui, copies, twice, wrong, misled, saidSent, kept, elsewhere>>

\* Upload::Gone after a try: Store::look_for, unless the user has sent it anew since.
GoneLooks ==
    /\ At("gone") /\ post.t > 0
    /\ out' = IF \/ out.state = "waiting" /\ out.tries = post.t
                 \/ out.state # "none" /\ Broken = "look_for_any"
              THEN [out EXCEPT !.state = "sending"] ELSE out
    /\ post' = Idle
    /\ UNCHANGED <<row, quiet, gmail, ui, ghosts>>

SendReadsPlace ==
    /\ At("ready")
    /\ post' = IF row.gd = 0 THEN Idle ELSE [Idle EXCEPT !.pc = "claim", !.d = row.gd]
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

\* Store::claim
Claim ==
    /\ At("claim")
    /\ IF /\ row.here /\ out.state = "waiting" /\ row.gd # 0
          /\ row.seq = row.saved \/ Broken = "claim_any_version"
       THEN /\ quiet' = FALSE /\ Goto("claimed")
            /\ out' = [state |-> IF Broken = "claim_not_on_disk" THEN "waiting" ELSE "sending",
                       tries |-> 1]
       ELSE post' = Idle /\ UNCHANGED <<out, quiet>>
    /\ UNCHANGED <<row, gmail, ui, ghosts>>

\* gmail.send_draft(&draft)
Ask ==
    /\ At("claimed") /\ asks < MaxAsks
    /\ asks' = asks + 1 /\ flying' = flying \cup {<<asks + 1, post.d>>}
    /\ post' = [post EXCEPT !.pc = "asked", !.ans = "none"]
    /\ UNCHANGED <<row, out, quiet, gm, ui, ghosts>>

\* Error::SignedOut: there was no request
AskHasNoLogin ==
    /\ At("claimed")
    /\ out' = [out EXCEPT !.state = "waiting"] /\ post' = Idle
    /\ UNCHANGED <<row, quiet, gmail, ui, ghosts>>

\* Post::done
Done ==
    /\ At("found") \/ (At("asked") /\ post.ans = "sent")
    /\ row' = [row EXCEPT !.here = FALSE] /\ out' = [state |-> "none", tries |-> 0]
    /\ asked' = 0 /\ post' = Idle /\ misled' = (misled \/ copies[row.seq] = 0)
    /\ UNCHANGED <<quiet, gmail, ui, copies, may, twice, wrong, saidSent, kept, elsewhere>>

\* Error::is_rate_limit
HearsLimit ==
    /\ At("asked") /\ post.ans = "limit"
    /\ out' = [out EXCEPT !.state = "waiting"] /\ post' = Idle
    /\ UNCHANGED <<row, quiet, gmail, ui, ghosts>>

\* is_refusal
HearsRefusal ==
    /\ At("asked") /\ post.ans = "refused" /\ GivenBack
    /\ UNCHANGED <<row, quiet, gmail, ui, copies, may, twice, wrong, misled, saidSent, kept, elsewhere>>

\* No answer, 5xx, or 404: Post::find_out_soon
HearsNothing ==
    /\ At("asked") /\ post.ans \notin {"limit", "refused"}
    /\ post' = Idle
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

----------------------------------------------------------------------------
\* The same thread: Post::find_out

FindOutBegins ==
    /\ At("idle") /\ row.here /\ out.state = "sending"
    /\ Goto("look")
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

\* Post::find_sent: by message_id, or by the text if the draft is gone. Gmail's search may not know
\* a new message yet, so LooksInVain is always possible too.
LooksAndFinds ==
    /\ post.pc \in {"look", "look_again"}
    /\ \/ \E d \in 1..Len(gm) : gm[d].st = "sent" /\ gm[d].name = row.name
       \/ copies[row.seq] > 0 /\ ~IsThere(row.gd)
    /\ Goto("found")
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

LooksInVain ==
    /\ post.pc \in {"look", "look_again"}
    /\ post' = IF At("look_again") THEN [post EXCEPT !.pc = "unclear"]
               ELSE IF quiet \/ Broken = "no_wait" THEN [post EXCEPT !.pc = "ask_draft"]
               ELSE Idle
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

\* gmail.draft
AsksForDraft ==
    /\ At("ask_draft")
    /\ Goto(IF IsThere(row.gd) THEN "still_there" ELSE "look_again")
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

WaitsAgain ==
    /\ At("still_there")
    /\ out' = [out EXCEPT !.state = "waiting"] /\ post' = Idle
    /\ UNCHANGED <<row, quiet, gmail, ui, ghosts>>

IsUnclear ==
    /\ At("unclear") /\ post' = Idle
    /\ IF Broken = "unclear_is_sent"
       THEN /\ out' = [state |-> "none", tries |-> 0] /\ row' = [row EXCEPT !.here = FALSE]
            /\ misled' = (misled \/ copies[row.seq] = 0)
       ELSE /\ out' = [out EXCEPT !.state = "unclear"] /\ row' = row /\ misled' = misled
    /\ UNCHANGED <<quiet, gmail, ui, copies, may, asked, twice, wrong, saidSent, kept, elsewhere>>

----------------------------------------------------------------------------
\* The same thread: drafts::pull, for a draft that is not in Gmail's list

PullReads ==
    /\ At("idle") /\ row.here /\ row.gd # 0 /\ row.seq = row.saved /\ row.tried <= row.saved
    /\ out.state = "none"
    /\ post' = [Idle EXCEPT !.pc = "pull_ask", !.mode = "pull", !.d = row.gd]
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

PullAsks ==
    /\ At("pull_ask")
    /\ post' = IF IsThere(post.d) THEN Idle ELSE [post EXCEPT !.pc = "pull_delete"]
    /\ UNCHANGED <<row, out, quiet, gmail, ui, ghosts>>

PullDeletes ==
    /\ At("pull_delete") /\ post' = Idle
    /\ row' = IF row.seq = row.saved /\ out.state = "none" THEN [row EXCEPT !.here = FALSE] ELSE row
    /\ UNCHANGED <<out, quiet, gmail, ui, ghosts>>

----------------------------------------------------------------------------
\* Each with a name of its own, which TLC shows in a path.
RequestArrives == \E r \in flying : GmailSends(r)
RequestGetsLost == \E r \in flying : RequestIsLost(r)
GmailLimits == \E r \in flying : GmailRefuses(r, "limit")
GmailSaysNo == \E r \in flying : GmailRefuses(r, "refused")
PhoneSends == \E d \in 1..Len(gm) : SentElsewhere(d)
PhoneDeletes == \E d \in 1..Len(gm) : DeletedElsewhere(d)
UploadIsHeard == UploadSaves(TRUE)
UploadAnswerIsLost == UploadSaves(FALSE)

Next ==
    \/ UserEdits \/ UserSends \/ UserTakesBack \/ UserSaysSent \/ UserSaysNotSent \/ SettleDetaches
    \/ RequestArrives \/ RequestGetsLost \/ GmailLimits \/ GmailSaysNo
    \/ PhoneSends \/ PhoneDeletes \/ TwoMinutesPass \/ Crash
    \/ SendBegins \/ SaveBegins \/ UploadAsks \/ UploadLooks \/ UploadDecides \/ UploadTries
    \/ UploadIsHeard \/ UploadAnswerIsLost \/ UploadRecords \/ UploadFails
    \/ SendGivesUp \/ NotThere \/ NotThereLater \/ GoneLooks \/ SendReadsPlace \/ Claim \/ Ask
    \/ AskHasNoLogin \/ Done \/ HearsLimit \/ HearsRefusal \/ HearsNothing
    \/ FindOutBegins \/ LooksAndFinds \/ LooksInVain \/ AsksForDraft \/ WaitsAgain \/ IsUnclear
    \/ PullReads \/ PullAsks \/ PullDeletes

Spec == Init /\ [][Next]_vars

----------------------------------------------------------------------------
\* Lens never sends a text that went out already, from here or from another device, unless the user
\* was told that it may be out and sent it again.
NeverTwice == ~twice

\* Lens sends only what the user wants sent at that moment, in the words they saw last.
\* A mail that was taken back stays back.
OnlyAsAsked == ~wrong

\* A mail leaves the Mac only if it was sent, the user said so, or another device removed it. What
\* the user said was not sent is still there as a draft.
NothingLost ==
    ~row.here => \/ copies[row.seq] > 0 \/ saidSent
                 \/ elsewhere /\ ~kept

\* "Sent" is only said about a mail that went out.
SentMeansSent == ~misled
=============================================================================
