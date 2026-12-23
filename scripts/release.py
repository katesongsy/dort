#!/usr/bin/env python3
"""Native release packaging/verification. Self-tests never build or publish anything."""
import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import platform
import re
import shutil
import struct
import subprocess
import tarfile
import tempfile
import time
import unittest
from unittest import mock
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
ELF64_LE, ELF64_BE, MACHO64 = b"\x7fELF\x02\x01", b"\x7fELF\x02\x02", b"\xcf\xfa\xed\xfe"
S390X_TARGET = "s390x-unknown-linux-gnu"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("Linux", "x86_64", "Ubuntu 24.04 or newer (glibc 2.39+)", (ELF64_LE, "<H", 18, 62)),
    "aarch64-unknown-linux-gnu": ("Linux", "aarch64", "Ubuntu 24.04 or newer (glibc 2.39+)", (ELF64_LE, "<H", 18, 183)),
    S390X_TARGET: ("Linux", "s390x", "Ubuntu 24.04 or newer (glibc 2.39+)", (ELF64_BE, ">H", 18, 22)),
    "x86_64-apple-darwin": ("Darwin", "x86_64", "macOS 15 or newer", (MACHO64, "<I", 4, 0x1000007)),
    "aarch64-apple-darwin": ("Darwin", "arm64", "macOS 15 or newer", (MACHO64, "<I", 4, 0x100000C)),
}
MEMBERS = {"dort", "LICENSE", "BUILD-INFO.json", "THIRD-PARTY-NOTICES.txt", "RUST-COPYRIGHT.html"}
LIMIT = 64 * 1024 * 1024
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
FALLBACK_NOTICES = {
    ("age", "0.11.5"): ("LICENSE-APACHE", "LICENSE-MIT"),
    ("age-core", "0.11.0"): ("LICENSE-APACHE", "LICENSE-MIT"),
    ("bech32", "0.9.1"): ("LICENSE-MIT",),
    ("cookie-factory", "0.3.3"): ("LICENSE-MIT",),
    ("fluent-langneg", "0.13.1"): ("LICENSE-APACHE", "LICENSE-MIT"),
    ("intl_pluralrules", "7.0.2"): ("LICENSE-APACHE", "LICENSE-MIT"),
    ("io_tee", "0.1.1"): ("LICENSE-APACHE", "NOTICE"),
}


def version():
    table = (ROOT / "Cargo.toml").read_text().partition("[workspace.package]\n")[2].split("\n[", 1)[0]
    matches = re.findall(r'^version = "([^"]+)"$', table, re.M)
    if len(matches) != 1:
        raise ValueError("expected one literal workspace version")
    return matches[0]


def validate_tag(tag, expected):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag) or tag != "v" + expected:
        raise ValueError("stable release tag must match the workspace version")


def head():
    return subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()


def tagged_head(tag):
    commit = head()
    tagged = subprocess.check_output(["git", "rev-parse", "--verify", f"refs/tags/{tag}^{{commit}}"],
                                     cwd=ROOT, text=True).strip()
    if commit != tagged:
        raise ValueError("checkout does not match the release tag commit")
    return commit

def require_clean():
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT):
        raise ValueError("release packaging requires a clean source checkout")


def archive_name(tag, target):
    if target not in TARGETS:
        raise ValueError("unsupported release target")
    return f"dort-{tag}-{target}.tar.gz"


def check_binary(data, target):
    magic, field, offset, expected = TARGETS[target][3]
    valid = (data.startswith(magic) and len(data) >= offset + struct.calcsize(field)
             and struct.unpack_from(field, data, offset)[0] == expected)
    if not valid or len(data) > LIMIT:
        raise ValueError("binary format/architecture/size does not match target")


def dependency_notices(target):
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target,
    ], cwd=ROOT, text=True))
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    pending = [p["id"] for p in packages.values() if p["name"] == "dort" and p["source"] is None]
    seen = set()
    while pending:
        identity = pending.pop()
        if identity in seen:
            continue
        seen.add(identity)
        pending.extend(d["pkg"] for d in nodes[identity]["deps"]
                       if any(k["kind"] != "dev" for k in d["dep_kinds"]))
    sections = ["Third-party dependency notices\n\nNormal/build dependency closure resolved for " + target + ".\nDeclared license expressions and upstream notice texts follow; inclusion does not relicense Dort or assert every listed component is linked.\n"]
    for package in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"])):
        root = Path(package["manifest_path"]).parent
        files = {p for p in root.iterdir() if p.is_file() and p.name.lower().startswith(
            ("license", "licence", "notice", "copying", "copyright"))}
        if package.get("license_file"):
            files.add(root / package["license_file"])
        key = (package["name"], package["version"])
        fallback = not files and package["source"] == CRATES_IO and key in FALLBACK_NOTICES
        if fallback:
            root = ROOT / "scripts" / "release-notices"
            files = {root / "-".join(key) / name for name in FALLBACK_NOTICES[key]}
        if not package.get("license") or not files:
            raise ValueError("missing dependency license expression/notices: " + package["name"])
        sections.append(f"\n=== {package['name']} {package['version']} | {package['license']} ===\n")
        for path in sorted(files):
            resolved = path.resolve()
            if not resolved.is_relative_to(root.resolve()) or (fallback and resolved != path) or not resolved.is_file():
                raise ValueError(f"missing or unexpected dependency notice path: {path}")
            size = resolved.stat().st_size
            if size > 2 * 1024 * 1024 or (fallback and size == 0):
                raise ValueError(f"unexpected dependency notice size: {path}")
            sections.append("\n--- " + path.name + " ---\n" + resolved.read_bytes().decode("utf-8"))
    return "\n".join(sections).encode()


def pack(output, tag, target, commit, binary, rustc, notices, rust_copyright):
    check_binary(binary, target)
    output.mkdir(parents=True, exist_ok=True)
    name = archive_name(tag, target)
    info = {"version": tag[1:], "target": target, "commit": commit, "rustc": rustc,
            "minimum_runtime": TARGETS[target][2]}
    if not notices or not rust_copyright or max(len(notices), len(rust_copyright)) > 8 * 1024 * 1024:
        raise ValueError("missing or oversized third-party notice bundle")
    files = {"dort": binary, "LICENSE": (ROOT / "LICENSE").read_bytes(),
             "BUILD-INFO.json": (json.dumps(info, indent=2) + "\n").encode(),
             "THIRD-PARTY-NOTICES.txt": notices, "RUST-COPYRIGHT.html": rust_copyright}
    with (output / name).open("xb") as raw:
        with gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as compressed:
            with tarfile.open(fileobj=compressed, mode="w") as archive:
                for path, data in files.items():
                    entry = tarfile.TarInfo(path)
                    entry.size = len(data)
                    entry.mode = 0o755 if path == "dort" else 0o644
                    archive.addfile(entry, io.BytesIO(data))
    digest = hashlib.sha256((output / name).read_bytes()).hexdigest()
    (output / (name + ".sha256")).write_text(f"{digest}  {name}\n")
    return name


def collect_artifacts(artifacts, output, tag):
    ci = artifacts / "ci"
    expected = {f"release-{target}" for target in TARGETS if target != S390X_TARGET}
    if ci.is_symlink() or not ci.is_dir() or {path.name for path in ci.iterdir()} != expected:
        raise ValueError("expected exactly four native artifacts from push CI")
    files = []
    for target in TARGETS:
        source = artifacts / "s390x" if target == S390X_TARGET else ci / f"release-{target}"
        name = archive_name(tag, target)
        expected = {name, name + ".sha256"}
        if source.is_symlink() or not source.is_dir() or {path.name for path in source.iterdir()} != expected:
            raise ValueError(f"expected {name} and its checksum in {source}")
        for path in source.iterdir():
            if path.is_symlink() or not path.is_file() or path.stat().st_size > LIMIT:
                raise ValueError(f"unexpected artifact identity/size: {path}")
            files.append(path)
    output.mkdir(parents=True)
    for path in files:
        shutil.copyfile(path, output / path.name)

def verify(output, tag, commit):
    names = {archive_name(tag, target) for target in TARGETS}
    expected = names | {name + ".sha256" for name in names}
    if {p.name for p in output.iterdir()} != expected:
        raise ValueError("release must contain exactly five archives and their checksums")
    sums = []
    for target in TARGETS:
        name = archive_name(tag, target)
        path = output / name
        if path.is_symlink() or not path.is_file() or path.stat().st_size > LIMIT:
            raise ValueError("unexpected archive identity/size")
        line = f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {name}\n"
        if (output / (name + ".sha256")).read_text() != line:
            raise ValueError("archive checksum mismatch")
        with tarfile.open(path, "r:gz") as archive:
            entries = archive.getmembers()
            if len(entries) != len(MEMBERS) or {e.name for e in entries} != MEMBERS:
                raise ValueError("unexpected archive entries")
            for entry in entries:
                if not entry.isfile() or entry.uid or entry.gid or entry.mtime or entry.size > LIMIT:
                    raise ValueError("unexpected archive metadata")
                if entry.mode != (0o755 if entry.name == "dort" else 0o644):
                    raise ValueError("unexpected archive permissions")
            check_binary(archive.extractfile("dort").read(), target)
            info = json.load(archive.extractfile("BUILD-INFO.json"))
            if info != {"version": tag[1:], "target": target, "commit": commit,
                        "rustc": info.get("rustc"), "minimum_runtime": TARGETS[target][2]}:
                raise ValueError("release provenance mismatch")
            if not info["rustc"].startswith("rustc 1.99.1 "):
                raise ValueError("unexpected Rust toolchain")
            for name in ["THIRD-PARTY-NOTICES.txt", "RUST-COPYRIGHT.html"]:
                if not 0 < archive.getmember(name).size <= 8 * 1024 * 1024:
                    raise ValueError("missing or oversized third-party notice bundle")
            if not archive.extractfile("THIRD-PARTY-NOTICES.txt").read().startswith(b"Third-party dependency notices\n"):
                raise ValueError("unexpected dependency notice bundle")
            if archive.extractfile("LICENSE").read() != (ROOT / "LICENSE").read_bytes():
                raise ValueError("license mismatch")
        sums.append(line)
    return "".join(sorted(sums))


def package(output, tag, target):
    require_clean()
    system, machine, *_ = TARGETS[target]
    if (platform.system(), platform.machine()) != (system, machine):
        raise ValueError("release builds must run natively on their runtime platform")
    rustc = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True)
    if f"host: {target}\n" not in rustc or not rustc.startswith("rustc 1.99.1 "):
        raise ValueError("expected pinned native Rust toolchain")
    if system == "Darwin" and os.environ.get("MACOSX_DEPLOYMENT_TARGET") != "15.0":
        raise ValueError("macOS packages require explicit deployment target 15.0")
    if system == "Linux" and platform.libc_ver() != ("glibc", "2.39"):
        raise ValueError("Linux packages require reviewed Ubuntu 24.04 glibc baseline")
    result = subprocess.run(["cargo", "build", "--release", "--locked", "-p", "dort", "--target", target,
                             "--message-format=json"], cwd=ROOT, text=True, stdout=subprocess.PIPE, check=True)
    artifacts = [json.loads(line) for line in result.stdout.splitlines() if line.startswith("{")]
    binaries = [a["executable"] for a in artifacts if a.get("reason") == "compiler-artifact"
                and a.get("target", {}).get("name") == "dort" and a.get("executable")]
    if len(binaries) != 1:
        raise ValueError("expected one fresh Cargo executable artifact")
    binary = Path(binaries[0])
    with tempfile.TemporaryDirectory(prefix="dort-release-smoke-") as home:
        env = os.environ | {"HOME": home, "XDG_CONFIG_HOME": home + "/config", "XDG_STATE_HOME": home + "/state"}
        observed = subprocess.check_output([str(binary), "--version"], env=env, cwd=home, text=True, timeout=15)
        if observed.strip() != "dort " + tag[1:] or list(Path(home).iterdir()):
            raise ValueError("isolated binary version/no-state smoke check failed")
    require_clean()
    notices = dependency_notices(target)
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
    rust_copyright = (sysroot / "share/doc/rust/COPYRIGHT-library.html").read_bytes()
    require_clean()
    print(pack(output, tag, target, head(), binary.read_bytes(), rustc.splitlines()[0], notices, rust_copyright))


def check_ci(commit):
    repository = os.environ["GITHUB_REPOSITORY"]
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repository):
        raise ValueError("invalid GitHub repository")
    url = f"https://api.github.com/repos/{repository}/actions/workflows/ci.yml/runs?head_sha={commit}&status=success&per_page=100"
    headers = {"Accept": "application/vnd.github+json", "User-Agent": "dort-release",
               "Authorization": "Bearer " + os.environ["GH_TOKEN"]}
    for _ in range(30):
        with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=30) as response:
            runs = json.load(response)["workflow_runs"]
        successful = [r for r in runs if r["head_sha"] == commit and r["conclusion"] == "success"
                      and r["event"] == "push" and r["head_branch"] == "main"]
        if successful:
            run_id = successful[0]["id"]
            if type(run_id) is not int or run_id <= 0:
                raise ValueError("unexpected CI run identity")
            with Path(os.environ["GITHUB_OUTPUT"]).open("a") as output:
                output.write(f"run_id={run_id}\n")
            print(f"PASS successful CI for exact release commit: {run_id}")
            return
        time.sleep(20)
    raise ValueError("no successful main push CI for exact release commit")


def notes(tag):
    return f"""# Dort {tag}

Dort manages local dotfiles and tools from the terminal or command line.

## What's new

- Run reviewed setup scripts from the **Scripts** screen, with manual or on-change policy, tracked inputs, prerequisites and attempt history.
- Bind npm packages to a local Node runtime and install location in **Tools → 4 Settings**, and configure repository provider settings from Tools.
- Clone repositories from SSH sources with the SSH agent and known_hosts checks.
- Accept group-writable owned template files, and watch only live link mappings during apply.

## Upgrade notes

0.9.0 keeps the 0.8.0 local `state.db` format and `schema = 1` manifests. Existing files, links and saved copies continue to work. Set the shared Node runtime and npm install location in **Tools → 4 Settings**; older `runtime_tool` fields are ignored and removed when edited. Run `dort scripts rebuild-history` if an older binary wrote script records without updating the history index.

## Installation
Choose the archive matching your CPU and OS. Linux binaries require Ubuntu 24.04+ (glibc 2.39+); macOS binaries require macOS 15+. Verify its SHA-256 against `SHA256SUMS`, extract into an empty directory and run `./dort --version`. Checksums detect corruption, not an independent publisher signature. Each archive includes the MIT license, third-party dependency and Rust standard-library notices, and build provenance.

See the [getting-started guide](https://github.com/katesongsy/dort/blob/{tag}/docs/user/getting-started.md) for installation, a disposable-HOME walkthrough and TUI workflows, and the [safety guide](https://github.com/katesongsy/dort/blob/{tag}/docs/user/safety.md) before touching real configuration.

## Boundaries
Dort is experimental. Start with a disposable HOME. File and Git patch previews can show secrets. Read write reviews to the end before approving. Installs can run package-manager and package code and may leave partial effects. Backups are private, not encrypted.

[Full generated history](https://github.com/katesongsy/dort/blob/{tag}/CHANGELOG.md). Rust 1.99.1 is required only for building from source; Cargo installation is also documented in the getting-started guide.
"""


def self_test():
    class Guards(unittest.TestCase):
        def fixture(self, output, target, commit="a" * 40):
            magic, field, offset, value = TARGETS[target][3]
            data = bytearray(64)
            data[:len(magic)] = magic
            struct.pack_into(field, data, offset, value)
            pack(output, "v0.1.0", target, commit, bytes(data), "rustc 1.99.1 (fixture)",
                 b"Third-party dependency notices\nfixture", b"Rust library fixture notice")
        def fixtures(self, output):
            for target in TARGETS:
                self.fixture(output, target)
        def downloads(self, artifacts, s390x_commit="a" * 40):
            for target in TARGETS:
                if target == S390X_TARGET:
                    self.fixture(artifacts / "s390x", target, s390x_commit)
                else:
                    self.fixture(artifacts / "ci" / f"release-{target}", target)
        def test_tag(self):
            validate_tag("v0.1.0", "0.1.0")
            for tag in ["v0.2.0", "v0.1.0-dev", "../v0.1.0"]:
                with self.assertRaises(ValueError): validate_tag(tag, "0.1.0")
        def test_tagged_head_rejects_checkout_at_other_commit(self):
            with tempfile.TemporaryDirectory() as scope, mock.patch(__name__ + ".ROOT", Path(scope)):
                def git(*args):
                    return subprocess.check_output(["git", "-c", "user.name=Fixture", "-c", "user.email=test@example.com",
                                                    "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false", *args],
                                                   cwd=ROOT, text=True).strip()
                git("init", "-q")
                git("commit", "-qm", "release", "--allow-empty")
                git("tag", "-am", "release", "v0.1.0")
                self.assertEqual(tagged_head("v0.1.0"), git("rev-parse", "HEAD"))
                git("commit", "-qm", "different commit", "--allow-empty")
                with self.assertRaises(ValueError): tagged_head("v0.1.0")
        def test_check_ci_accepts_only_successful_exact_main_push(self):
            commit = "a" * 40
            good = {"id": 42, "head_sha": commit, "conclusion": "success", "event": "push", "head_branch": "main"}
            rejected = [good | {"id": 41, **changes} for changes in (
                {"head_sha": "b" * 40}, {"conclusion": "failure"}, {"conclusion": "skipped"},
                {"event": "pull_request"}, {"head_branch": "other"},
            )]
            with tempfile.TemporaryDirectory() as scope:
                output = Path(scope) / "output"
                env = {"GITHUB_OUTPUT": str(output), "GITHUB_REPOSITORY": "fixture/dort", "GH_TOKEN": "fixture"}
                def response(runs):
                    return io.StringIO(json.dumps({"workflow_runs": runs}))
                with mock.patch.dict(os.environ, env), mock.patch.object(time, "sleep"):
                    with mock.patch.object(urllib.request, "urlopen", side_effect=lambda *a, **kw: response(rejected)):
                        with self.assertRaises(ValueError): check_ci(commit)
                        self.assertFalse(output.exists())
                    with mock.patch.object(urllib.request, "urlopen", return_value=response(rejected + [good])) as fetch:
                        check_ci(commit)
                    self.assertIn(f"/actions/workflows/ci.yml/runs?head_sha={commit}", fetch.call_args.args[0].full_url)
                    self.assertEqual(output.read_text(), "run_id=42\n")
        def test_verify_downloads_from_two_sources(self):
            with tempfile.TemporaryDirectory() as scope:
                artifacts, output = Path(scope) / "artifacts", Path(scope) / "dist"
                self.downloads(artifacts)
                collect_artifacts(artifacts, output, "v0.1.0")
                self.assertEqual(len(verify(output, "v0.1.0", "a" * 40).splitlines()), 5)
        def test_ci_s390x_cannot_replace_release_run_artifact(self):
            with tempfile.TemporaryDirectory() as scope:
                artifacts, output = Path(scope) / "artifacts", Path(scope) / "dist"
                self.downloads(artifacts)
                s390x = artifacts / "s390x"
                (s390x / (archive_name("v0.1.0", S390X_TARGET) + ".sha256")).unlink()
                with self.assertRaises(ValueError): collect_artifacts(artifacts, output, "v0.1.0")
                shutil.rmtree(s390x)
                with self.assertRaises(ValueError): collect_artifacts(artifacts, output, "v0.1.0")
                self.fixture(artifacts / "ci" / f"release-{S390X_TARGET}", S390X_TARGET)
                with self.assertRaises(ValueError): collect_artifacts(artifacts, output, "v0.1.0")
                self.assertFalse(output.exists())
        def test_missing_ci_artifact_blocks_verification(self):
            with tempfile.TemporaryDirectory() as scope:
                artifacts, output = Path(scope) / "artifacts", Path(scope) / "dist"
                self.downloads(artifacts)
                shutil.rmtree(artifacts / "ci" / "release-x86_64-unknown-linux-gnu")
                with self.assertRaises(ValueError): collect_artifacts(artifacts, output, "v0.1.0")
                self.assertFalse(output.exists())
        def test_verify_downloads_reject_stale_s390x(self):
            with tempfile.TemporaryDirectory() as scope:
                artifacts, output = Path(scope) / "artifacts", Path(scope) / "dist"
                self.downloads(artifacts, s390x_commit="b" * 40)
                collect_artifacts(artifacts, output, "v0.1.0")
                with self.assertRaises(ValueError): verify(output, "v0.1.0", "a" * 40)
        def test_valid(self):
            with tempfile.TemporaryDirectory() as scope:
                output = Path(scope); self.fixtures(output)
                self.assertEqual(len(verify(output, "v0.1.0", "a" * 40).splitlines()), 5)
        def test_missing_platform(self):
            with tempfile.TemporaryDirectory() as scope:
                output = Path(scope); self.fixtures(output)
                next(output.glob("*.sha256")).unlink()
                with self.assertRaises(ValueError): verify(output, "v0.1.0", "a" * 40)
        def test_corruption(self):
            with tempfile.TemporaryDirectory() as scope:
                output = Path(scope); self.fixtures(output)
                next(output.glob("*.tar.gz")).write_bytes(b"corrupt")
                with self.assertRaises(ValueError): verify(output, "v0.1.0", "a" * 40)
        def test_wrong_commit(self):
            with tempfile.TemporaryDirectory() as scope:
                output = Path(scope); self.fixtures(output)
                with self.assertRaises(ValueError): verify(output, "v0.1.0", "b" * 40)
        def test_missing_notices(self):
            with tempfile.TemporaryDirectory() as scope:
                with self.assertRaises(ValueError):
                    pack(Path(scope), "v0.1.0", "x86_64-apple-darwin", "a" * 40,
                         b"\xcf\xfa\xed\xfe" + struct.pack("<I", 0x1000007), "rustc 1.99.1 (fixture)", b"", b"")
        def test_dependency_notice_fallback(self):
            with tempfile.TemporaryDirectory() as scope:
                crate = Path(scope) / "crate"
                crate.mkdir()
                package = {"id": "fixture", "name": "bech32", "version": "0.9.1", "source": CRATES_IO,
                           "manifest_path": str(crate / "Cargo.toml"), "license": "MIT"}
                nodes = [{"id": "dort", "deps": [{"pkg": "fixture", "dep_kinds": [{"kind": None}]}]},
                         {"id": "fixture", "deps": []}]

                def notices(**changes):
                    packages = [{"id": "dort", "name": "dort", "source": None}, package | changes]
                    metadata = json.dumps({"packages": packages, "resolve": {"nodes": nodes}})
                    with mock.patch.object(subprocess, "check_output", return_value=metadata):
                        return dependency_notices("aarch64-apple-darwin")

                copyright_line = b"Copyright (c) 2017 Clark Moody"
                self.assertIn(copyright_line, notices())
                for changes in ({"version": "0.9.2"}, {"source": "registry+https://example.com/index"},
                                {"license": None}, {"license_file": "missing.txt"}):
                    with self.subTest(changes=changes), self.assertRaises(ValueError):
                        notices(**changes)
                (crate / "LICENSE").write_text("Bundled license fixture\n")
                actual = notices()
                self.assertIn(b"Bundled license fixture", actual)
                self.assertNotIn(copyright_line, actual)
        def test_wrong_architecture(self):
            with self.assertRaises(ValueError): check_binary(b"not a binary", "x86_64-apple-darwin")
        def test_s390x_requires_big_endian_elf64_for_ibm_z(self):
            def elf(ident, machine):
                return b"\x7fELF" + ident + bytes(12) + machine + bytes(44)
            s390x = elf(b"\x02\x02", b"\x00\x16")
            check_binary(s390x, "s390x-unknown-linux-gnu")
            for data, target in [(elf(b"\x02\x01", b"\x16\x00"), "s390x-unknown-linux-gnu"),
                                 (elf(b"\x01\x02", b"\x00\x16"), "s390x-unknown-linux-gnu"),
                                 (elf(b"\x02\x02", b"\x00\x3e"), "s390x-unknown-linux-gnu"),
                                 (s390x[:19], "s390x-unknown-linux-gnu"),
                                 (s390x, "x86_64-unknown-linux-gnu"),
                                 (s390x, "aarch64-unknown-linux-gnu")]:
                with self.subTest(data=data[:20], target=target), self.assertRaises(ValueError):
                    check_binary(data, target)
    result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Guards))
    if not result.wasSuccessful(): raise SystemExit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    for name in ["self-test", "package", "verify", "check-ci"]: mode.add_argument("--" + name, action="store_true")
    parser.add_argument("--tag")
    parser.add_argument("--target", choices=TARGETS)
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    parser.add_argument("--artifacts", type=Path, help="separate CI and s390x download directories for --verify")
    args = parser.parse_args()
    if args.artifacts and not args.verify: parser.error("--artifacts requires --verify")
    if args.self_test:
        self_test(); return
    validate_tag(args.tag or "", version())
    if args.check_ci: check_ci(tagged_head(args.tag))
    elif args.package:
        if not args.target: parser.error("--package requires --target")
        package(args.output, args.tag, args.target)
    else:
        require_clean()
        commit = tagged_head(args.tag)
        if args.artifacts:
            collect_artifacts(args.artifacts, args.output, args.tag)
        sums = verify(args.output, args.tag, commit)
        for name, body in [("SHA256SUMS", sums), ("RELEASE.md", notes(args.tag))]:
            with (args.output / name).open("x") as output: output.write(body)
        print("PASS five archives, checksums, license, target and commit provenance")


if __name__ == "__main__":
    main()
