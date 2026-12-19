#!/usr/bin/env python3
"""The complete local test run: everything CI checks for the web app and backend.

Exits 0 only if every part in PARTS ran and passed. A part that was never
started, a Go package without a result or a test that skipped itself without
being listed in ALLOWED_SKIPS fails the run: a missing result is no success.

The frontend runs on this machine with Bun. The backend runs in a throwaway
container on a snapshot of the working copy, next to a throwaway PostgreSQL
that is reachable from that container only. See docs/development.md.
"""
import argparse
import collections
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
POSTGRES_IMAGE = "docker.io/library/postgres:18-alpine"
DATABASE_ENV = "MUSICDL_TEST_DATABASE_URL"

FRONTEND_PARTS = ("bun-install", "bun-test", "lint", "frontend-build")
BACKEND_PARTS = ("gofmt", "go-vet", "go-build", "go-test", "govulncheck",
                 "test-installation", "release-metadata")
PARTS = FRONTEND_PARTS + BACKEND_PARTS

# Tests that skip by design, here and in CI. Anything else that skips fails.
ALLOWED_SKIPS = {
    # Helper process of another test, started with an environment variable.
    ("cmd/server", "TestVersionHelperProcess"),
    # Shows that the database helper skips without a database, by doing so.
    ("cmd/ytmdlctl", "TestRealPostgresDB_ConfigBehavior/EnvUnset_Skips/sub"),
    # Needs a published release and an engine to pull it with.
    ("cmd/ytmdlctl/internal/engine", "TestPublishedReleaseDigestVerification"),
    # A load measurement that is switched on by hand.
    ("internal/orchestrator", "TestSyntheticThroughputFixture"),
    # Need a real CIFS mount.
    ("internal/storage", "TestCIFSRealStorage"),
    ("internal/storage", "TestCIFSRealNoReplace"),
    ("internal/storage", "TestCIFSRealGuard"),
    # Needs yt-dlp, which only the release images contain.
    ("internal/ytdlp", "TestArgumentVectorsAreAcceptedByYTDLP"),
}


class Failed(Exception):
    """A part that ran and did not pass; the text says why."""


# --- judging results --------------------------------------------------------

def verdict(reports, parts=PARTS):
    """The problems of a run. `reports` is a list of (part, passed) pairs."""
    problems = []
    for part in parts:
        results = [passed for name, passed in reports if name == part]
        if not results:
            problems.append("NOT RUN: " + part)
        elif not all(results):
            problems.append("FAILED: " + part)
    return problems


def judge_go(events, expected, module):
    """The problems in `go test -json` events, and a one-line summary.

    `expected` holds the import paths of all packages that contain tests.
    """
    packages, passed = {}, collections.Counter()
    failed, skipped, output = [], [], collections.defaultdict(list)
    for event in events:
        package, test = event.get("Package", ""), event.get("Test")
        action = event.get("Action")
        if action == "output":
            output[package, test].append(event.get("Output", ""))
        elif test is None and action in ("pass", "fail", "skip"):
            packages[package] = action
        elif action == "pass":
            passed[package] += 1
        elif action == "fail" and test:
            failed.append((package, test))
        elif action == "skip":
            skipped.append((package, test))

    problems = []
    if not expected:
        problems.append("no package with tests was found")
    for package in sorted(expected):
        if packages.get(package) != "pass":
            problems.append(package + ": " + packages.get(package, "NOT RUN"))
        elif not passed[package]:
            problems.append(package + ": no test passed")
    for key in failed:
        problems.append("failed: {} {}\n{}".format(*key, "".join(output[key])[-2000:]))
    for package, test in skipped:
        if (package.removeprefix(module + "/"), test) not in ALLOWED_SKIPS:
            reason = " ".join("".join(output[package, test]).split())[:200]
            problems.append("skipped: {} {}: {}".format(package, test, reason))
    green = sum(packages.get(package) == "pass" for package in expected)
    summary = "{}/{} packages, {} tests passed, {} failed, {} skipped".format(
        green, len(expected), sum(passed.values()), len(failed), len(skipped))
    return problems, summary


def judge_bun(text, files):
    """Fails unless `bun test` ran every one of the `files` test files."""
    ran = re.findall(r"^Ran (\d+) tests? across (\d+) files?", text, re.M)
    if not ran or int(ran[-1][0]) == 0 or int(ran[-1][1]) != files:
        raise Failed("expected tests from {} files, got: {}".format(files, ran[-1] if ran else "nothing"))
    if re.search(r"^\s*[1-9]\d* (skip|todo)$", text, re.M):
        raise Failed("tests were skipped")
    return "{} tests in {} files".format(*ran[-1])


def judge_unittest(text):
    """Fails unless a Python unittest run executed tests and skipped none."""
    ran = re.search(r"^Ran ([1-9]\d*) tests?", text, re.M)
    if not ran:
        raise Failed("no test ran")
    if "skipped=" in text:
        raise Failed("tests were skipped")
    return ran.group(1) + " tests"


# --- running parts ----------------------------------------------------------

def call(args, cwd, env=None):
    """Runs a command and returns its output; raises Failed with the end of it."""
    program = shutil.which(args[0])
    if program is None:
        raise Failed(args[0] + " is not installed")
    result = subprocess.run([program, *args[1:]], cwd=cwd, env=env, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    if result.returncode:
        # Bun names a failed test once, possibly far above the end.
        named = "\n".join(re.findall(r"^\(fail\) .*", result.stdout, re.M)[:40])
        raise Failed("exit {}\n{}".format(result.returncode, "\n".join(filter(None, (named, result.stdout[-4000:])))))
    return result.stdout


def report(part, action):
    """Runs one part and prints its result in the form read_reports() reads."""
    try:
        detail, passed = action() or "", True
    except Failed as error:
        detail, passed = str(error), False
    first, _, rest = detail.partition("\n")
    print("PART {} {} {}".format(part, "ok" if passed else "FAILED", first).rstrip(), flush=True)
    if rest:
        print(rest, flush=True)
    return part, passed


def read_reports(line):
    match = re.match(r"PART (\S+) (ok|FAILED)\b", line)
    return [(match.group(1), match.group(2) == "ok")] if match else []


def frontend():
    directory = ROOT / "frontend"

    def install():
        call(["bun", "install", "--frozen-lockfile"], directory)

    def test():
        files = [f for f in (directory / "src").rglob("*.test.*") if f.suffix in (".ts", ".tsx")]
        return judge_bun(call(["bun", "test"], directory), len(files))

    def lint():
        call(["bun", "run", "lint"], directory)

    def build():
        started = time.time() - 2  # file systems with coarse timestamps
        call(["bun", "run", "build"], directory)
        page = directory / "dist" / "index.html"
        if not page.is_file() or page.stat().st_mtime < started:
            raise Failed("the build wrote no new dist/index.html")

    return [report(part, action) for part, action in zip(FRONTEND_PARTS, (install, test, lint, build))]


def backend_inside():
    """The backend parts; runs inside the test container, in the snapshot."""
    directory = ROOT / "backend"

    def gofmt():
        unformatted = call(["gofmt", "-l", "."], directory).split()
        if unformatted:
            raise Failed("unformatted: " + " ".join(unformatted))

    def vet():
        call(["go", "vet", "./..."], directory)

    def build():
        call(["go", "build", "./..."], directory)

    def test():
        if not os.environ.get(DATABASE_ENV):
            raise Failed(DATABASE_ENV + " is not set")
        module = call(["go", "list", "-m"], directory).strip()
        expected = set(call(["go", "list", "-f", "{{if or .TestGoFiles .XTestGoFiles}}{{.ImportPath}}{{end}}",
                             "./..."], directory).split())
        run = subprocess.Popen(["go", "test", "-race", "-count=1", "-timeout", "25m", "-json", "./..."],
                               cwd=directory, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True, encoding="utf-8", errors="replace")
        events, other = [], []
        for line in run.stdout:
            try:
                events.append(json.loads(line))
            except ValueError:
                other.append(line)
        code = run.wait()
        problems, summary = judge_go(events, expected, module)
        if code and not problems:
            problems.append("go test exit {}".format(code))
        if problems:
            raise Failed("\n".join([summary, *problems, "".join(other)[-2000:]]).rstrip())
        return summary

    def vulnerabilities():
        call(["govulncheck", "./..."], directory)

    def installation():
        return judge_unittest(call([sys.executable, "scripts/test-installation.py"], ROOT))

    def metadata():
        call(["bash", "scripts/validate-release-metadata.sh"], ROOT)

    for part, action in zip(BACKEND_PARTS, (gofmt, vet, build, test, vulnerabilities, installation, metadata)):
        report(part, action)


def find_engine():
    for engine in ("docker", "podman"):
        if shutil.which(engine) and subprocess.run([engine, "info"], stdout=subprocess.DEVNULL,
                                                   stderr=subprocess.DEVNULL).returncode == 0:
            return engine
    raise Failed("neither Docker nor Podman is running")


def first_match(pattern, path):
    match = re.search(pattern, (ROOT / path).read_text(encoding="utf-8"), re.M)
    if not match:
        raise Failed("no version found in " + path)
    return match.group(1)


def snapshot(directory):
    """Archives the working copy, uncommitted and new files included, with LF.

    It goes through a temporary index, so the real one stays as it is. A file
    called NUL is what a stray redirect leaves behind on Windows, where Git
    cannot read it.
    """
    env = dict(os.environ, GIT_INDEX_FILE=str(Path(directory) / "index"))
    call(["git", "read-tree", "HEAD"], ROOT, env)
    call(["git", "add", "-A", "--", ".", ":(exclude,glob)**/NUL"], ROOT, env)
    tree = call(["git", "write-tree"], ROOT, env).strip()
    archive = Path(directory) / "source.tar"
    call(["git", "-c", "core.autocrlf=false", "archive", "-o", str(archive), tree], ROOT)
    return archive


def backend(engine):
    # The same versions as the code and CI, so the container cannot fall behind.
    go = first_match(r"^go (\d+\.\d+\.\d+)$", "backend/go.mod")
    govulncheck = first_match(r"^\s*GOVULNCHECK_VERSION: \"?(v[\d.]+)", ".github/workflows/ci.yml")
    image = "localhost/ytmdl-full-test:go" + go
    print("Preparing the test container with Go {} ({})".format(go, engine), flush=True)
    call([engine, "build", "-t", image, "--build-arg", "GO_VERSION=" + go,
          "--build-arg", "GOVULNCHECK_VERSION=" + govulncheck,
          "-f", str(ROOT / "scripts" / "full-test.Containerfile"), str(ROOT / "scripts")], ROOT)

    database = "ytmdl-full-test-" + secrets.token_hex(6)
    tests = database + "-tests"
    password = secrets.token_hex(16)
    environment = dict(os.environ, POSTGRES_PASSWORD=password)
    environment[DATABASE_ENV] = "postgres://ytmdl:{}@127.0.0.1:5432/ytmdl_test?sslmode=disable".format(password)
    directory, run, reports = tempfile.mkdtemp(), None, []
    try:
        # No published port: only the test container, which joins this network
        # namespace, can reach the database.
        call([engine, "run", "-d", "--name", database, "-e", "POSTGRES_USER=ytmdl", "-e", "POSTGRES_PASSWORD",
              "-e", "POSTGRES_DB=ytmdl_test", "-e", "POSTGRES_INITDB_ARGS=--encoding=UTF8 --locale=C",
              POSTGRES_IMAGE], ROOT, environment)
        for attempt in range(60):
            if subprocess.run([engine, "exec", database, "pg_isready", "-q", "-h", "127.0.0.1", "-U", "ytmdl"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode == 0:
                break
            time.sleep(1)
        else:
            raise Failed("the test database did not start")

        with open(snapshot(directory), "rb") as source:
            # --init: a first process that clears away the helper processes the
            # tests leave behind. Some tests need a Git repository around the code.
            run = subprocess.Popen(
                [engine, "run", "-i", "--rm", "--init", "--name", tests, "--network", "container:" + database,
                 "-e", DATABASE_ENV, "-v", "ytmdl-full-test-mod:/home/ci/go/pkg/mod",
                 "-v", "ytmdl-full-test-build:/home/ci/.cache/go-build", image, "sh", "-ec",
                 "tar x; git init -q; git add -A; "
                 "git -c user.name=test -c user.email=test@localhost commit -qm snapshot; "
                 "exec python3 scripts/full-test.py --inside"],
                stdin=source, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=environment,
                text=True, encoding="utf-8", errors="replace")
            for line in run.stdout:
                print(line, end="", flush=True)
                reports += read_reports(line)
            # Parts that failed are in the reports. Any other exit code than 0
            # means that the container broke off, so nothing it said counts.
            if run.wait():
                raise Failed("the test container ended with exit code {}".format(run.returncode))
    finally:
        # Also after Ctrl+C. The tests go first: they use the network of the
        # database and still read the archive.
        for name in (tests, database):
            subprocess.run([engine, "rm", "-f", "-v", name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        if run:
            run.wait()
        shutil.rmtree(directory, ignore_errors=True)
    return reports


def main():
    parser = argparse.ArgumentParser(description="Run every check of the web app and backend; fail if one did not run.")
    parser.add_argument("--engine", choices=("docker", "podman"), help="default: the first one that is running")
    parser.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(errors="replace")
    if args.inside:
        backend_inside()
        return 0

    reports = frontend()
    try:
        reports += backend(args.engine or find_engine())
    except Failed as error:
        print("The backend run stopped: {}".format(error))
    problems = verdict(reports)
    print()
    print("\n".join(problems + ["FULL TEST RUN FAILED"]) if problems
          else "FULL TEST RUN PASSED: all {} parts ran".format(len(PARTS)))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
