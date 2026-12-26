#!/usr/bin/env python3
"""Checks that the results of a search are those of its words, complete, and stay where they are. Run from anywhere:

    .claude/skills/verify-search/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-search/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-search/check.py --again     runs TLC also where it answered this very question before
    .claude/skills/verify-search/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["TypeOK", "OfTheseWords", "NothingMissing", "OpensWhatWasFound", "StaysPut", "NothingLeft", "UpToDate"]


def setup(turns, changes, broken, fail):
    broken = ", ".join(f'"{it}"' for it in broken)
    return f"CONSTANTS\n  MaxTurns = {turns}\n  MaxChanges = {changes}\n  Broken = {{{broken}}}", fail


# name: how often the words and the mail change, the mistakes, rules that must fail. The rest must hold.
TABLE = {
    "code-as-it-is": setup(2, 1, [], []),
    "code-as-it-is-larger": setup(3, 2, [], []),
    "broken-any-turn": setup(2, 1, ["any_turn"], ["OfTheseWords", "NothingMissing", "OpensWhatWasFound", "UpToDate"]),
    "broken-tasks-live-on": setup(2, 1, ["tasks_live_on"], ["OfTheseWords", "NothingMissing", "OpensWhatWasFound", "NothingLeft", "UpToDate"]),
    "broken-gmail-first": setup(2, 1, ["gmail_first"], ["NothingMissing"]),
    "broken-starts-again": setup(2, 1, ["starts_again"], ["NothingMissing", "StaysPut"]),
    "broken-opens-old": setup(2, 1, ["opens_old"], ["OpensWhatWasFound"]),
    "broken-enter-stays": setup(2, 1, ["enter_stays"], ["OpensWhatWasFound"]),
    "broken-behind": setup(2, 1, ["behind"], ["UpToDate"]),
    "broken-once": setup(2, 1, ["once"], ["UpToDate"]),
}

if __name__ == "__main__":
    main(__doc__, HERE, "Search", RULES, TABLE)
