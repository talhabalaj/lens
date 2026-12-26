#!/usr/bin/env python3
"""Checks that new mail is told once, only if it is wanted, and that the notification goes when it was read. Run from anywhere:

    .claude/skills/verify-notices/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-notices/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-notices/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["TypeOK", "ToldOnce", "OnlyWanted", "GoesWhenRead", "NotMissed", "ListIsRight"]


def setup(everything, primary, crashes, broken, fail):
    broken = ", ".join(f'"{it}"' for it in broken)
    flag = lambda it: str(it).upper()
    return (
        f"CONSTANTS\n  All = {flag(everything)}\n  IsPrimary = {flag(primary)}\n  MaxPhone = 1\n"
        f"  MaxCrashes = {crashes}\n  Broken = {{{broken}}}",
        fail,
    )


# name: tell of all mail, or of the primary tab; whether this mail is in it; crashes; the mistakes; rules
# that must fail. The rest must hold.
TABLE = {
    "code-as-it-is-primary": setup(False, True, 1, [], []),
    "code-as-it-is-other": setup(False, False, 1, [], []),
    "code-as-it-is-all": setup(True, True, 1, [], []),
    "code-as-it-is-all-other": setup(True, False, 1, [], []),
    "broken-told-forgotten": setup(True, True, 1, ["told_forgotten"], ["ToldOnce"]),
    "broken-history-first": setup(False, True, 0, ["history_first"], ["NotMissed"]),
    "broken-no-unsorted": setup(False, True, 0, ["no_unsorted"], ["NotMissed"]),
    "broken-tells-blindly": setup(False, True, 0, ["tells_blindly"], ["OnlyWanted"]),
    "broken-tells-twice": setup(True, True, 0, ["tells_twice"], ["ToldOnce"]),
    "broken-tells-rows-only": setup(False, True, 0, ["tells_rows_only"], ["GoesWhenRead", "ListIsRight"]),
    "broken-never-withdrawn": setup(False, True, 0, ["never_withdrawn"], ["GoesWhenRead"]),
}

if __name__ == "__main__":
    main(__doc__, HERE, "Notices", RULES, TABLE)
