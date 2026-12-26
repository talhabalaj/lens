#!/usr/bin/env python3
"""Checks that what Claude or Codex answers is shown only where it was asked for, and never over your words. Run from anywhere:

    .claude/skills/verify-helpers/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-helpers/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-helpers/check.py --again     runs TLC also where it answered this very question before
    .claude/skills/verify-helpers/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["TypeOK", "OfThisMail", "KeepsWords", "OnlyWhenBlank", "NobodyInVain", "OnlyOnAKey", "OffMeansOff"]


def setup(kind, size, broken, fail):
    broken = ", ".join(f'"{it}"' for it in broken)
    return (
        f'CONSTANTS\n  Kind = "{kind}"\n  MaxAsks = {size}\n  MaxMoves = {size}\n  Broken = {{{broken}}}',
        fail,
    )


# name: which of the three, how many questions and moves, the mistakes, rules that must fail. The rest must hold.
TABLE = {
    "code-as-it-is-reply": setup("reply", 4, [], []),
    "code-as-it-is-summary": setup("summary", 4, [], []),
    "code-as-it-is-search": setup("search", 4, [], []),
    "broken-off-later": setup("summary", 2, ["off_later"], ["OffMeansOff"]),
    "broken-detached": setup("search", 2, ["detached"], ["OfThisMail", "NobodyInVain", "OffMeansOff"]),
    "broken-no-leash": setup("reply", 2, ["no_leash"], ["NobodyInVain", "OffMeansOff"]),
    "broken-keeps-offer": setup("reply", 2, ["keeps_offer"], ["OnlyWhenBlank"]),
    "broken-takes-anyway": setup("reply", 2, ["keeps_offer", "takes_anyway"], ["OnlyWhenBlank", "KeepsWords"]),
    "broken-asks-by-itself": setup("reply", 2, ["asks_by_itself"], ["NobodyInVain", "OnlyOnAKey", "OffMeansOff"]),
    "broken-any-page": setup("summary", 2, ["any_page"], ["OfThisMail"]),
}

if __name__ == "__main__":
    main(__doc__, HERE, "Helpers", RULES, TABLE)
