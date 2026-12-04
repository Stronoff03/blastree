#!/usr/bin/env bash
# Installs the blastree binary for the composite action (action.yml): downloads
# the release archive for this runner, verifies its SHA-256 and sets the step
# output `bin`. With BLASTREE_BINARY set, uses that binary instead.
set -euo pipefail

fail() {
  echo "::error title=Blastree::$1"
  exit 1
}

if [[ -n "${BLASTREE_BINARY:-}" ]]; then
  [[ -x "$BLASTREE_BINARY" ]] || fail "binary '$BLASTREE_BINARY' does not exist or is not executable"
  echo "bin=$BLASTREE_BINARY" >>"$GITHUB_OUTPUT"
  exit 0
fi

version="${BLASTREE_VERSION:-}"
if [[ -z "$version" ]]; then
  if [[ "${BLASTREE_ACTION_REF:-}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    version="$BLASTREE_ACTION_REF"
  else
    version=latest
  fi
fi

case "${RUNNER_OS}-${RUNNER_ARCH}" in
  Linux-X64) target=x86_64-unknown-linux-musl ;;
  Linux-ARM64) target=aarch64-unknown-linux-musl ;;
  macOS-X64) target=x86_64-apple-darwin ;;
  macOS-ARM64) target=aarch64-apple-darwin ;;
  Windows-X64) target=x86_64-pc-windows-msvc ;;
  *) fail "no release binary for ${RUNNER_OS}/${RUNNER_ARCH}" ;;
esac

# `github.action_repository` is empty when the action is used as `uses: ./`;
# it then comes from the repository being checked.
repository="${BLASTREE_ACTION_REPOSITORY:-${GITHUB_REPOSITORY:-}}"
[[ -n "$repository" ]] || fail "cannot tell which repository the action comes from; set the 'binary' input"

if [[ -n "${BLASTREE_RELEASE_URL:-}" ]]; then
  # Tests point this at a local directory (file://).
  url="$BLASTREE_RELEASE_URL"
elif [[ "$version" == latest ]]; then
  url="https://github.com/${repository}/releases/latest/download"
else
  url="https://github.com/${repository}/releases/download/${version}"
fi
archive="blastree-${target}.tar.gz"
dir="${RUNNER_TEMP}/blastree-${target}"
mkdir -p "$dir"
cd "$dir"

curl -fsSL --retry 3 -o "$archive" "${url}/${archive}" || fail "cannot download ${url}/${archive}"
curl -fsSL --retry 3 -o "${archive}.sha256" "${url}/${archive}.sha256" || fail "cannot download the checksum of ${archive}"

expected="$(cut -d ' ' -f 1 <"${archive}.sha256")"
if command -v sha256sum >/dev/null; then
  actual="$(sha256sum "$archive" | cut -d ' ' -f 1)"
else
  actual="$(shasum -a 256 "$archive" | cut -d ' ' -f 1)"
fi
[[ -n "$expected" && "$expected" == "$actual" ]] || fail "checksum mismatch for ${archive}"

# Relative paths: Git Bash's tar reads `D:\...` as a remote host.
tar -xzf "$archive"
bin="blastree"
[[ "$target" == *windows* ]] && bin="blastree.exe"
[[ -f "$bin" ]] || fail "${archive} does not contain ${bin}"
chmod +x "$bin"
echo "Installed blastree ${version} (${target})"
echo "bin=${dir}/${bin}" >>"$GITHUB_OUTPUT"
