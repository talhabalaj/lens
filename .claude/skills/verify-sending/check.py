#!/usr/bin/env python3
"""Checks how Lens sends mail. Run from anywhere:

    .claude/skills/verify-sending/check.py             is the model still about this code, and does it hold?
    .claude/skills/verify-sending/check.py --only NAME runs one line of the table and prints its path
    .claude/skills/verify-sending/check.py --confirm   you read the changed functions and the model fits them

Exit: 0 as expected, 1 the model says something new, 2 cannot run, 3 the code changed since the last sync.
"""
import concurrent.futures, hashlib, json, os, re, shutil, subprocess, sys, urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
WORK = REPO / "target" / "verify-sending"
COVERED = HERE / "covered.json"
TLC = "1.7.4"
SHA = "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"
RULES = ["NeverTwice", "OnlyAsAsked", "NothingLost", "SentMeansSent"]

# name: (Late, Lags, Broken, bounds, rules that must fail). The rest must hold.
SMALL = (2, 2, 2)
TABLE = {
    "code-as-it-is": (False, False, "nothing", SMALL, []),
    "code-as-it-is-larger": (False, False, "nothing", (2, 3, 3), []),
    # Without what SKILL.md assumes about Gmail
    "gmail-acts-later": (True, False, "nothing", SMALL, ["OnlyAsAsked"]),
    "gmail-search-lags": (False, True, "nothing", SMALL, ["NeverTwice", "OnlyAsAsked"]),
    # Mistakes put into the code on purpose. A rule that cannot fail proves nothing.
    "broken-take-back": (False, False, "take_back_sending", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"]),
    "broken-gone": (False, False, "gone_is_ignored", SMALL, ["NeverTwice"]),
    "broken-claim-version": (False, False, "claim_any_version", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"]),
    "broken-claim-order": (False, False, "claim_not_on_disk", SMALL, ["OnlyAsAsked", "NothingLost", "SentMeansSent"]),
    "broken-wait": (False, False, "no_wait", SMALL, ["OnlyAsAsked"]),
    "broken-unclear": (False, False, "unclear_is_sent", SMALL, ["SentMeansSent"]),
    # Mistakes that Lens really had until December 2026
    "broken-look": (False, False, "no_look_among_sent", SMALL, ["NeverTwice", "OnlyAsAsked"]),
    "broken-not-there": (False, False, "not_there_apart", SMALL, ["NeverTwice"]),
    "broken-quiet": (False, False, "forgets_quietly", SMALL, ["NeverTwice"]),
    "broken-settle": (False, False, "settle_apart", SMALL, ["NothingLost"]),
    "broken-look-for": (False, False, "look_for_any", SMALL, ["SentMeansSent", "NothingLost"]),
}


def stop(why, code=2):
    print(why)
    sys.exit(code)


def java():
    for path in [os.environ.get("JAVA"), "java", "/opt/homebrew/opt/openjdk/bin/java"]:
        if path and shutil.which(path):
            if subprocess.run([path, "-version"], capture_output=True).returncode == 0:
                return path
    stop("Needs Java 11 or later: brew install openjdk, or set JAVA to a java program")


def tlc():
    jar = WORK / f"tla2tools-{TLC}.jar"
    if not jar.exists():
        WORK.mkdir(parents=True, exist_ok=True)
        url = f"https://github.com/tlaplus/tlaplus/releases/download/v{TLC}/tla2tools.jar"
        new = jar.with_suffix(".new")
        with urllib.request.urlopen(url, timeout=60) as answer:
            new.write_bytes(answer.read())
        new.rename(jar)
    if hashlib.sha256(jar.read_bytes()).hexdigest() != SHA:
        stop(f"{jar} is not TLC {TLC}. Look at it, delete it and run this again")
    return jar


def function(text, name):
    """The text of a function as rustfmt lays it out, without comments."""
    kind, _, short = name.rpartition("::")
    if kind:
        at = re.search(rf"^impl(<[^>]*>)? {re.escape(kind)}(<[^>]*>)? \{{$", text, re.M)
        if not at:
            return None
        end = text.index("\n}\n", at.end())
        # The block that has it: there may be several for one type.
        while not re.search(rf"\bfn {short}\b", text[at.start():end]):
            at = re.compile(rf"^impl(<[^>]*>)? {re.escape(kind)}(<[^>]*>)? \{{$", re.M).search(text, end)
            if not at:
                return None
            end = text.index("\n}\n", at.end())
        text = text[at.start():end + 3]
    at = re.search(rf"^( *)(pub(\([a-z]+\))? )?fn {short}(<[^>]*>)?\(", text, re.M)
    if not at:
        return None
    end = text.index(f"\n{at[1]}}}\n", at.start())
    lines = text[at.start():end].splitlines()
    return "\n".join(line for line in lines if not line.lstrip().startswith("//"))


def digests(covered):
    found = {}
    for file, functions in covered["functions"].items():
        path = REPO / file
        text = path.read_text() if path.exists() else ""
        for name in functions:
            body = function(text, name)
            found[f"{file} {name}"] = body and hashlib.sha256(body.encode()).hexdigest()[:16]
    return found


def git(*args):
    return subprocess.run(["git", "-C", REPO, *args], capture_output=True, text=True).stdout.strip()


def in_step(covered):
    now, ok = digests(covered), True
    for key, digest in now.items():
        if digest != covered["digests"].get(key):
            file, name = key.split(" ", 1)
            what = "is gone or renamed" if digest is None else "changed"
            print(f"  {file}: {name} {what}. In the model: {covered['functions'][file][name]}")
            ok = False
    return ok


def confirm(covered):
    now = digests(covered)
    if missing := [key for key, digest in now.items() if digest is None]:
        stop("Not found, so name them again in covered.json:\n  " + "\n  ".join(missing))
    dirty = git("status", "--porcelain", "--", *covered["functions"])
    covered["digests"] = now
    covered["sync_commit"] = git("rev-parse", "HEAD")
    covered["sync_has_uncommitted_changes"] = bool(dirty)
    COVERED.write_text(json.dumps(covered, indent=2, ensure_ascii=False) + "\n")
    print(f"In step with {covered['sync_commit'][:12]}" + (" and uncommitted changes" if dirty else ""))


def run(job, tools):
    """`rules` is one that should fail, or all that should hold, which take one run together."""
    name, rules = job
    late, lags, broken, (versions, drafts, asks), _ = TABLE[name]
    folder = WORK / "runs" / f"{name}-{'-'.join(rules)}"
    shutil.rmtree(folder, ignore_errors=True)
    (folder / "tmp").mkdir(parents=True)
    shutil.copy(HERE / "model" / "Sending.tla", folder)
    (folder / "Sending.cfg").write_text(
        f"SPECIFICATION Spec\nCHECK_DEADLOCK FALSE\nINVARIANTS {' '.join(rules)}\nCONSTANTS\n"
        f"  MaxVersion = {versions}\n  MaxDrafts = {drafts}\n  MaxAsks = {asks}\n"
        f"  Late = {str(late).upper()}\n  Lags = {str(lags).upper()}\n  Broken = \"{broken}\"\n"
    )
    command = [tools[0], f"-Djava.io.tmpdir={folder / 'tmp'}", "-XX:+UseSerialGC", "-Xmx1g", "-cp", tools[1],
               "tlc2.TLC", "-workers", "1", "-metadir", folder / "meta", "Sending.tla"]
    try:
        done = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=240)
        text = done.stdout + done.stderr
    except subprocess.TimeoutExpired:
        text = "took too long"
    (folder / "tlc.out").write_text(text)
    states = re.findall(r"(\d+) distinct states found, 0 states left", text)
    log = (folder / "tlc.out").relative_to(REPO)
    if broken_rule := re.search(r"Invariant (\w+) is violated", text):
        path = re.findall(r"^State \d+: <(\w+)", text, re.M)
        return broken_rule[1], f"{len(path) - 1} steps", " > ".join(path[1:]), log
    if "No error has been found" in text and states:
        return None, f"{states[-1]} states", "", log
    why = [line for line in text.splitlines() if "rror" in line or "***" in line or "nknown" in line]
    return "error", " ".join(why[:3]) or "TLC did not finish", "", log


def main():
    args = sys.argv[1:]
    covered = json.loads(COVERED.read_text())
    if args == ["--confirm"]:
        return confirm(covered)
    names = list(TABLE)
    if len(args) == 2 and args[0] == "--only" and args[1] in TABLE:
        names = [args[1]]
    elif args:
        stop(__doc__)
    print("Is the model still about this code?")
    same = in_step(covered)
    if same:
        print(f"  yes, all {len(covered['digests'])} functions are as they were at the last sync")
    tools = (java(), tlc())
    jobs = []
    for name in names:
        fail = TABLE[name][4]
        jobs += [(name, (rule,)) for rule in fail]
        if hold := tuple(rule for rule in RULES if rule not in fail):
            jobs.append((name, hold))
    with concurrent.futures.ThreadPoolExecutor(min(6, max(2, (os.cpu_count() or 4) // 2))) as pool:
        results = list(pool.map(lambda job: run(job, tools), jobs))
    ok, last = True, None
    for (name, rules), (failed, size, path, log) in zip(jobs, results):
        if name != last:
            print(name)
            last = name
        should_fail = rules[0] in TABLE[name][4]
        expected = failed == rules[0] if should_fail else failed is None
        ok &= expected
        what = f"{failed} fails" if failed in RULES else "holds" if failed is None else failed
        print(f"  {', '.join(rules)}: {what} ({size}), {'as expected' if expected else 'NOT EXPECTED'}")
        if failed and (len(names) == 1 or not expected):
            print(f"    {path}\n    all values: {log}, and the setup is Sending.cfg beside it")
    if any(failed == "error" for failed, *_ in results):
        stop("TLC could not check the model, so there is no result")
    if not ok:
        stop("The model says something new. See “Reading a result” in SKILL.md", 1)
    if not same:
        stop("The code changed, so this result may be about code that is gone. See “After a change” in SKILL.md", 3)
    print("As expected.")


main()
