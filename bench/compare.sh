#!/usr/bin/env bash
# Prints the median of every numeric field in two benchmark JSON lines files
# and the change between them.
#
#   bench/compare.sh before.jsonl after.jsonl
set -euo pipefail
(($# == 2)) || { echo "usage: $0 before.jsonl after.jsonl" >&2; exit 1; }

medians() {
  sed 's/^BENCH //' "$1" | jq -s '
    map(del(.schema, .binary_sha256, .revision, .run)) as $runs
    | [$runs[0] | to_entries[] | select(.value | type == "number") | .key] as $keys
    | [$keys[] as $k | {($k): ([$runs[][$k]] | sort | .[length / 2 | floor])}]
    | add'
}

jq -rn --argjson a "$(medians "$1")" --argjson b "$(medians "$2")" '
  ["field", "before", "after", "change"],
  ($a | keys[] as $k | [$k, $a[$k], ($b[$k] // "-"),
    (if ($b[$k] | type) == "number" and $a[$k] != 0
     then "\((($b[$k] - $a[$k]) / $a[$k] * 1000 | round) / 10)%" else "-" end)])
  | @tsv' | column -t -s $'\t'
