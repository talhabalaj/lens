#!/usr/bin/env python3
"""Checks that nothing of an account stays after signing out, or gets into the mailbox of another. Run from anywhere:

    .claude/skills/verify-login/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-login/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-login/check.py --again     runs TLC also where it answered this very question before
    .claude/skills/verify-login/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.dont_write_bytecode = True
from model_check import main

RULES = ["TypeOK", "NothingStays", "OneMailbox", "OwnMail", "StaysOut"]


def setup(threads, logins, crashes, broken, fail):
    threads = ", ".join(f"t{it}" for it in range(threads))
    broken = ", ".join(f'"{it}"' for it in broken)
    return (
        f"CONSTANTS\n  Threads = {{{threads}}}\n  MaxLogins = {logins}\n  MaxCrashes = {crashes}\n  Broken = {{{broken}}}",
        fail,
    )


# name: other threads, how often someone signs in, crashes, the mistakes, rules that must fail. The rest must hold.
TABLE = {
    "code-as-it-is": setup(1, 2, 1, [], []),
    "code-as-it-is-larger": setup(2, 3, 2, [], []),
    "broken-names": setup(1, 2, 1, ["names_unchecked"], ["NothingStays", "OneMailbox"]),
    "broken-clears-last": setup(1, 2, 1, ["clears_last"], ["NothingStays"]),
    "broken-mail": setup(1, 2, 1, ["mail_unchecked"], ["NothingStays", "OneMailbox", "OwnMail"]),
    "broken-no-clear": setup(1, 2, 1, ["no_clear"], ["OneMailbox", "OwnMail"]),
    "broken-rereads-account": setup(1, 2, 1, ["rereads_account"], ["OneMailbox", "OwnMail"]),
}

if __name__ == "__main__":
    main(__doc__, HERE, "Login", RULES, TABLE)
