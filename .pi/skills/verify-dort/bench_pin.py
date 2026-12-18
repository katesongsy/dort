"""Measure a two-link pin from Managed to the completed receipt, in a disposable HOME."""
import argparse
import json
import statistics
import subprocess
import tempfile
import time
from pathlib import Path

from bench_tui import fixture, terminal


def run(binary, count, history, out):
    with tempfile.TemporaryDirectory(prefix='dort-pin-') as tmp:
        base = Path(tmp).resolve()
        env, repo = fixture(base, 0, 0, count)
        git = ['git', '-C', str(repo), '-c', 'user.name=Test', '-c', 'user.email=test@example.invalid']
        subprocess.run([*git, 'add', '.'], env=env, check=True)
        subprocess.run([*git, 'commit', '-qm', 'initial'], env=env, check=True)
        home = Path(env['HOME'])
        (Path(env['XDG_STATE_HOME']) / 'dort').mkdir(parents=True, mode=0o700)
        targets = [home / 'managed' / f'managed-{n:04d}' for n in range(count)]
        for _ in range(history):
            targets[-1].unlink()
            subprocess.run([binary, '--yes', 'files', 'apply'], env=env, check=True, stdout=subprocess.DEVNULL)
        with terminal.Session([str(binary), 'tui'], env, (38, 144)) as session:
            session.wait(b'loaded.')
            session.press(b'f', b'Files / Managed')
            session.press(b'l', b'managed-0000')
            session.press(b'j', '›   [ ] managed-0000'.encode())
            session.press(b' j ', b'2 marked')
            started = time.monotonic()
            session.press(b'P', b'Pin marked files')
            reviewed = time.monotonic()
            session.ready_review(b'y Pin marked files')
            out.with_suffix('.review').write_bytes(session.screen.text())
            start = time.monotonic()
            session.send(b'y')
            refresh = None
            while True:
                session.pump()
                screen = session.screen.text()
                now = time.monotonic()
                assert session.code is None and now - start < terminal.TIMEOUT and b'Could not finish' not in screen, screen.decode()
                if refresh is None and (b'Refreshing' in screen or b'Refresh repository' in screen):
                    refresh = now
                if b'Finished' in screen and b'Enter Done' in screen and b'Refreshing' not in screen:
                    break
            out.with_suffix('.receipt').write_bytes(screen)
            session.press(b'\r', b'Files / Managed')
            session.wait(b'Pinned')
            for target in targets[:2]:
                assert any(target.name.encode() in line and b'Pinned' in line
                           for line in session.screen.text().splitlines())
            out.with_suffix('.managed').write_bytes(session.screen.text())
            session.press(b'r', b'Recovery /')
            screen = session.screen.text()
            if b'Interruptions' in screen:
                key = b'1' if b'1 History' in screen else b'2' if b'2 History' in screen else b'h'
                session.press(key, b'Change pinned')
                session.wait(b'N/A')
            else:
                session.wait(b'Pinn Completed')
            out.with_suffix('.history').write_bytes(session.screen.text())
            session.send(b'q')
            session.finish()
        for i, target in enumerate(targets):
            source = repo / 'files' / target.name
            assert target.is_symlink() and (target.readlink() != source) == (i < 2)
            if i < 2:
                assert target.read_bytes() == source.read_bytes()
        return dict(binary=binary.name, review_ms=1000*(reviewed-started), write_ms=1000*((refresh or now)-start),
                    refresh_ms=1000*(now-(refresh or now)), receipt_ms=1000*(now-start))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binaries', type=Path, nargs='+')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--managed', type=int, default=46)
    parser.add_argument('--history', type=int, default=0)
    parser.add_argument('--samples', type=int, default=7)
    args = parser.parse_args()
    if args.managed < 2 or args.history < 0 or args.samples < 1:
        parser.error('need at least 2 files, nonnegative history and at least 1 sample')
    args.output.mkdir(parents=True, exist_ok=True)
    rows = []
    for trial in range(-1, args.samples):
        for binary in (args.binaries if trial % 2 else args.binaries[::-1]):
            row = run(binary.resolve(), args.managed, args.history, args.output / f'{trial}-{binary.name}')
            if trial >= 0:
                rows.append(row)
                (args.output / 'runs.json').write_text(json.dumps(rows, indent=2) + '\n')
    for binary in args.binaries:
        print(binary.name, {k: round(statistics.median(r[k] for r in rows if r['binary']==binary.name), 2)
                            for k in rows[0] if k.endswith('_ms')})
