"""Measure TUI startup, navigation, and discovery in a disposable HOME."""

import argparse
import json
from pathlib import Path
import statistics
import tempfile
import time

from bench_tui import fixture, terminal


DOWN = b'\x1b[B'
RIGHT = b'\x1b[C'


def elapsed(start):
    return (time.monotonic_ns() - start) / 1e6


def press(session, key, *markers):
    assert any(marker not in session.screen.text() for marker in markers), markers
    start = time.monotonic_ns()
    session.send(key)
    for marker in markers:
        session.wait(marker)
    return elapsed(start)


def trial(binary, env, evidence, managed, candidates):
    result = {}
    start = time.monotonic_ns()
    with terminal.Session([str(binary), 'tui'], env, (28, 112)) as session:
        session.wait(b'loaded.')
        result['startup_ms'] = elapsed(start)
        assert f'Linked: {managed} '.encode() in session.screen.text()
        press(session, b'f', b'Files / Managed', b'[>] managed')
        press(session, RIGHT, b'   [ ] managed-0000')
        moves = [press(session, DOWN, f'›   [ ] managed-{i:04d}'.encode()) for i in range(10)]
        result['managed_move_ms'] = statistics.median(moves)
        evidence.with_suffix('.managed.txt').write_bytes(session.screen.text())

        discover_markers = (b'Files / Discover', b'.a-first', f'/ {candidates} shown'.encode(),
                            b'Space Mark/unmark')
        result['discover_first_ms'] = press(session, b'2', *discover_markers)
        evidence.with_suffix('.discover.txt').write_bytes(session.screen.text())
        press(session, b'1', b'Files / Managed')
        result['discover_return_ms'] = press(session, b'2', *discover_markers)
        evidence.with_suffix('.return.txt').write_bytes(session.screen.text())
        session.send(b'q')
        session.finish()
    return {**result, 'managed_moves': len(moves), 'candidates': candidates}


def startup_trial(binary, env, evidence, managed, _candidates):
    start = time.monotonic_ns()
    page = b'Files / Managed'
    linked = f'Linked: {managed} '.encode()
    rows = f'{managed} / {managed} shown'.encode()
    with terminal.Session([str(binary), 'tui'], env, (28, 112)) as session:
        session.wait(b'Dort /')
        first_paint = elapsed(start)
        evidence.with_suffix('.first-paint.txt').write_bytes(session.screen.text())
        session.send(b'f')
        while not any(marker in session.screen.text() for marker in (page, linked, b'Action unavailable')):
            assert session.code is None and elapsed(start) < terminal.TIMEOUT * 1000, session.screen.text()
            session.pump()
        screen = session.screen.text()
        early = page in screen and rows not in screen and linked not in screen
        if page not in session.screen.text():
            session.wait(linked)
            session.send(b'f')
            session.wait(page)
        managed_page = elapsed(start)
        evidence.with_suffix('.managed-first.txt').write_bytes(session.screen.text())
        session.wait(rows)
        session.wait(b'[>] managed')
        managed_list = elapsed(start)
        evidence.with_suffix('.managed-list.txt').write_bytes(session.screen.text())
        session.wait(b'loaded.')
        status_ready = elapsed(start)
        evidence.with_suffix('.managed-ready.txt').write_bytes(session.screen.text())
        session.send(b'q')
        session.finish()
    return {'first_paint_ms': first_paint, 'managed_page_ms': managed_page,
            'managed_list_ms': managed_list, 'status_ready_ms': status_ready,
            'navigated_before_load': early, 'managed_mappings': managed}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binaries', nargs='+', type=Path)
    parser.add_argument('--samples', type=int, default=7)
    parser.add_argument('--groups', type=int, default=30)
    parser.add_argument('--files', type=int, default=1000)
    parser.add_argument('--managed', type=int, default=1500)
    parser.add_argument('--startup-only', action='store_true')
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    if args.managed < 10 or args.samples < 1:
        parser.error('need at least 10 mappings and 1 sample')
    args.output.mkdir(parents=True, exist_ok=True)
    candidates = args.groups * (args.files + 1) + 3
    results, errors = [], []
    run_trial = startup_trial if args.startup_only else trial
    groups = 0 if args.startup_only else args.groups
    with tempfile.TemporaryDirectory(prefix='dort-tui-nav-') as temporary:
        env, repo = fixture(Path(temporary).resolve(), groups, args.files, args.managed)
        manifest = (repo / 'dort.toml').read_bytes()
        for run in range(-1, args.samples):
            for binary in args.binaries:
                evidence = args.output / f'{run}-{binary.name}'
                try:
                    result = run_trial(binary.resolve(), env, evidence, args.managed, candidates)
                    assert (repo / 'dort.toml').read_bytes() == manifest
                except (AssertionError, OSError) as error:
                    errors.append({'binary': binary.name, 'sample': run, 'error': str(error)})
                    continue
                if run >= 0:
                    results.append({'binary': binary.name, 'sample': run, **result})
    summary = {}
    for binary in args.binaries:
        rows = [row for row in results if row['binary'] == binary.name]
        summary[binary.name] = {
            'samples': len(rows),
            **({'navigated_before_load': sum(row['navigated_before_load'] for row in rows)}
               if args.startup_only else {}),
            **{key: {'median': statistics.median(values), 'min': min(values), 'max': max(values)}
               for key in (rows[0] if rows else {}) if key.endswith('_ms')
               if (values := [row[key] for row in rows])},
        }
    (args.output / 'runs.json').write_text(json.dumps({'results': results, 'errors': errors}, indent=2) + '\n')
    print(json.dumps({'summary': summary, 'errors': len(errors)}, indent=2))
    return bool(errors)


if __name__ == '__main__':
    raise SystemExit(main())
