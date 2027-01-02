#!/usr/bin/env python3
"""Native Scripts journey with disposable HOME and a real local Git index."""
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib

helper = runpy.run_path(str(Path(__file__).with_name("test-terminal.py")))
Session = helper["Session"]
artifact = helper["artifact"]

def run(binary):
    git = shutil.which("git")
    assert git, "Git required for tracked script fixtures"
    with tempfile.TemporaryDirectory(prefix="dort-scripts-pty-") as tmp:
        root = Path(tmp).resolve()
        home = root / "home"
        repo = root / "repo"
        home.mkdir()
        (repo / "scripts").mkdir(parents=True)
        env = {"HOME": str(home), "PATH": os.pathsep.join([str(Path(git).parent), "/usr/bin", "/bin"]),
               "TERM": "xterm-256color", "LANG": "C.UTF-8", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null"}
        def call(args, cwd=repo):
            result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True, check=False)
            assert result.returncode == 0, result.stderr + result.stdout
            return result.stdout
        def git_call(*args):
            return call([git, "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgSign=false", *args])
        (repo / "dort.toml").write_text("""
schema=1
[profiles]
available=["dev"]
[[tools]]
id="fixture-tool"
[tools.install]
provider="brew"
package="git"
[[files]]
id="fixture-file"
mode="link"
source="files/config"
target="~/.fixture"
[[scripts]]
id="setup"
source="scripts/setup.sh"
timeout_seconds=15
[[scripts]]
id="predecessor"
source="scripts/predecessor.sh"
policy="on-change"
""")
        (repo / "files").mkdir()
        (repo / "files/config").write_text("fixture config\n")
        (repo / "scripts/predecessor.sh").write_text("printf predecessor\n")
        (repo / "scripts/data input.txt").write_text("fixture input\n")
        (repo / "scripts/setup.sh").write_text('printf started > "$HOME/started"\nsleep 12\nprintf unexpected > "$HOME/unexpected"\n')
        git_call("init", "--initial-branch=main")
        git_call("add", "--all")
        git_call("commit", "-m", "fixture")
        call([binary, "--yes", "init", str(repo)])
        with Session([binary, "tui"], env, size=(50, 150)) as session:
            session.wait(b"loaded.")
            session.press(b"f", b"Files / Managed")
            session.press(b"k", b"Scripts / Declared")
            session.wait(b"1 Declared")
            session.wait(b"2 Sources")
            session.wait(b"3 History")
            rail = [line[:16] for line in session.screen.text().decode().splitlines()]
            tools = next(i for i, line in enumerate(rail) if "Tools" in line)
            scripts = next(i for i, line in enumerate(rail) if "Scripts" in line and i > 0)
            history = next(i for i, line in enumerate(rail) if "History" in line)
            assert tools < scripts < history, rail
            session.wait(b"r Review run")
            assert b"Switch pane" not in session.screen.text()
            session.press(b"\t", b"Script details [Active]")
            session.send(b"\t")
            session.settle()
            assert b"Script details [Active]" not in session.screen.text()
            # Create reviewed source without running it.
            session.click_label("2 Sources")
            session.wait(b"Scripts / Sources")
            session.wait(b"scripts/setup.sh")
            session.send(b"n")
            session.wait(b"New source under scripts/")
            session.send(b"\x1b")
            session.wait(b"Scripts / Sources")
            session.send(b"n")
            session.wait(b"New source under scripts/")
            session.send(b"\r")
            session.wait(b"Edit script source")
            session.send(b"\x13")  # Ctrl-S
            session.ready_review(b"y Save script source")
            assert not (repo / "scripts/new.sh").exists()
            session.send(b"y")
            session.wait(b"Script source saved")
            session.done()
            session.wait(b"Scripts / Sources")
            session.wait(b"scripts/new.sh")
            assert (repo / "scripts/new.sh").exists()
            # Open the undeclared source in the reader.
            session.send(b"\r")
            session.wait(b"Scripts / Sources / View source")
            session.wait(b"Esc Back")
            session.press(b"\x1b", b"2 Sources")
            # Add a declaration using the native form.
            session.press(b"1", b"Scripts / Declared")
            session.send(b"a")
            session.wait(b"Script ID")
            # Constrained fields accept choices, not manually typed paths or IDs.
            session.send(b"native\t")
            session.send(b"not-an-option")
            session.send(b"\x1bOQ")  # F2 More must work in focused fields.
            session.wait(b"More actions")
            session.click_label("Choose script source")
            session.send(b"\r")
            session.wait(b"Choose script source")
            session.click_label("Create source")
            session.send(b"\r")
            session.wait(b"New source under scripts/")
            session.send(b"\x15scripts/inline.sh\r")
            session.wait(b"Edit script source")
            session.send(b"\x13")
            session.ready_review(b"y Save script source")
            session.send(b"y")
            session.wait(b"Script source saved")
            session.done()
            session.wait(b"Script ID")
            session.wait(b"scripts/inline.sh")
            session.wait(b"native")
            assert (repo / "scripts/inline.sh").exists()
            session.send(b" ")
            session.wait(b"Choose script source")
            session.click_label("scripts/new.sh")
            session.send(b"\r")
            session.wait(b"Script ID")

            session.send(b"\t\t ")
            session.wait(b"Choose shell")
            session.click_label("bash")
            session.send(b"\r")
            session.wait(b"Script ID")

            session.send(b"\t ")
            session.wait(b"Choose policy")
            session.click_label("on-change")
            session.send(b"\r")
            session.wait(b"Script ID")

            session.send(b"\t ")
            session.wait(b"Choose profiles")
            session.click_label("dev")
            session.send(b"\x1b")  # Cancel the picker; the draft retains base.
            session.wait(b"Script ID")
            session.send(b" ")
            session.wait(b"Choose profiles")
            session.click_label("dev")
            session.send(b"\r")
            session.wait(b"Script ID")

            session.send(b"\t ")
            session.wait(b"Choose required tools")
            session.click_label("fixture-tool")
            session.send(b"\r")
            session.wait(b"Advanced")

            # Mouse click on a choice field opens the same dialog as Space.
            session.click_label("Required files")
            session.wait(b"Choose required files")
            session.click_label("fixture-file")
            session.send(b"\r")
            session.wait(b"Advanced")

            session.send(b"\t")
            session.wait(b"Arguments")
            session.send(b"\x1bOR")  # F3 adds a literal argument.
            session.send(b"one two")
            session.send(b"\x1bOR")
            session.send(b"literal quote")
            session.send(b"\t ")
            session.wait(b"Choose input files")
            assert b"scripts/new.sh" not in session.screen.text(), "Source must not be selectable as its own input"
            session.click_label("scripts/data input.txt")
            session.send(b"\r")
            session.wait(b"Advanced")

            session.send(b"\t ")
            session.wait(b"Choose preceding scripts")
            session.click_label("predecessor")
            session.send(b"\r")
            session.wait(b"Advanced")
            session.send(b"\r")
            session.ready_review(b"y Save script declaration")
            session.send(b"y")
            session.wait(b"Script declaration saved")
            session.done()
            session.wait(b"1 Declared")
            saved = next(s for s in tomllib.loads((repo / "dort.toml").read_text())["scripts"] if s["id"] == "native")
            assert saved["source"] == "scripts/new.sh", saved
            assert saved["interpreter"] == "bash" and saved["policy"] == "on-change", saved
            assert set(saved["profiles"]) == {"base", "dev"}, saved
            assert saved["requires"] == ["fixture-tool"], saved
            assert saved["requires_files"] == ["fixture-file"], saved
            assert saved["inputs"] == ["scripts/data input.txt"], saved
            assert saved["args"] == ["one two", "literal quote"], saved
            assert saved["after"] == ["predecessor"], saved
            # Editing retains the typed and selected values; the ID stays fixed.
            session.click_label("native")
            session.send(b"e")
            session.wait(b"Script ID (fixed)")
            session.wait(b"scripts/new.sh")
            session.send(b" ")
            session.wait(b"Choose script source")
            session.wait(b"Current")
            session.send(b"\x1b")
            session.wait(b"Script ID (fixed)")
            session.send(b"\x1b")
            session.wait(b"1 Declared")
            assert next(s for s in tomllib.loads((repo / "dort.toml").read_text())["scripts"] if s["id"] == "native") == saved
            assert not (home / "started").exists()
            git_call("add", "scripts/new.sh")
            # Select setup, review, then explicitly approve and cancel.
            session.send(b"\x1b[H")
            session.send(b"r")
            session.ready_review(b"y Run reviewed script")
            assert not (home / "started").exists()
            session.send(b"y")
            deadline = time.monotonic() + 10
            while not (home / "started").exists() and time.monotonic() < deadline:
                session.pump()
            assert (home / "started").exists(), "Approved script did not start"
            session.wait(b"Ctrl-C Cancel script")
            session.click_label("Ctrl-C Cancel script")
            session.wait(b"Cancelled")
            assert b"Stopping script" not in session.screen.text(), "Cancelled receipt must not retain a stopping message"
            session.send(b"e")
            session.wait(b"Review private output export")
            session.ready_review(b"y Save private copy")
            assert not list(home.rglob("script-output/*.txt")), "Review must not write output"
            session.send(b"y")
            session.wait(b"Private script output saved")
            exports = list(home.rglob("script-output/*.txt"))
            assert len(exports) == 1, exports
            assert exports[0].stat().st_mode & 0o777 == 0o600
            assert "Cancelled" in exports[0].read_text()
            session.done()
            session.wait(b"Dort / Scripts / Declared")
            session.press(b"3", b"Dort / Scripts / History")
            session.wait(b"Cancelled")
            session.send(b"\r")
            session.wait(b"Script attempt")
            session.send(b"\x1b")
            session.wait(b"3 History")
            session.send(b"q")
            session.finish()
        with Session([binary, "tui"], env, size=(24, 80)) as session:
            session.wait(b"loaded.")
            session.press(b"k", b"Scripts / Declared")
            session.wait(b"1 Declared")
            session.send(b"\r")
            session.wait(b"Script details")
            session.send(b"\x1b")
            session.press(b"2", b"Scripts / Sources")
            session.wait(b"scripts/new.sh")
            session.press(b"3", b"Dort / Scripts / History")
            session.wait(b"Cancelled")
            session.send(b"q")
            session.finish()
        assert not (home / "unexpected").exists(), "Cancellation did not stop script"
        history = json.loads(call([binary,"--json","scripts","history"]))
        assert len(history)==1 and history[0]["status"]=="cancelled"
        assert history[0]["snapshot_cleaned"], history
        # Populate legacy records, rebuild once, and exercise indexed pages.
        matches = list(home.rglob("scripts-attempts"))
        assert len(matches) == 1, matches
        saved_records = matches[0]
        for i in range(1, 106):
            archived = dict(history[0])
            archived["id"] = f"{i:064x}"
            archived["script"] = f"archived-{i:03d}"
            archived["started_ns"] = archived["started_ns"] - i
            archived.pop("snapshot", None)
            path = saved_records / (archived["id"] + ".json")
            path.write_text(json.dumps(archived))
            path.chmod(0o600)
        call([binary, "scripts", "rebuild-history"])
        with Session([binary, "tui"], env, size=(50, 150)) as session:
            session.wait(b"loaded.")
            session.press(b"k", b"Scripts / Declared")
            session.press(b"3", b"Dort / Scripts / History")
            session.wait(b"Load older attempts")
            assert b"archived-100" not in session.screen.text()
            session.send(b"\x1b[17~")  # F6: load the next indexed page.
            session.wait(b"archived-100")
            session.send(b"/")
            session.send(b"archived-105 status:cancelled\r")
            session.wait(b"archived-105")
            assert b"archived-104" not in session.screen.text()
            session.send(b"q")
            session.finish()
        with Session([binary, "tui"], env, size=(14, 48)) as session:
            session.wait(b"loaded.")
            session.wait(b"F8 Sections")
            session.click_label("F8 Sections")
            session.wait(b"Sections")
            session.send(b"k")
            session.wait(b"1 Declared")
            session.send(b"3")
            session.wait(b"3 History")
            session.send(b"/setup\r")
            session.wait(b"Cancelled")
            session.send(b"q")
            session.finish()
        print("PASS native script create, choice-based declaration, reviewed cancellation/export, indexed filters and compact navigation")

if __name__ == "__main__":
    run(sys.argv[1] if len(sys.argv)>1 else artifact(["build","-p","dort"],"binary"))
