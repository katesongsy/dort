#!/usr/bin/env python3
"""Native two-runtime picker, explicit discovery and npm-only install."""
import runpy
import sys
import tempfile
import tomllib
from pathlib import Path

from terminal_tools import fixture, calls

helper = runpy.run_path(str(Path(__file__).with_name("test-terminal.py")))
Session = helper["Session"]
artifact = helper["artifact"]


def run(binary):
    with tempfile.TemporaryDirectory(prefix="dort-npm-runtime-") as tmp:
        base = Path(tmp).resolve()
        env = {"TERM": "xterm-256color", "LANG": "C.UTF-8"}
        home, repo, _, scoped = fixture(binary, base, env, "native", "npm", declarations=False)
        (repo / "dort.toml").write_text(
            "schema=1\n[[tools]]\nid='demo'\n[tools.install]\nprovider='npm'\n"
            "package='demo'\nversion='1.2.3'\n"
        )
        second = home / ".nvm/versions/node/v22.1.0"
        (second / "bin").mkdir(parents=True)
        program = second / "bin/node"
        program.write_bytes((home / "rt/bin/node").read_bytes())
        program.chmod(0o700)
        cli = second / "lib/node_modules/npm/bin/npm-cli.js"
        cli.parent.mkdir(parents=True)
        cli.write_text("fixture npm CLI")
        with Session([binary, "tui"], scoped, (40, 140)) as session:
            session.wait(b"loaded.")
            session.press(b"t", b"Tools / Declared")
            session.wait(b"Not checked")
            session.send(b"4")
            session.wait(b"Package managers")
            session.wait(b"Homebrew")
            session.wait(b"npm")
            session.send(b"\x1b[B\r")
            session.wait(b"Install location")
            assert b"Command search folders" not in session.screen.text()
            session.send(b"\x1bOS")  # F4
            session.wait(b"Choose Node runtime")
            session.wait(b"v22.1.0")
            session.send(b"\x1b[H\r")
            session.wait(b"Enter Save on this host")
            assert calls(home) == ""
            session.send(b"\x1b[17~")  # F6
            session.wait(b"Choose install location")
            session.click_label("Run npm prefix discovery")
            session.send(b"\r")
            session.wait(str(home / "globals").encode())
            assert calls(home) == "P"
            # Re-select native installation instead of the discovered suggestion.
            session.send(b"\x1b[17~")
            session.wait(b"Choose install location")
            session.send(b"\x1b[H\r")
            session.wait(b"Enter Save on this host")
            session.send(b"\r")
            session.done()
            session.wait(b"Package managers")
            assert calls(home) == "P"
            session.send(b"1")
            session.wait(b"Tools / Declared tools")
            session.send(b"c")
            session.wait(b"Review installed checks")
            session.ready_review(b"y Run checks")
            assert calls(home) == "P"
            session.send(b"y")
            session.done()
            session.wait(b"Missing")
            session.send(b"i")
            session.wait(b"Review missing installs")
            session.ready_review(b"y Install missing")
            session.send(b"y")
            session.done()
            session.wait(b"Installed")
            session.send(b"q")
            session.finish()
            assert calls(home).count("I") == 1, calls(home)
            data = tomllib.loads((repo / "dort.toml").read_text())
            assert [t["id"] for t in data["tools"]] == ["demo"]
            assert "runtime_tool" not in data["tools"][0]["install"]
            assert (home / "rt/bin/node").is_file()
        print("PASS npm-only declaration, runtime and install-location pickers, approved prefix discovery, native-prefix install")


if __name__ == "__main__":
    run(sys.argv[1] if len(sys.argv) > 1 else artifact(["build", "-p", "dort"], "binary"))
