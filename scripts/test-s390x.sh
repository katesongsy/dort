#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
IMAGE="ubuntu:24.04"
EMULATOR_IMAGE="dort-binfmt-s390x:qemu-10.2.3"
RUST="1.99.1"
TARGET="s390x-unknown-linux-gnu"
USER_PATH="/home/dort/.cargo/bin:/usr/local/bin:/usr/bin:/bin"
MEMORY_GIB_PER_JOB=3
TEST_TIMEOUT_SECONDS=3600

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

step() {
  printf '\n==> %s\n' "$*"
}

host() {
  local common installed cache_key mounts=()
  [ "$(id -u)" -ne 0 ] || die "run as a normal user. Tests need one, and outputs keep its file ownership."
  if [ -n "${RELEASE_TAG:-}" ]; then
    python3 - "$ROOT/scripts/release.py" <<'PY'
import os, runpy, sys
release = runpy.run_path(sys.argv[1])
tag = os.environ["RELEASE_TAG"]
release["validate_tag"](tag, release["version"]())
release["tagged_head"](tag)
PY
  fi
  command -v docker >/dev/null 2>&1 || die "Docker is required."
  step "Installing patched QEMU s390x emulator"
  docker build --load -t "$EMULATOR_IMAGE" "$ROOT/scripts/qemu-s390x"
  installed="$(docker run --rm --privileged "$EMULATOR_IMAGE" --uninstall s390x --install s390x 2>&1)"
  grep -qx 'installing: s390x OK' <<<"$installed" || die "cannot register $EMULATOR_IMAGE for s390x: $installed"
  common="$(git -C "$ROOT" rev-parse --path-format=absolute --git-common-dir)"
  case "$common/" in
    "$ROOT"/*) ;;
    *) mounts=(-v "$common:$common:ro") ;;
  esac
  cache_key="$(printf '%s\n' "$ROOT" "$(id -u)" | git -C "$ROOT" hash-object --stdin)"
  mkdir -p "$ROOT/target"
  docker run --rm --platform linux/s390x \
    -e HOST_UID="$(id -u)" -e HOST_GID="$(id -g)" -e DORT_S390X_JOBS -e RELEASE_TAG \
    -v "$ROOT:/src" -v "dort-s390x-$cache_key-target:/src/target" -v "dort-s390x-$cache_key-home:/home/dort" ${mounts[@]+"${mounts[@]}"} \
    -w /src "$IMAGE" /src/scripts/test-s390x.sh --container
}

bounded_jobs() {
  local memory cpus jobs
  memory="$(awk '/^MemTotal:/ { print int($2 / 1048576) }' /proc/meminfo)"
  cpus="$(nproc)"
  jobs=$((memory / MEMORY_GIB_PER_JOB))
  [ "$jobs" -le "$cpus" ] || jobs="$cpus"
  [ "$jobs" -ge 1 ] || jobs=1
  printf '%s\n' "$jobs"
}

check_stat_nsec() {
  step "Checking file timestamp nanoseconds"
  gcc -x c -o /tmp/stat-nsec - <<'C'
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/stat.h>

int main(void) {
  char path[] = "/tmp/stat-nsec-XXXXXX";
  struct timespec times[2] = {{1, 123456789}, {1, 123456789}};
  struct stat by_fd, by_path;
  int fd = mkstemp(path);
  if (fd < 0 || futimens(fd, times) || fstat(fd, &by_fd) || fstatat(AT_FDCWD, path, &by_path, 0)) {
    perror(path);
    return 2;
  }
  printf("mtime nanoseconds: fstat %ld, fstatat %ld\n", by_fd.st_mtim.tv_nsec, by_path.st_mtim.tv_nsec);
  return by_fd.st_mtim.tv_nsec != 123456789 || by_path.st_mtim.tv_nsec != 123456789;
}
C
  /tmp/stat-nsec || die "fstat drops file timestamp nanoseconds, so the s390x emulator lacks the scripts/qemu-s390x patch."
}

container() {
  local existing jobs
  [ "$(uname -m)" = s390x ] || die "expected an s390x container, got $(uname -m). Enable s390x emulation."
  [ "${HOST_UID:-0}" -ne 0 ] || die "HOST_UID must name a normal user."
  jobs="${DORT_S390X_JOBS:-$(bounded_jobs)}"
  [[ "$jobs" =~ ^[1-9][0-9]*$ ]] || die "DORT_S390X_JOBS must be a positive whole number."
  step "Preparing Ubuntu 24.04 s390x"
  printf 'Memory: %s. CPUs: %s. Build and test jobs: %s. Dev and test debug info: off.\n' \
    "$(awk '/^MemTotal:/ { printf "%.1f GiB", $2 / 1048576 }' /proc/meminfo)" "$(nproc)" "$jobs"
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -qq -y --no-install-recommends ca-certificates curl gcc git libc6-dev openssh-client python3 >/dev/null
  check_stat_nsec
  existing="$(getent passwd "$HOST_UID" | cut -d: -f1 || true)"
  [ -z "$existing" ] || userdel "$existing"
  getent group "$HOST_GID" >/dev/null || groupadd -g "$HOST_GID" dort
  useradd -u "$HOST_UID" -g "$HOST_GID" -M -d /home/dort -s /bin/bash dort
  for volume in /home/dort /src/target; do
    [ "$(stat -c %u "$volume")" = "$HOST_UID" ] || chown -R "$HOST_UID:$HOST_GID" "$volume"
  done
  exec setpriv --reuid="$HOST_UID" --regid="$HOST_GID" --init-groups \
    env -i HOME=/home/dort USER=dort LOGNAME=dort LANG=C.UTF-8 PYTHONUNBUFFERED=1 PATH="$USER_PATH" \
    CARGO_BUILD_JOBS="$jobs" CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 RELEASE_TAG="${RELEASE_TAG:-}" \
    /src/scripts/test-s390x.sh --user
}

user() {
  local tag
  cd /src
  # Docker Desktop can expose bind roots as root-owned.
  git config --global --replace-all safe.directory /src
  step "Installing Rust $RUST"
  if [ ! -x "$HOME/.cargo/bin/rustup" ]; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
      sh -s -- -y -q --no-modify-path --profile minimal --default-toolchain none >/dev/null
  fi
  rustup toolchain install "$RUST" --profile minimal --component clippy --component rustfmt
  rustup default "$RUST"

  step "Runtime platform evidence"
  uname -sm
  rustc -Vv
  git --version
  python3 --version
  python3 - <<'PY'
import os, tempfile
assert os.geteuid() != 0, "Permission tests require a non-root user"
with tempfile.TemporaryDirectory() as ordinary, tempfile.TemporaryDirectory(dir="/dev/shm") as other:
    assert os.stat(ordinary).st_dev != os.stat(other).st_dev, "Cross-device tests require distinct filesystems"
PY

  step "Workspace tests, one process per test"
  python3 scripts/test.py --self-test
  python3 scripts/test.py full --jobs "$CARGO_BUILD_JOBS" --timeout "$TEST_TIMEOUT_SECONDS"

  step "Disposable HOME workflow"
  cargo build --workspace --locked
  python3 .pi/skills/verify-dort/test_drive.py
  python3 .pi/skills/verify-dort/drive.py smoke

  step "Installer and release guards"
  python3 scripts/test-install.py --self-test
  python3 scripts/test-install.py
  python3 scripts/release.py --self-test

  step "Package stable-version native binary"
  tag="${RELEASE_TAG:-v$(python3 -c 'import runpy; print(runpy.run_path("scripts/release.py")["version"]())')}"
  if [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    rm -f "dist/dort-$tag-$TARGET.tar.gz" "dist/dort-$tag-$TARGET.tar.gz.sha256"
    python3 scripts/release.py --package --tag "$tag" --target "$TARGET"
  else
    echo "SKIP release archive: workspace version is not a stable release"
  fi
}

case "${1:-}" in
  "") host ;;
  --container) container ;;
  --user) user ;;
  *) die "usage: scripts/test-s390x.sh" ;;
esac
