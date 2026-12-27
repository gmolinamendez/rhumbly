#!/usr/bin/env python3
"""Measures Rhumbly indexing and query times on the pinned corpus. Rhumbly only: no other tool runs and no accuracy is scored.

Usage: measure.py CORPUS_REPOS_DIR OUTPUT_DIR [REPO_ID ...]

Every repository is copied to a temporary folder first, so the pinned checkouts stay unchanged. Repositories run one
at a time. Each command is a new CLI process, timed from start to exit. Failures are recorded, never dropped.
"""
import json, os, platform, random, shutil, subprocess, sys, tempfile, time, tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
EXTENSIONS = {".rs", ".cs", ".php", ".ts", ".tsx", ".mts", ".cts", ".js", ".jsx", ".mjs", ".cjs", ".py", ".go"}
SYMBOLS_PER_REPOSITORY = 10
SEED = 42
TIMEOUT_SECONDS = 300


def run(arguments, directory):
    """Returns milliseconds, exit code, and the output (or the error text of a failed process)."""
    start = time.perf_counter()
    try:
        done = subprocess.run(["rhumbly", *arguments], cwd=directory, capture_output=True, text=True, timeout=TIMEOUT_SECONDS)
        code, output, error = done.returncode, done.stdout, done.stderr
    except subprocess.TimeoutExpired:
        code, output, error = "timeout", "", f"stopped after {TIMEOUT_SECONDS} s"
    return round((time.perf_counter() - start) * 1000, 1), code, output if code == 0 else error


def source_size(directory):
    """Counts tracked files and lines in the seven supported languages."""
    names = subprocess.run(["git", "ls-files", "-z"], cwd=directory, capture_output=True, check=True).stdout.split(b"\0")
    paths = [directory / os.fsdecode(n) for n in names if n and Path(os.fsdecode(n)).suffix in EXTENSIONS]
    paths = [p for p in paths if p.is_file() and not p.is_symlink()]
    return len(paths), sum(p.read_bytes().count(b"\n") for p in paths)


def symbol_names(directory):
    """Picks functions and methods, because `callers` does not apply to other kinds."""
    _, code, output = run(["query", "--match", "MATCH (s:symbol) WHERE s.kind IN ['function', 'method'] RETURN DISTINCT s.name AS name LIMIT 1000", "--format", "json"], directory)
    names = sorted({n for n in find_names(json.loads(output)) if len(n) > 3}) if code == 0 else []
    return random.Random(SEED).sample(names, min(SYMBOLS_PER_REPOSITORY, len(names)))


def find_names(value):
    if isinstance(value, dict):
        for key, inner in value.items():
            if key == "name" and isinstance(inner, str):
                yield inner
            else:
                yield from find_names(inner)
    elif isinstance(value, list):
        for inner in value:
            yield from find_names(inner)


def measure(entry, source, scratch):
    directory = Path(scratch) / entry["id"]
    subprocess.run(["cp", "-Rc" if sys.platform == "darwin" else "-R", str(source), str(directory)], check=True)
    shutil.rmtree(directory / ".git" / "rhumbly", ignore_errors=True)
    files, lines = source_size(directory)
    row = {"id": entry["id"], "language": entry["language"], "sha": entry["sha"], "source_files": files, "source_lines": lines, "queries": []}
    run(["init"], directory)
    row["first_index_ms"], row["first_index_exit"], report = run(["index", "--format", "json"], directory)
    row["index_report"] = json.loads(report) if row["first_index_exit"] == 0 else report[:200]
    row["unchanged_index_ms"], row["unchanged_index_exit"], _ = run(["index"], directory)
    database = directory / ".git" / "rhumbly" / "index.sqlite"
    row["index_bytes"] = database.stat().st_size if database.exists() else None
    for name in symbol_names(directory):
        for command in (["symbol", name], ["callers", name], ["refs", name], ["search", name, "--mode", "literal"]):
            milliseconds, code, output = run(command, directory)
            row["queries"].append({"command": command[0], "ms": milliseconds, "exit": code, "error": None if code == 0 else output[:200]})
    shutil.rmtree(directory)
    return row


def environment():
    def value(name):
        return subprocess.run(["sysctl", "-n", name], capture_output=True, text=True).stdout.strip()
    mac = sys.platform == "darwin"
    return {"rhumbly": subprocess.run(["rhumbly", "--version"], capture_output=True, text=True).stdout.strip(),
            "rhumbly_commit": subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip(),
            "cpu": value("machdep.cpu.brand_string") if mac else platform.processor(), "cores": os.cpu_count(),
            "memory_bytes": int(value("hw.memsize")) if mac else None, "os": platform.platform(), "seed": SEED,
            "cache_state": "first index has no Rhumbly index; the operating system file cache is not cleared"}


def main():
    source, output, only = Path(sys.argv[1]), Path(sys.argv[2]), set(sys.argv[3:])
    output.mkdir(parents=True, exist_ok=True)
    entries = tomllib.loads((ROOT / "eval/corpus/repos.toml").read_text())["repos"]
    (output / "env.json").write_text(json.dumps(environment(), indent=1) + "\n")
    with tempfile.TemporaryDirectory(prefix="rhumbly-measure-") as scratch, open(output / "raw.jsonl", "a") as raw:
        for entry in entries:
            if only and entry["id"] not in only:
                continue
            started = time.time()
            row = measure(entry, source / entry["id"], scratch)
            raw.write(json.dumps(row) + "\n"); raw.flush()
            print(f"{row['id']}: {row['source_lines']} lines, first index {row['first_index_ms']} ms, {time.time() - started:.0f} s", flush=True)


if __name__ == "__main__":
    main()
