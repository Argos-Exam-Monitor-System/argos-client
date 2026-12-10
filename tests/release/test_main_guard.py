"""Executa a guarda real do workflow contra históricos Git sintéticos e isolados."""

from pathlib import Path
import os
import re
import shutil
import subprocess
import tempfile
import textwrap
import unittest


ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
STEP = "      - name: Conferir se a tag pertence à main\n"
BLOCK = re.search(
    re.escape(STEP) + r"        shell: bash\n        run: \|\n((?:          [^\n]*\n)+)",
    WORKFLOW,
)
if BLOCK is None:
    raise RuntimeError("A guarda da release não foi encontrada no workflow.")
GUARD = textwrap.dedent(BLOCK.group(1))


def git_bash():
    if os.name == "nt":
        git = Path(shutil.which("git") or "")
        for relative in ("../bin/bash.exe", "../usr/bin/bash.exe"):
            candidate = (git.parent / relative).resolve()
            if candidate.is_file():
                return str(candidate)
    bash = shutil.which("bash")
    if bash is None:
        raise RuntimeError("Bash não encontrado; o runner Windows usa o Git Bash.")
    return bash


class MainGuardTest(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory(prefix="argos-release-guard-")
        self.addCleanup(self.scratch.cleanup)
        self.root = Path(self.scratch.name)
        self.seed = self.root / "seed"
        self.origin = self.root / "origin.git"
        self.env = {
            **os.environ,
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "Synthetic ARGOS",
            "GIT_AUTHOR_EMAIL": "synthetic@example.invalid",
            "GIT_COMMITTER_NAME": "Synthetic ARGOS",
            "GIT_COMMITTER_EMAIL": "synthetic@example.invalid",
            "GIT_AUTHOR_DATE": "2026-12-10T12:00:00Z",
            "GIT_COMMITTER_DATE": "2026-12-10T12:00:00Z",
        }
        self.git("init", "--bare", str(self.origin), cwd=self.root)
        self.git("init", str(self.seed), cwd=self.root)
        self.git("remote", "add", "origin", str(self.origin))
        tree = self.git("mktree", data="")
        self.base = self.git("-c", "commit.gpgSign=false", "commit-tree", tree, "-m", "base")
        self.main = self.git("-c", "commit.gpgSign=false", "commit-tree", tree, "-p", self.base, "-m", "main")
        self.side = self.git("-c", "commit.gpgSign=false", "commit-tree", tree, "-p", self.base, "-m", "side")
        self.git("update-ref", "refs/heads/main", self.main)
        self.git("push", "origin", "refs/heads/main")

    def git(self, *args, cwd=None, data=None):
        result = subprocess.run(
            ["git", *args], cwd=cwd or self.seed, env=self.env,
            input=data, text=True, encoding="utf-8", capture_output=True, check=True,
        )
        return result.stdout.strip()

    def run_guard(self, commit, *, annotated=False, checkout=None, tag="v0.1.1"):
        args = ["-c", "tag.gpgSign=false", "tag"]
        if annotated:
            args += ["-a", "-m", "synthetic release"]
        self.git(*args, tag, commit)
        self.git("checkout", "--detach", checkout or tag)
        return subprocess.run(
            [git_bash(), "--noprofile", "--norc", "-c", GUARD],
            cwd=self.seed, env={**self.env, "TAG": tag},
            text=True, encoding="utf-8", capture_output=True,
        )

    def test_accepts_lightweight_tag_at_main(self):
        result = self.run_guard(self.main)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_accepts_annotated_tag_on_an_older_main_commit(self):
        result = self.run_guard(self.base, annotated=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_rejects_a_divergent_branch_before_it_is_merged(self):
        result = self.run_guard(self.side)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("publicação bloqueada", result.stdout)

    def test_rejects_checkout_different_from_the_release_tag(self):
        result = self.run_guard(self.main, checkout=self.side)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checkout não corresponde", result.stdout)

    def test_missing_remote_main_fails_closed(self):
        self.git("push", "origin", ":refs/heads/main")
        result = self.run_guard(self.main)
        self.assertNotEqual(result.returncode, 0)

    def test_prerelease_and_noncanonical_tags_are_rejected(self):
        for tag in ("v0.1.1-rc.1", "v00.1.1", "v0.1", "v0.1.1+build"):
            with self.subTest(tag=tag):
                result = self.run_guard(self.main, tag=tag)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("tag estável", result.stdout)

    def test_guard_runs_before_building_or_accessing_the_signing_key(self):
        index = WORKFLOW.index(STEP)
        self.assertIn("fetch-depth: 0", WORKFLOW[:index])
        self.assertIn("ref: refs/tags/", WORKFLOW[:index])
        for protected in (
            "      - name: Instalar o Rust",
            "      - name: Compilar o cliente",
            "${{ secrets.ARGOS_UPDATE_SIGNING_KEY }}",
            "run: bash installer/prepare-release.sh",
        ):
            self.assertLess(index, WORKFLOW.index(protected))


if __name__ == "__main__":
    unittest.main()
