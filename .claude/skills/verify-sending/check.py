#!/usr/bin/env python3
"""Checks how Lens sends mail. Run from anywhere:

    .claude/skills/verify-sending/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-sending/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-sending/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["NeverTwice", "OnlyAsAsked", "NothingLost", "SentMeansSent"]


def setup(late, lags, broken, bounds, fail, opens_late=False, edits=False):
    versions, drafts, asks = bounds
    return (
        f"CONSTANTS\n  MaxVersion = {versions}\n  MaxDrafts = {drafts}\n  MaxAsks = {asks}\n"
        f"  Late = {str(late).upper()}\n  Lags = {str(lags).upper()}\n  OpensLate = {str(opens_late).upper()}\n  EditsAnytime = {str(edits).upper()}\n  Broken = \"{broken}\"",
        fail,
    )


# name: Late, Lags, Broken, bounds, rules that must fail. The rest must hold.
SMALL = (2, 2, 2)
TABLE = {
    # OnlyAsAsked fails because of a bug that is not repaired yet, see "Found, not repaired" in SKILL.md
    "code-as-it-is": setup(False, False, "nothing", SMALL, ["OnlyAsAsked"], opens_late=True),
    # The same code without that bug. All lines below are without it too, so that it hides nothing
    "opened-in-one-step": setup(False, False, "nothing", SMALL, []),
    "opened-in-one-step-larger": setup(False, False, "nothing", (2, 3, 3), []),
    # Without what SKILL.md assumes about Gmail
    "gmail-acts-later": setup(True, False, "nothing", SMALL, ["OnlyAsAsked"]),
    "gmail-search-lags": setup(False, True, "nothing", SMALL, ["NeverTwice", "OnlyAsAsked"]),
    "phone-edits-while-sending": setup(False, False, "nothing", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"], edits=True),
    # Mistakes put into the code on purpose. A rule that cannot fail proves nothing.
    "broken-take-back": setup(False, False, "take_back_sending", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"]),
    "broken-gone": setup(False, False, "gone_is_ignored", SMALL, ["NeverTwice"]),
    "broken-claim-version": setup(False, False, "claim_any_version", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"]),
    "broken-claim-order": setup(False, False, "claim_not_on_disk", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"]),
    "broken-wait": setup(False, False, "no_wait", SMALL, ["OnlyAsAsked"]),
    "broken-unclear": setup(False, False, "unclear_is_sent", SMALL, ["SentMeansSent"]),
    "broken-import": setup(False, False, "imports_over_open", SMALL, ["OnlyAsAsked"]),
    # Mistakes that Lens really had until December 2026
    "broken-look": setup(False, False, "no_look_among_sent", SMALL, ["NeverTwice", "OnlyAsAsked"]),
    "broken-not-there": setup(False, False, "not_there_apart", SMALL, ["NeverTwice"]),
    "broken-quiet": setup(False, False, "forgets_quietly", SMALL, ["NeverTwice"]),
    "broken-settle": setup(False, False, "settle_apart", SMALL, ["NothingLost"]),
    "broken-look-for": setup(False, False, "look_for_any", SMALL, ["SentMeansSent", "NothingLost"]),
}


main(__doc__, HERE, "Sending", RULES, TABLE)
