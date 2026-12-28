#!/bin/sh
# Build only in a fresh temporary directory. The original is the present resident.rs.
# The candidate is the plain four-quarter cursor. They share the exact same table,
# admission types, generators, audit and controls.
set -eu
cd "$(dirname "$0")"
out=$(mktemp -d)
cp ../resident.rs ../radix.rs "$out/"
patch -s -F 0 "$out/resident.rs" < cursor.patch
{
    echo 'impl<const M: usize> Table<M> {'
    for method in adaptive fast; do
        sed -n "/^    fn $method<const TRACE/,/^    }\$/p" ../resident.rs
    done | sed 's/fn adaptive</fn original_adaptive</;s/fn fast</fn original_fast</;s/\.fast::/.original_fast::/'
    echo '}'
    echo 'impl<const M: usize> Bench<M> {'
    sed -n '/^    fn candidate<const TRACE/,/^}/p' ../resident.rs |
        sed 's/fn candidate</fn original</;s/\.adaptive::/.original_adaptive::/'
    cat paired.rs
} >> "$out/resident.rs"
sed '/^        Some("--bench")/i\
        Some("--paired") => paired(),\
        Some("--edges") => { edges::<30208>(); edges::<120832>(); },
' "$out/resident.rs" > "$out/experiment.rs"
rustc +1.99.0 --edition 2024 -O -Dwarnings "$out/experiment.rs" -o "$out/experiment"
"$out/experiment" --check
"$out/experiment" --edges
if [ "${1:-}" != --check ]; then
    "$out/experiment" --paired
fi
echo "Temporary build in $out" >&2
