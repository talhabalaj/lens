#!/usr/bin/env python3
"""Checks that a mail shows its text once that is on this Mac. Run from anywhere:

    .claude/skills/verify-texts/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-texts/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-texts/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["TypeOK", "TextIsNoticed", "PageHasText", "TextIsAskedFor", "PageIsOfThisMail"]


def setup(changes, events, broken, fail):
    broken = ", ".join(f'"{it}"' for it in broken)
    return (
        f"CONSTRAINT Few\nCONSTANTS\n  MaxChanges = {changes}\n  MaxEvents = {events}\n  Broken = {{{broken}}}",
        fail,
    )


# name: how many changes and waiting events, the mistakes, rules that must fail. The rest must hold.
TABLE = {
    # One rule fails because of a bug that is not repaired yet, see "Found, not repaired" in SKILL.md
    "code-as-it-is": setup(1, 2, ["results_no_page"], ["PageIsOfThisMail"]),
    # The same code without that bug. All lines below are without it too, so that it hides nothing
    "results-load-their-page": setup(1, 2, [], []),
    "results-load-their-page-larger": setup(2, 3, [], []),
    # Mistakes that Lens really had until December 2026, all together and one at a time
    "as-it-was": setup(1, 2, ["list_forgets", "silent_if_here", "asks_once", "page_stays"], RULES[1:4]),
    "after-the-first-repair": setup(1, 2, ["silent_if_here", "asks_once", "page_stays"], RULES[1:4]),
    "broken-list": setup(1, 2, ["list_forgets"], ["TextIsNoticed"]),
    "broken-silent": setup(1, 2, ["silent_if_here"], ["TextIsNoticed"]),
    "broken-asks-once": setup(1, 2, ["asks_once"], ["TextIsNoticed", "TextIsAskedFor"]),
    "broken-notice": setup(1, 2, ["notice_no_page"], ["PageHasText"]),
    "broken-page": setup(1, 2, ["page_stays"], ["PageHasText"]),
}

main(__doc__, HERE, "Texts", RULES, TABLE)
