"""Measure startup and batch discovery in the real TUI with a disposable HOME."""

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'scripts'))
spec = importlib.util.spec_from_file_location('terminal_test', ROOT / 'scripts/test-terminal.py')
terminal = importlib.util.module_from_spec(spec)
spec.loader.exec_module(terminal)


def fixture(base, groups, files, managed):
    home, repo = base / 'home', base / 'repo'
    home.mkdir(mode=0o700)
    subprocess.run(['git', 'init', '-q', str(repo)], check=True)
    config = home / '.config'
    dort = config / 'dort'
    dort.mkdir(parents=True, mode=0o700)
    identity = hashlib.sha256(os.fsencode(repo)).hexdigest()
    local = dort / 'local.toml'
    local.write_text(f'schema=1\nactive_repository="{identity}"\n'
                     f'[repositories."{identity}"]\nroot={json.dumps(str(repo))}\n')
    local.chmod(0o600)
    sources = repo / 'files'
    sources.mkdir()
    targets = home / 'managed'
    targets.mkdir()
    manifest = ['schema=1\n']
    for index in range(managed):
        name = f'managed-{index:04d}'
        source = sources / name
        source.write_text('ordinary settings\n' * 128)
        (targets / name).symlink_to(source)
        manifest.append(f'[[files]]\nid="{name}"\nsource="files/{name}"\n'
                        f'target="~/managed/{name}"\nmode="link"\n')
    (repo / 'dort.toml').write_text(''.join(manifest))
    (home / '.a-first').write_text('first settings\n')
    (home / '.b-second').write_text('second settings\n')
    portable = config / 'portable'
    portable.mkdir()
    for group in range(groups):
        directory = portable / f'group-{group:03d}'
        directory.mkdir()
        for number in range(files):
            (directory / f'setting-{number:04d}').write_text('settings\n')
    return {'HOME': str(home), 'XDG_CONFIG_HOME': str(config),
            'XDG_STATE_HOME': str(home / '.local/state'),
            'PATH': os.environ['PATH'], 'TERM': 'xterm-256color', 'LANG': 'C.UTF-8'}, repo


def trial(binary, env, repo, evidence, managed, candidates):
    manifest = (repo / 'dort.toml').read_bytes()
    started = time.monotonic_ns()
    with terminal.Session([str(binary), 'tui'], env, (28, 112)) as session:
        session.wait(b'loaded.')
        loaded = time.monotonic_ns()
        overview = session.screen.text()
        assert f'Linked: {managed} '.encode() in overview, overview
        evidence.with_name(f'{evidence.name}-startup.txt').write_bytes(overview)
        session.send(b'f')
        session.wait(b'Files / Managed')
        if managed:
            session.wait(b'Linked')
        discover = time.monotonic_ns()
        session.send(b'2')
        session.wait(b'Discovery loaded;')
        session.wait(b'.b-second')
        session.wait(b'Space Mark/unmark')
        ready = time.monotonic_ns()
        screen = session.screen.text()
        expected = (b'.a-first', b'.b-second', b'Eligible', f'/ {candidates} shown'.encode())
        assert all(label in screen for label in expected), screen
        evidence.with_name(f'{evidence.name}-discover.txt').write_bytes(screen)
        session.click_label('.a-first')
        session.press(b' ', b'1 marked')
        session.click_label('.b-second')
        session.wait(b'Path:')
        session.press(b' ', b'2 marked')
        session.press(b'a', b'Files / Adopt marked')
        session.wait(b'files/.b-second')
        batch = session.screen.text()
        assert b'files/.a-first' in batch, batch
        evidence.with_name(f'{evidence.name}-batch.txt').write_bytes(batch)
        session.send(b'q')
        session.finish()
    for name, content in [('.a-first', 'first settings\n'), ('.b-second', 'second settings\n')]:
        path = Path(env['HOME']) / name
        assert not path.is_symlink() and path.read_text() == content
    assert (repo / 'dort.toml').read_bytes() == manifest
    return {'startup_ms': (loaded - started) / 1e6, 'discover_ms': (ready - discover) / 1e6}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binaries', nargs='+', type=Path)
    parser.add_argument('--samples', type=int, default=7)
    parser.add_argument('--groups', type=int, default=30)
    parser.add_argument('--files', type=int, default=1000)
    parser.add_argument('--managed', type=int, default=400)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    assert shutil.which('git')
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='dort-tui-perf-') as temporary:
        env, repo = fixture(Path(temporary).resolve(), args.groups, args.files, args.managed)
        candidates = args.groups * (args.files + 1) + 3
        results = []
        for run in range(args.samples):
            for binary in args.binaries:
                evidence = args.output / f'{run}-{binary.name}'
                result = trial(binary.resolve(), env, repo, evidence, args.managed, candidates)
                results.append({'binary': binary.name, 'sample': run, **result})
                print(results[-1], flush=True)
        (args.output / 'runs.json').write_text(json.dumps(results, indent=2) + '\n')


if __name__ == '__main__':
    main()
