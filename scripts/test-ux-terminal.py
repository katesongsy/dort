#!/usr/bin/env python3
"""Regression for repository-scoped drafts using a real terminal and local fixtures."""
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile

helper = runpy.run_path(str(Path(__file__).with_name("test-terminal.py")))
Session = helper["Session"]
artifact = helper["artifact"]


def run(binary):
    git = shutil.which("git")
    assert git
    with tempfile.TemporaryDirectory(prefix="dort-ux-drafts-") as tmp:
        root = Path(tmp).resolve()
        home = root / "home"
        home.mkdir()
        env = {
            "HOME": str(home),
            "PATH": os.pathsep.join([str(Path(git).parent), "/usr/bin", "/bin"]),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": "/dev/null",
        }

        def call(*args, cwd=None):
            result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True)
            assert result.returncode == 0, result.stderr + result.stdout

        def fixture(name):
            repo = root / name
            repo.mkdir()
            (repo / "dort.toml").write_text("schema=1\n")
            call(git, "init", "--initial-branch=main", cwd=repo)
            call(git, "add", "--all", cwd=repo)
            call(git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                 "-c", "commit.gpgSign=false", "commit", "-m", "fixture", cwd=repo)
            call(binary, "--yes", "init", str(repo))
            return repo

        a, b = fixture("repo-a"), fixture("repo-b")
        with Session([binary, "--repo", str(a), "tui"], env, size=(40, 140)) as session:
            session.wait(b"loaded.")
            session.press(b"t", b"Tools / Declared")
            session.press(b"a", b"Tool ID")
            session.send(b"from-a")
            session.wait(b"from-a")
            session.send(b"\x1bOQ")  # F2 while field has focus.
            session.wait(b"More actions")
            session.send(b"\x1b")
            session.wait(b"from-a")
            session.send(b"\x1b")  # Keep this repository's draft.
            session.wait(b"Continue draft")
            session.send(b"\x10")  # Ctrl-P
            session.wait(b"repo-b")
            session.click_label("repo-b")
            session.send(b"\r")
            session.wait(b"Repo: repo-b")
            session.press(b"t", b"Tools / Declared")
            session.press(b"a", b"Tool ID")
            assert b"from-a" not in session.screen.text()
            session.send(b"from-b")
            session.wait(b"from-b")
            session.send(b"\x1b")
            session.wait(b"Continue draft")
            session.send(b"\x10")
            session.wait(b"repo-a")
            session.click_label("repo-a")
            session.send(b"\r")
            session.wait(b"Repo: repo-a")
            session.press(b"t", b"Tools / Declared")
            session.wait(b"Continue draft")
            session.press(b"a", b"from-a")
            assert b"from-b" not in session.screen.text()
            session.send(b"\x1b")
            session.wait(b"Continue draft")
            session.send(b"q")
            session.finish()
        assert (a / "dort.toml").read_text() == "schema=1\n"
        assert (b / "dort.toml").read_text() == "schema=1\n"
    print("PASS real-terminal repository-scoped declaration drafts and F2 retention")


if __name__ == "__main__":
    run(sys.argv[1] if len(sys.argv) > 1 else artifact(["build", "-p", "dort"], "binary"))
