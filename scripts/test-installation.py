#!/usr/bin/env python3
"""Safety and packaging checks for the fresh-install boundary."""
import importlib.util
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch


def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).parent / filename)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


install = load("install", "install.py")
packager = load("packager", "package-installation.py")
full_test = load("full_test", "full-test.py")
ROOT = Path(__file__).resolve().parent.parent


def compose_services(text):
    """The services of a Compose file as {name: {key: value}}.

    A deliberately small reader for the layout of the shipped files: a value
    is the text after the key, an inline list ("[A, B]") or a block list of
    "- item" lines, each returned as a list of strings.
    """
    services, current, key, inside = {}, None, None, False
    for raw in text.splitlines():
        line = raw.split(" #", 1)[0].rstrip() if not raw.lstrip().startswith("#") else ""
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip())
        if indent == 0:
            inside = line == "services:"
            continue
        if not inside:
            continue
        if indent == 2 and line.endswith(":"):
            current = services.setdefault(line.strip()[:-1], {})
            key = None
        elif indent == 4 and current is not None and ":" in line:
            key, _, value = line.strip().partition(":")
            value = value.strip()
            if value.startswith("[") and value.endswith("]"):
                value = [item.strip().strip('"') for item in value[1:-1].split(",") if item.strip()]
            current[key] = value.strip('"') if isinstance(value, str) else value
        elif indent == 6 and line.strip().startswith("- ") and key is not None:
            if not isinstance(current.get(key), list):
                current[key] = []
            current[key].append(line.strip()[2:].strip().strip('"'))
    return services


# The writable paths each kind of service needs on a read-only root file
# system; anything else must stay unwritable.
TMPFS = {
    "app": {"/tmp"},
    "frontend": {"/etc/nginx/conf.d", "/etc/nginx/ytmdl", "/var/cache/nginx", "/run", "/tmp"},
    "db": {"/var/run/postgresql", "/tmp"},
}
# What the official postgres entrypoint needs to hand the data and socket
# directories to the postgres user before su-exec drops root.
DB_CAPABILITIES = {"CHOWN", "DAC_READ_SEARCH", "FOWNER", "SETGID", "SETUID"}
# nginx's master process starts as root, hands its temporary directories to
# the nginx user and starts the workers as that user.
FRONTEND_CAPABILITIES = {"CHOWN", "SETGID", "SETUID"}
CAPABILITIES = {"app": set(), "frontend": FRONTEND_CAPABILITIES, "db": DB_CAPABILITIES}
KIND = {"backend": "app", "ytmdl": "app", "frontend": "frontend", "db": "db"}


def truenas_yaml():
    text = (ROOT / "docs/single-image.md").read_text()
    section = text.split("## TrueNAS custom app", 1)[1]
    return re.search(r"```yaml\n(.*?)```", section, re.S).group(1)


class HardeningTests(unittest.TestCase):
    """Every service of a shipped Compose file keeps its hardening."""

    def check(self, label, services):
        self.assertTrue(services, label + ": no services found")
        for name, service in services.items():
            where = label + ": " + name
            self.assertIn(name, KIND, where + " is not a known service; give it the hardening and add it here")
            kind = KIND[name]
            self.assertEqual(service.get("read_only"), "true", where + " lost read_only: true")
            self.assertEqual(service.get("cap_drop"), ["ALL"], where + " lost cap_drop: [ALL]")
            self.assertIn("no-new-privileges:true", service.get("security_opt", []), where + " lost no-new-privileges")
            self.assertNotIn("privileged", service, where)
            self.assertEqual(set(service.get("cap_add", [])), CAPABILITIES[kind], where + " has unexpected capabilities")
            tmpfs = service.get("tmpfs", [])
            self.assertIsInstance(tmpfs, list, where)
            self.assertEqual({entry.split(":", 1)[0] for entry in tmpfs}, TMPFS[kind], where + " tmpfs paths")
            for entry in tmpfs:
                self.assertRegex(entry, r":(.*,)?size=\d+[kmg]\b", where + " tmpfs without a size limit: " + entry)

    def test_shipped_compose_files_are_hardened(self):
        for name in ("compose.yaml", "compose.ghcr.yaml", "compose.all-in-one.yaml"):
            services = compose_services((ROOT / name).read_text())
            self.check(name, services)
            self.assertIn("db", services)

    def test_truenas_example_is_hardened(self):
        self.check("docs/single-image.md (TrueNAS)", compose_services(truenas_yaml()))

    def test_podman_overlay_does_not_weaken(self):
        services = compose_services((ROOT / "compose.ghcr.podman.yaml").read_text())
        for name, service in services.items():
            for key in ("cap_add", "privileged", "read_only", "security_opt", "tmpfs", "user"):
                self.assertNotIn(key, service, "compose.ghcr.podman.yaml: " + name + " overrides " + key)

    def test_reader_sees_a_lost_setting(self):
        text = (ROOT / "compose.ghcr.yaml").read_text().replace("    read_only: true\n", "", 1)
        with self.assertRaises(AssertionError):
            self.check("modified", compose_services(text))


class FullTestRunTests(unittest.TestCase):
    """scripts/full-test.py must not call a run green when something did not run."""

    MODULE = "example/backend"

    def go(self, *events, expected=("a",)):
        events = [{"Package": self.MODULE + "/" + p, "Test": t, "Action": a} if t else
                  {"Package": self.MODULE + "/" + p, "Action": a} for p, t, a in events]
        return full_test.judge_go(events, {self.MODULE + "/" + p for p in expected}, self.MODULE)[0]

    def test_every_part_has_to_report_success(self):
        green = [(part, True) for part in full_test.PARTS]
        self.assertEqual(full_test.verdict(green), [])
        for index, part in enumerate(full_test.PARTS):
            self.assertEqual(full_test.verdict(green[:index] + green[index + 1:]), ["NOT RUN: " + part])
            self.assertEqual(full_test.verdict(green + [(part, False)]), ["FAILED: " + part])
        self.assertEqual(len(full_test.verdict([])), len(full_test.PARTS))

    def test_go_packages_need_a_result_and_a_passed_test(self):
        self.assertEqual(self.go(("a", "TestX", "pass"), ("a", None, "pass")), [])
        self.assertIn("NOT RUN", self.go(("a", "TestX", "pass"), ("a", None, "pass"), expected=("a", "b"))[0])
        self.assertIn("no test passed", self.go(("a", None, "pass"))[0])
        self.assertTrue(self.go(expected=()))
        self.assertTrue(self.go(("a", "TestX", "fail"), ("a", None, "fail")))

    def test_only_listed_go_tests_may_skip(self):
        package, test = sorted(full_test.ALLOWED_SKIPS)[0]
        ran = (package, "TestX", "pass"), (package, None, "pass")
        self.assertEqual(self.go((package, test, "skip"), *ran, expected=(package,)), [])
        self.assertIn("skipped", self.go((package, "TestNeedsDatabase", "skip"), *ran, expected=(package,))[0])

    def test_bun_has_to_run_every_file(self):
        self.assertIn("7 tests", full_test.judge_bun(" 7 pass\n 0 fail\nRan 7 tests across 2 files. [1s]\n", 2))
        for text, files in (("", 2), ("Ran 7 tests across 2 files. [1s]", 3), ("Ran 0 tests across 0 files. [1s]", 0),
                            (" 6 pass\n 1 skip\nRan 7 tests across 2 files. [1s]", 2)):
            with self.assertRaises(full_test.Failed):
                full_test.judge_bun(text, files)

    def test_unittest_has_to_run_and_skip_nothing(self):
        self.assertEqual(full_test.judge_unittest("Ran 3 tests in 0.1s\n\nOK\n"), "3 tests")
        for text in ("", "Ran 0 tests in 0.0s\n\nOK\n", "Ran 3 tests in 0.1s\n\nOK (skipped=1)\n"):
            with self.assertRaises(full_test.Failed):
                full_test.judge_unittest(text)

    def test_versions_come_from_the_code_and_ci(self):
        self.assertRegex(full_test.first_match(r"^go (\d+\.\d+\.\d+)$", "backend/go.mod"), r"^1\.")
        self.assertRegex(full_test.first_match(r"^\s*GOVULNCHECK_VERSION: \"?(v[\d.]+)", ".github/workflows/ci.yml"), r"^v\d")


class InstallationTests(unittest.TestCase):
    def test_existing_data_or_symlinks_are_never_changed(self):
        for name in (".env", "data", "music"):
            with tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                target = directory / "preserve"
                target.write_text("private sentinel")
                (directory / name).symlink_to(target)
                with patch.object(install, "run") as run:
                    with self.assertRaises(RuntimeError):
                        install.prepare(directory, "docker", "1.0.0", 8080)
                    run.assert_not_called()
                self.assertEqual(target.read_text(), "private sentinel")

    def test_engine_mapping_private_environment_and_guard(self):
        for engine in ("docker", "podman"):
            with tempfile.TemporaryDirectory() as tmp:
                directory = Path(tmp)
                (directory / ".env.example").write_text((ROOT / ".env.example").read_text())
                with patch.object(install, "run", return_value="") as run:
                    args = install.prepare(directory, engine, "1.0.0", 8081)
                env = (directory / ".env").read_text()
                self.assertNotIn("change-me", env)
                self.assertIn("YTMDL_HOST_PORT=8081", env)
                self.assertEqual((directory / ".env").stat().st_mode & 0o777, 0o600)
                marker = (directory / "music/.ytmdl-storage-id").read_text().strip().split(":", 1)[1]
                self.assertIn("MUSICDL_STORAGE_GUARD_ID=" + marker, env)
                init = run.call_args_list[1].args[0]
                self.assertEqual("--userns" in init, engine == "podman")
                self.assertEqual("compose.ghcr.podman.yaml" in args, engine == "podman")
                self.assertNotIn("-R", init[-1])

    def test_setup_token_is_read_from_both_log_formats_and_the_last_wins(self):
        first, second = "1" * 40, "abcdef0123456789abcdef0123456789abcdef01"
        log = ('{"level":"WARN","msg":"no account exists yet","setup_token":"' + first + '"}\n'
               '{"level":"INFO","msg":"library ready"}\n'
               'time=x level=WARN msg="no account exists yet" setup_token=' + second + '\n')
        self.assertEqual(install.setup_token(log), second)
        self.assertEqual(install.setup_token('{"setup_token":"' + first + '"}'), first)
        for none in ("", None, '{"msg":"library ready"}', "setup_token=***REDACTED***"):
            self.assertIsNone(install.setup_token(none))

    def test_setup_token_hint_names_the_log_and_ytmdlctl(self):
        for engine in ("docker", "podman"):
            hint = install.setup_token_hint(engine, Path("/srv/ytmdl"))
            self.assertIn("logs backend", hint)
            self.assertIn("setup-token", hint)
            self.assertEqual("compose.ghcr.podman.yaml" in hint, engine == "podman")

    def test_archive_whitelist_excludes_private_files_and_is_repeatable(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "root"
            root.mkdir()
            for name in packager.FILES:
                target = root / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes((ROOT / name).read_bytes())
            (root / ".env").write_text("private sentinel")
            first, second = Path(tmp) / "one", Path(tmp) / "two"
            packager.package(root, first)
            packager.package(root, second)
            version = (root / ".release-version").read_text().strip()
            filename = "ytmdl-" + version + ".tar.gz"
            self.assertEqual((first / filename).read_bytes(), (second / filename).read_bytes())
            with tarfile.open(first / filename) as archive:
                self.assertEqual(set(archive.getnames()), {"ytmdl-" + version + "/" + name for name in packager.FILES})


class ReleaseNotesTests(unittest.TestCase):
    def test_stable_changelog_compares_previous_stable_not_the_release_candidate(self):
        with tempfile.TemporaryDirectory() as tmp:
            changelog = Path(tmp) / "CHANGELOG.md"
            changelog.write_text("""# Changelog

## 1.1.1
### Highlights
- Protect pending swipe decisions without changing existing recordings.
- **Database Schema:** Migration to schema 15 requires a verified backup.

## 1.1.0 (unreleased)
### Highlights
- New player and library functionality, preserving existing recordings on upgrade.
- **Database Schema:** Migration to schema 15 requires a verified backup.

## 1.1.0-rc.2
### Highlights
- Qualified release candidate with explicit development-channel update commands.
- **Database Schema:** Migration to schema 15 requires a verified backup.

## 1.1.0-rc.1
## 1.0.0
""")
            for version, previous in (("1.1.1", "1.0.0"), ("1.1.0", "1.0.0"), ("1.1.0-rc.2", "1.1.0-rc.1")):
                result = subprocess.run([str(ROOT / "scripts/generate-release-notes.sh"),
                                         "--version", version, "--changelog", str(changelog)],
                                        capture_output=True, text=True, check=True)
                self.assertIn("/compare/v" + previous + "...v" + version, result.stdout)
                self.assertIn("Migration to schema 15 requires a verified backup.", result.stdout)
                if "-rc." in version:
                    self.assertIn("update --channel development --target " + version, result.stdout)


if __name__ == "__main__":
    unittest.main()
