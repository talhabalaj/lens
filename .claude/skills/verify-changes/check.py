#!/usr/bin/env python3
"""Checks that what the user does to mail reaches Gmail, and that both agree in the end. Run from anywhere:

    .claude/skills/verify-changes/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-changes/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-changes/check.py --again     runs TLC also where it answered this very question before
    .claude/skills/verify-changes/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["TypeOK", "SameAsGmail", "WishCounts", "WishStays", "CanGoOn"]


def setup(bounds, broken, fail):
    acts, phone, crashes = bounds
    broken = ", ".join(f'"{it}"' for it in broken)
    return (
        f"CONSTANTS\n  MaxActs = {acts}\n  MaxPhone = {phone}\n  MaxCrashes = {crashes}\n  Broken = {{{broken}}}",
        fail,
    )


SMALL = (2, 1, 1)
# name: how often the user, the phone and a crash, the mistakes, rules that must fail. The rest must hold.
TABLE = {
    "code-as-it-is": setup(SMALL, [], []),
    "code-as-it-is-larger": setup((3, 2, 0), [], []),
    "broken-undo": setup(SMALL, ["undo_forgets"], ["SameAsGmail", "WishCounts", "WishStays"]),
    "broken-deaf": setup(SMALL, ["deaf"], ["SameAsGmail"]),
    "broken-two-writes": setup(SMALL, ["two_writes"], ["SameAsGmail"]),
    "broken-restart-apart": setup(SMALL, ["restart_apart"], ["SameAsGmail", "CanGoOn"]),
    "broken-in-parts": setup(SMALL, ["in_parts"], ["WishCounts", "WishStays"]),
    "broken-not-fresh": setup(SMALL, ["not_fresh"], ["WishCounts", "WishStays"]),
    "broken-sync-wins": setup(SMALL, ["sync_wins"], ["WishCounts", "WishStays"]),
    "broken-forgets-newer": setup(SMALL, ["forgets_newer"], ["SameAsGmail", "WishCounts", "WishStays"]),
    "broken-history-first": setup(SMALL, ["history_first"], ["SameAsGmail"]),
}

if __name__ == "__main__":
    main(__doc__, HERE, "Changes", RULES, TABLE)
