#!/bin/sh
set -eu

REPOSITORY="pigeonmal/nexa"
RELEASE_API="https://api.github.com/repos/${REPOSITORY}/releases/latest"
if [ "${NEXA_HOME+x}" = x ]; then
  custom_home=1
else
  custom_home=0
  NEXA_HOME="${HOME:?HOME is not set}/.nexa"
fi

case "$(uname -s):$(uname -m)" in
  Darwin:x86_64) target="x86_64-apple-darwin" ;;
  Darwin:arm64|Darwin:aarch64) target="aarch64-apple-darwin" ;;
  Linux:x86_64|Linux:amd64) target="x86_64-unknown-linux-gnu" ;;
  *)
    echo "Nexa installer does not support $(uname -s)/$(uname -m)." >&2
    exit 1
    ;;
esac

command -v curl >/dev/null 2>&1 || { echo "curl is required to install Nexa." >&2; exit 1; }
mkdir -p "$NEXA_HOME/bin"
metadata="${TMPDIR:-/tmp}/nexa-release-$$.json"
trap 'rm -f "$metadata"' EXIT HUP INT TERM
curl -fsSL --retry 2 -H 'User-Agent: nexa-installer' "$RELEASE_API" -o "$metadata"
version=$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"v\([0-9][0-9.]*\)".*/\1/p' "$metadata" | head -n 1)
if ! printf '%s\n' "$version" | awk -F. 'NF == 3 && $1 ~ /^(0|[1-9][0-9]*)$/ && $2 ~ /^(0|[1-9][0-9]*)$/ && $3 ~ /^(0|[1-9][0-9]*)$/ { valid=1 } END { exit !valid }'; then
  echo "Could not read the latest Nexa version from GitHub." >&2
  exit 1
fi

filename="nexa-${version}-${target}"
release_url="https://github.com/${REPOSITORY}/releases/download/v${version}/${filename}"
toolchain_dir="$NEXA_HOME/toolchains/$version/$target"
mkdir -p "$toolchain_dir"
binary_tmp="$toolchain_dir/.nexa.tmp.$$"
checksum_tmp="$toolchain_dir/.nexa.sha256.tmp.$$"
trap 'rm -f "$metadata" "$binary_tmp" "$checksum_tmp"' EXIT HUP INT TERM
curl -fsSL --retry 2 "$release_url" -o "$binary_tmp"
curl -fsSL --retry 2 "$release_url.sha256" -o "$checksum_tmp"
expected=$(awk 'NR == 1 { print tolower($1) }' "$checksum_tmp")
if [ "${#expected}" -ne 64 ] || ! printf '%s' "$expected" | grep -Eq '^[0-9a-f]{64}$'; then
  echo "The Nexa release has an invalid SHA-256 checksum." >&2
  exit 1
fi
if command -v shasum >/dev/null 2>&1; then
  actual=$(shasum -a 256 "$binary_tmp" | awk '{ print tolower($1) }')
elif command -v sha256sum >/dev/null 2>&1; then
  actual=$(sha256sum "$binary_tmp" | awk '{ print tolower($1) }')
else
  echo "Install shasum or sha256sum to verify the Nexa download." >&2
  exit 1
fi
if [ "$actual" != "$expected" ]; then
  echo "Nexa checksum verification failed." >&2
  exit 1
fi

chmod 755 "$binary_tmp"
mv "$binary_tmp" "$toolchain_dir/nexa"
launcher_tmp="$NEXA_HOME/bin/.nexa.tmp.$$"
cp "$toolchain_dir/nexa" "$launcher_tmp"
chmod 755 "$launcher_tmp"
mv "$launcher_tmp" "$NEXA_HOME/bin/nexa"
printf '%s\n' "$version" > "$NEXA_HOME/.default-version.tmp.$$"
mv "$NEXA_HOME/.default-version.tmp.$$" "$NEXA_HOME/default-version"

escaped_home=$(printf '%s' "$NEXA_HOME" | sed 's/[\\"$`]/\\&/g')
for profile in "$HOME/.profile" "$HOME/.bash_profile" "$HOME/.bashrc" "$HOME/.zprofile"; do
  if ! grep -Fq '# Nexa CLI path' "$profile" 2>/dev/null; then
    {
      printf '\n# Nexa CLI path\n'
      if [ "$custom_home" -eq 1 ]; then
        printf 'export NEXA_HOME="%s"\n' "$escaped_home"
        printf 'case ":$PATH:" in *":$NEXA_HOME/bin:"*) ;; *) PATH="$NEXA_HOME/bin:$PATH" ;; esac\nexport PATH\n'
      else
        printf 'case ":$PATH:" in *":$HOME/.nexa/bin:"*) ;; *) PATH="$HOME/.nexa/bin:$PATH" ;; esac\nexport PATH\n'
      fi
    } >> "$profile"
  fi
done

echo "Installed Nexa $version for $target in $NEXA_HOME."
echo "Open a new terminal to use nexa, or run: export PATH=\"$NEXA_HOME/bin:\$PATH\""
