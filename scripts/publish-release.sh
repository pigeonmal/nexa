#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

if ! command -v git >/dev/null 2>&1; then
  echo "publish-release requires git" >&2
  exit 1
fi

python_bin=""
for candidate in python3 python3.12 python3.11; do
  if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c 'import tomllib' >/dev/null 2>&1; then
    python_bin="$candidate"
    break
  fi
done
if [[ -z "$python_bin" ]]; then
  echo "publish-release requires Python 3.11+ (tomllib)" >&2
  exit 1
fi

"$python_bin" scripts/version.py --check
version="$("$python_bin" -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["workspace"]["package"]["version"])')"
tag="v${version}"

branch="$(git branch --show-current)"
if [[ "$branch" != "main" ]]; then
  echo "Release from main; current branch is '${branch:-detached HEAD}'." >&2
  exit 1
fi

if [[ -n "$(git status --porcelain=v1 --untracked-files=all)" ]]; then
  echo "Commit or remove all working-tree changes before publishing ${tag}." >&2
  exit 1
fi

if ! git remote get-url origin >/dev/null 2>&1; then
  echo "The origin remote is required to publish ${tag}." >&2
  exit 1
fi

echo "Checking that main is pushed to origin..."
git fetch --tags origin main
remote_main="$(git rev-parse --verify FETCH_HEAD)"
head_commit="$(git rev-parse --verify HEAD)"
if [[ "$head_commit" != "$remote_main" ]]; then
  echo "Push the current main commit to origin before publishing ${tag}." >&2
  exit 1
fi

if git ls-remote --exit-code --tags origin "refs/tags/${tag}" >/dev/null 2>&1; then
  echo "Release tag ${tag} already exists on origin." >&2
  exit 1
fi

if git show-ref --verify --quiet "refs/tags/${tag}"; then
  local_tag_commit="$(git rev-parse --verify "refs/tags/${tag}^{commit}")"
  if [[ "$local_tag_commit" != "$head_commit" ]]; then
    echo "Local tag ${tag} already points to a different commit." >&2
    exit 1
  fi
  echo "Reusing local tag ${tag} on the current commit."
else
  git tag --annotate "$tag" --message "Nexa ${version}"
fi

git push origin "refs/tags/${tag}"
printf 'Pushed %s. GitHub Actions will build the CLI and VS Code extension, then publish the release.\n' "$tag"
