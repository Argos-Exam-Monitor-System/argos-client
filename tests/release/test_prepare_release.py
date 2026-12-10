"""Executa a preparação real com gh sintético; nunca acessa o GitHub."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from test_main_guard import ROOT, git_bash


class PrepareReleaseTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory(prefix="argos-release-assets-")
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.log = self.root / "calls.txt"
        self.release = self.root / "release.txt"
        self.release.write_bytes(b"")
        fake = self.bin / "gh"
        fake.write_bytes(b'''#!/usr/bin/env bash
set -euo pipefail
printf '%s\\n' "$*" >> "$FAKE_LOG"
case "$1 $2" in
  'api --paginate')
    if [[ "${FAIL_API:-0}" == 1 ]]; then exit 1; fi
    cat "$FAKE_RELEASE" ;;
  'release create')
    if [[ "${FAIL_CREATE:-0}" == 1 ]]; then exit 1; fi
    printf 'true\\tfalse' > "$FAKE_RELEASE" ;;
  'release upload')
    if [[ "${FAIL_UPLOAD:-0}" == 1 ]]; then exit 1; fi ;;
  *) echo 'unexpected gh command' >&2; exit 99 ;;
esac
''')
        fake.chmod(0o755)
        self.assets = self.root / "target/msi"
        self.assets.mkdir(parents=True)
        for name in ("argos-client-0.1.1.msi", "argos-update.json", "argos-update.json.sig"):
            (self.assets / name).write_bytes(b"synthetic")

    def run_prepare(self, **extra):
        # POSIX spelling also works in Git Bash with Windows drive paths.
        env = {
            **os.environ,
            "TAG": "v0.1.1",
            "VERSION": "0.1.1",
            "GITHUB_REPOSITORY": "synthetic/argos-client",
            "GITHUB_STEP_SUMMARY": "",
            "FAKE_GH": (self.bin / "gh").as_posix(),
            "FAKE_LOG": self.log.as_posix(),
            "FAKE_RELEASE": self.release.as_posix(),
            "FAIL_API": "0", "FAIL_CREATE": "0", "FAIL_UPLOAD": "0",
            "PREPARE_SCRIPT": (ROOT / "installer/prepare-release.sh").as_posix(),
            **extra,
        }
        for name in ("GH_TOKEN", "GITHUB_TOKEN"):
            env.pop(name, None)
        return subprocess.run(
            [git_bash(), "--noprofile", "--norc", "-c",
             'gh() { bash "$FAKE_GH" "$@"; }; export -f gh; bash "$PREPARE_SCRIPT"'],
            cwd=self.root, env=env, text=True, encoding="utf-8", capture_output=True,
        )

    def calls(self):
        return self.log.read_text().splitlines() if self.log.exists() else []

    def test_creates_draft_with_notes_and_attaches_all_three_assets(self):
        result = self.run_prepare()
        self.assertEqual(result.returncode, 0, result.stderr)
        calls = self.calls()
        self.assertEqual(len(calls), 3)
        self.assertIn("release create v0.1.1", calls[1])
        for option in ("--draft", "--verify-tag", "--generate-notes"):
            self.assertIn(option, calls[1])
        for asset in ("argos-client-0.1.1.msi", "argos-update.json", "argos-update.json.sig"):
            self.assertIn(asset, calls[2])
        self.assertEqual(self.release.read_bytes(), b"true\tfalse")

    def test_reuses_only_an_existing_stable_draft(self):
        self.release.write_bytes(b"true\tfalse\n")
        result = self.run_prepare()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.calls()), 2)
        self.assertIn("release upload", self.calls()[1])

    def test_published_releases_and_prereleases_are_never_overwritten(self):
        for state in (b"false\tfalse", b"false\ttrue", b"true\ttrue"):
            with self.subTest(state=state):
                self.release.write_bytes(state)
                self.log.write_bytes(b"")
                result = self.run_prepare()
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(len(self.calls()), 1)

    def test_api_error_does_not_create_a_release(self):
        result = self.run_prepare(FAIL_API="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.calls()), 1)

    def test_create_error_prevents_upload(self):
        result = self.run_prepare(FAIL_CREATE="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(len(self.calls()), 2)

    def test_upload_error_keeps_release_in_draft(self):
        result = self.run_prepare(FAIL_UPLOAD="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.release.read_bytes(), b"true\tfalse")
        self.assertEqual(len(self.calls()), 3)

    def test_missing_signature_prevents_any_github_change(self):
        (self.assets / "argos-update.json.sig").unlink()
        result = self.run_prepare()
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.calls(), [])

    def test_tag_version_mismatch_prevents_any_github_change(self):
        result = self.run_prepare(VERSION="0.1.2")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.calls(), [])


if __name__ == "__main__":
    unittest.main()
