"""What the skills with a TLA+ model share: is the model still about the code, and what does TLC say?
Each has a `check.py` with its rules and its table, and calls `main` here.
"""
import concurrent.futures, contextlib, fcntl, hashlib, json, os, re, shutil, subprocess, sys, time, urllib.request
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TLC = "1.7.4"
SHA = "936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88"


# How many run on this computer at the same time. Each may take a processor and 1 GB.
AT_ONCE = min(6, max(2, (os.cpu_count() or 4) // 2))


@contextlib.contextmanager
def turn():
    """Waits until fewer than AT_ONCE run, also those of another check.py or another copy of the repository."""
    places = Path(f"/tmp/lens-tlc-{os.getuid()}")
    places.mkdir(mode=0o700, exist_ok=True)
    while True:
        for number in range(AT_ONCE):
            place = open(places / str(number), "w")
            try:
                # The system lets go of it however this program ends.
                fcntl.flock(place, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                place.close()
                continue
            with place:
                yield
            return
        time.sleep(0.1)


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
    jar = REPO / "target" / "model-check" / f"tla2tools-{TLC}.jar"
    if not jar.exists():
        jar.parent.mkdir(parents=True, exist_ok=True)
        url = f"https://github.com/tlaplus/tlaplus/releases/download/v{TLC}/tla2tools.jar"
        new = jar.with_suffix(f".{os.getpid()}")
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


def confirm(covered, file):
    now = digests(covered)
    if missing := [key for key, digest in now.items() if digest is None]:
        stop("Not found, so name them again in covered.json:\n  " + "\n  ".join(missing))
    dirty = git("status", "--porcelain", "--", *covered["functions"])
    covered["digests"] = now
    covered["sync_commit"] = git("rev-parse", "HEAD")
    covered["sync_has_uncommitted_changes"] = bool(dirty)
    file.write_text(json.dumps(covered, indent=2, ensure_ascii=False) + "\n")
    print(f"In step with {covered['sync_commit'][:12]}" + (" and uncommitted changes" if dirty else ""))


def run(job, here, module, table, tools, again):
    """`rules` is one that should fail, or all that should hold, which take one run together.
    The last thing it returns is whether this was answered before."""
    name, rules = job
    folder = REPO / "target" / here.name / "runs" / f"{name}-{'-'.join(rules)}"
    model = here / "model" / f"{module}.tla"
    setup = f"SPECIFICATION Spec\nCHECK_DEADLOCK FALSE\nINVARIANTS {' '.join(rules)}\n{table[name][0]}\n"
    # One worker tries the same states in the same order, so the same question has the same answer.
    asked = hashlib.sha256("\0".join([SHA, module, model.read_text(), setup]).encode()).hexdigest()
    answered = folder / "answered"
    here_already = answered.exists() and (folder / "tlc.out").exists()
    if not again and here_already and answered.read_text() == asked:
        return *read(folder / "tlc.out"), True
    shutil.rmtree(folder, ignore_errors=True)
    (folder / "tmp").mkdir(parents=True)
    shutil.copy(model, folder)
    (folder / f"{module}.cfg").write_text(setup)
    command = [tools[0], f"-Djava.io.tmpdir={folder / 'tmp'}", "-XX:+UseSerialGC", "-Xmx1g", "-cp", tools[1],
               "tlc2.TLC", "-workers", "1", "-metadir", folder / "meta", f"{module}.tla"]
    try:
        with turn():
            done = subprocess.run(command, cwd=folder, capture_output=True, text=True, timeout=900)
        text = done.stdout + done.stderr
    except subprocess.TimeoutExpired:
        text = "took too long"
    (folder / "tlc.out").write_text(text)
    answer = read(folder / "tlc.out")
    # Not a run that ended early: that says nothing about the model.
    if answer[0] != "error":
        answered.write_text(asked)
    return *answer, False


def read(out):
    """What TLC said: the rule that failed if any, how much it tried, the way there, and where to read it."""
    text, log = out.read_text(), out.relative_to(REPO)
    states = re.findall(r"(\d+) distinct states found, 0 states left", text)
    if broken_rule := re.search(r"Invariant (\w+) is violated", text):
        path = re.findall(r"^State \d+: <(\w+)", text, re.M)
        return broken_rule[1], f"{len(path) - 1} steps", " > ".join(path[1:]), log
    if "No error has been found" in text and states:
        return None, f"{states[-1]} states", "", log
    why = [line for line in text.splitlines() if "rror" in line or "***" in line or "nknown" in line]
    return "error", " ".join(why[:3]) or "TLC did not finish", "", log


def main(doc, here, module, rules, table):
    """`table` has for each name the constants, as the setup of TLC has them, and the rules that must fail."""
    file = here / "covered.json"
    args = sys.argv[1:]
    if again := "--again" in args:
        args.remove("--again")
    covered = json.loads(file.read_text())
    if args == ["--confirm"]:
        return confirm(covered, file)
    names = list(table)
    if len(args) == 2 and args[0] == "--only" and args[1] in table:
        names = [args[1]]
    elif args:
        stop(doc)
    print("Is the model still about this code?")
    same = in_step(covered)
    if same:
        print(f"  yes, all {len(covered['digests'])} functions are as they were at the last sync")
    tools = (java(), tlc())
    jobs = []
    for name in names:
        fail = table[name][1]
        jobs += [(name, (rule,)) for rule in fail]
        if hold := tuple(rule for rule in rules if rule not in fail):
            jobs.append((name, hold))
    with concurrent.futures.ThreadPoolExecutor(AT_ONCE) as pool:
        results = list(pool.map(lambda job: run(job, here, module, table, tools, again), jobs))
    ok, last = True, None
    if known := sum(before for *_, before in results):
        print(f"{known} of {len(jobs)} runs were answered before, for this very model. --again runs them all")
    for (name, tried), (failed, size, path, log, _) in zip(jobs, results):
        if name != last:
            print(name)
            last = name
        should_fail = tried[0] in table[name][1]
        expected = failed == tried[0] if should_fail else failed is None
        ok &= expected
        what = f"{failed} fails" if failed in rules else "holds" if failed is None else failed
        print(f"  {', '.join(tried)}: {what} ({size}), {'as expected' if expected else 'NOT EXPECTED'}")
        if failed and (len(names) == 1 or not expected):
            print(f"    {path}\n    all values: {log}, and the setup is the .cfg beside it")
    if any(failed == "error" for failed, *_ in results):
        stop("TLC could not check the model, so there is no result")
    if not ok:
        stop("The model says something new. See “Reading a result” in SKILL.md", 1)
    if not same:
        stop("The code changed, so this result may be about code that is gone. See “After a change” in SKILL.md", 3)
    print("As expected.")

