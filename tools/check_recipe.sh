#!/bin/sh
# Exit 7. Run from the repository root with the commit the recipe started from.
set -eu
start=$(git rev-parse --verify "${1:?give the starting commit}^{commit}")
git diff --exit-code --stat "$start" HEAD -- '*.rs'
git diff --exit-code --stat --cached HEAD -- '*.rs'
git diff --exit-code --stat -- '*.rs'
new=$(git ls-files --others --exclude-standard -- '*.rs')
if [ -n "$new" ]; then
    printf 'New Rust files in the recipe:\n%s\n' "$new" >&2
    exit 1
fi
