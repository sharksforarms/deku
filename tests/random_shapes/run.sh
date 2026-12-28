#!/usr/bin/env bash
# Checks random deku types. Each seed gives one program.
#
# usage: run.sh FIRST_SEED PROGRAMS SHAPES INPUTS [cargo build option...]
#
# It writes the findings to report.log and the compile errors to errors.log.
# It exits with 1 if there are any.
#
# For example, `run.sh 1 24 50 300` checks 24 programs of 50 types with 300 inputs
# each. A finding such as `s7_12` is type 12 of seed 7, in src/bin/seed_7.rs.
set -euo pipefail
cd "$(dirname "$0")"
first=$1 programs=$2 shapes=$3 inputs=$4
shift 4
target=${CARGO_TARGET_DIR:-target}

mkdir -p src/bin
rm -f src/bin/seed_*.rs "$target"/debug/seed_*
for ((seed = first; seed < first + programs; seed++)); do
    python3 generate.py "$seed" "$shapes" "src/bin/seed_$seed.rs"
done

# A shape that does not compile is a finding, so the other programs still run.
cargo build --keep-going --message-format short "$@" 2>build.log || true
grep -E "error(\[|:)" build.log | grep -v "could not compile" >errors.log || true

jobs=$(nproc)
find "$target/debug" -maxdepth 1 -name 'seed_*' -type f -executable -print0 |
    sort -z | xargs -0 -P "$((jobs > 4 ? jobs - 4 : 1))" -I{} sh -c \
    '"$1" "$2" 1 || echo "FOUND crash $1"' _ {} "$inputs" >report.log

echo "shapes checked: $(grep -c '^CHECKED' report.log || true)"
echo "compile errors: $(wc -l <errors.log)"
echo "findings:"
grep '^FOUND' report.log | awk '{print $2}' | sort | uniq -c || true
! grep -q '^FOUND' report.log && [[ ! -s errors.log ]] && grep -q '^CHECKED' report.log
