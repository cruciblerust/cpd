#!/usr/bin/env bash
# Fetch every corpus in bench/manifest.json at its pinned commit into bench/corpora/.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p corpora
python3 -I -c 'import json;[print(c["name"],c["repo"],c["sha"]) for c in json.load(open("manifest.json"))["corpora"]]' |
while read -r name repo sha; do
  dir="corpora/$name"
  if [ -d "$dir/.git" ] && [ "$(git -C "$dir" rev-parse HEAD)" = "$sha" ]; then
    echo "ok      $name"; continue
  fi
  rm -rf "$dir"; mkdir -p "$dir"
  git -C "$dir" init -q
  git -C "$dir" fetch -q --depth 1 "$repo" "$sha"
  git -C "$dir" -c advice.detachedHead=false checkout -q FETCH_HEAD
  echo "fetched $name @ ${sha:0:12}"
done
