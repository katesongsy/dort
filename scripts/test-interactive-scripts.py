#!/usr/bin/env python3
import importlib.util
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import termios
import time

spec = importlib.util.spec_from_file_location(
    "terminal", Path(__file__).with_name("test-terminal.py")
)
terminal = importlib.util.module_from_spec(spec)
spec.loader.exec_module(terminal)

PROMPT = b"Fixture password: "
LIVE_OUTPUT = b"Fixture output was terminal-only."
PASSWORD = b"example-no-echo-input"
SCRIPT = """#!/bin/sh
set -eu
[ -t 0 ] && [ -t 1 ] && [ -t 2 ]
stty -echo </dev/tty
printf '%s %s: ' Fixture password >/dev/tty
IFS= read -r response </dev/tty
stty echo </dev/tty
[ "$response" = "$(cat "$HOME/expected")" ]
printf '\\n%s %s\\n' 'Fixture output' 'was terminal-only.'
printf '%s\\n' approved >> "$HOME/completed"
"""


def wait_bytes(session, marker, start=0):
    deadline = time.monotonic() + terminal.TIMEOUT
    while marker not in session.data[start:] and session.code is None and time.monotonic() < deadline:
        session.pump()
    assert marker in session.data[start:], session.data[-2000:]


def proof(binary):
    with tempfile.TemporaryDirectory(prefix="dort-interactive-scripts-") as scratch:
        home, repo = (Path(scratch).resolve() / part for part in ("home", "repo"))
        home.mkdir(mode=0o700)
        env = {
            "HOME": str(home), "TERM": "xterm-256color", "PATH": os.defpath,
            "LANG": "C", "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_STATE_HOME": str(home / ".local/state"),
        }

        def command(*args, check=True):
            return subprocess.run(
                [binary, *args], env=env, cwd=home, stdin=subprocess.DEVNULL,
                capture_output=True, check=check, start_new_session=True, timeout=20,
            )

        command("--yes", "init", str(repo))
        (repo / "scripts").mkdir(exist_ok=True)
        (repo / "scripts/prompt.sh").write_text(SCRIPT)
        (home / "expected").write_bytes(PASSWORD + b"\n")
        subprocess.run(["git", "-C", repo, "add", "scripts/prompt.sh"], env=env, check=True)
        command("--yes", "scripts", "add", "prompt", "scripts/prompt.sh", "--interactive")

        refused = command("scripts", "run", "prompt", check=False)
        assert refused.returncode != 0 and b"terminal" in (refused.stdout + refused.stderr).lower()
        assert not (home / "completed").exists()

        with terminal.Session([binary, "scripts", "run", "prompt"], env) as session:
            wait_bytes(session, b"Run this reviewed script?")
            assert not (home / "completed").exists()
            session.send(b"y\n")
            wait_bytes(session, PROMPT)
            assert not termios.tcgetattr(session.slave)[3] & termios.ECHO
            session.send(PASSWORD + b"\n")
            wait_bytes(session, LIVE_OUTPUT)
            session.finish(tui=False)
            assert PASSWORD not in session.data and session.data.count(LIVE_OUTPUT) == 1
        assert (home / "completed").read_bytes() == b"approved\n"

        for answer, result in [(PASSWORD + b"\n", b"Succeeded"), (b"\x03", b"Cancelled")]:
            with terminal.Session([binary], env, (32, 120)) as session:
                session.wait(b"loaded.")
                session.send(b"k")
                session.wait(b"Review run")
                session.send(b"r")
                session.wait(b"Review script run")
                session.ready_review(b"y Run reviewed script")
                start = len(session.data)
                session.send(b"y")
                wait_bytes(session, PROMPT, start)
                foreground_output = session.data[start:]
                assert b"\x1b[?1049l" in foreground_output
                assert not termios.tcgetattr(session.slave)[3] & termios.ECHO
                session.send(answer)
                wait_bytes(session, b"\x1b[?1049h", start)
                session.wait(b"Script prompt " + result)
                assert b"output export" not in session.screen.text().lower()
                assert PASSWORD not in session.data and session.data.count(LIVE_OUTPUT) <= 1
                session.send(b"\r")
                session.wait(b"Review run")
                session.send(b"q")
                session.finish()
        assert (home / "completed").read_bytes() == b"approved\napproved\n"

        command("--yes", "scripts", "edit", "prompt", "scripts/prompt.sh", "--interactive",
                "--timeout-seconds", "2")
        with terminal.Session([binary, "scripts", "run", "prompt"], env) as session:
            wait_bytes(session, b"Run this reviewed script?")
            session.send(b"y\n")
            wait_bytes(session, PROMPT)
            wait_bytes(session, b"Timed out")
            session.finish(expected=4, tui=False)
        assert (home / "completed").read_bytes() == b"approved\napproved\n"

        with terminal.Session([binary, "scripts", "run", "prompt"], env) as session:
            wait_bytes(session, b"Run this reviewed script?")
            session.send(b"y\n")
            wait_bytes(session, PROMPT)
            session.send(b"\x1a")
            wait_bytes(session, b"Interrupted")
            session.finish(expected=4, tui=False)
        assert (home / "completed").read_bytes() == b"approved\napproved\n"

        (repo / "scripts/environment.sh").write_text(SCRIPT)
        subprocess.run(["git", "-C", repo, "add", "scripts/environment.sh"], env=env, check=True)
        command("--yes", "scripts", "add", "environment-prompt", "scripts/environment.sh",
                "--interactive", "--policy", "on-change")
        unattended = command("--yes", "environment", "apply", check=False)
        assert b"Pending scripts need their own approval" in unattended.stdout, unattended
        assert (home / "completed").read_bytes() == b"approved\napproved\n"
        with terminal.Session([binary, "environment", "resume"], env) as session:
            wait_bytes(session, b"Run this reviewed on-change script?")
            session.send(b"y\n")
            wait_bytes(session, PROMPT)
            session.send(PASSWORD + b"\n")
            session.finish(tui=False)
            assert PASSWORD not in session.data and session.data.count(LIVE_OUTPUT) == 1
        assert (home / "completed").read_bytes() == b"approved\napproved\napproved\n"
        history = command("--json", "scripts", "history").stdout
        assert PASSWORD not in history and LIVE_OUTPUT not in history
        print("PASS CLI and TUI interactive scripts, Ctrl-C, timeout, stop, and on-change approval")


if __name__ == "__main__":
    os.umask(0o077)
    binary = str(Path(sys.argv[1]).resolve()) if len(sys.argv) > 1 else terminal.artifact(
        ["build", "-p", "dort"], "bin"
    )
    proof(binary)
