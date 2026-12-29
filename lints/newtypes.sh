#!/usr/bin/env bash
# The newtype ratchet: the findings of lints/newtypes.yml, counted per file and held to
# lints/newtypes.baseline, which only shrinks. Runs in the directory it is started in.
#   newtypes.sh check               fails on a file above or below its baseline count
#   newtypes.sh baseline            lowers the baseline to the counts; never raises one
#   newtypes.sh baseline --initial  creates the baseline, once
set -euo pipefail

baseline=lints/newtypes.baseline

# One line per finding, file<TAB>line<TAB>column<TAB>source, without those silenced by
# `// newtype: <why>` on their own line or alone on the line before.
findings() {
    ast-grep scan --json=stream . |
        jq -r '[.file, .range.start.line + 1, .range.start.column + 1, (.lines | split("\n")[0])] | @tsv' |
        awk -F'\t' '
            function load(f,   n, x) {
                n = 0
                while ((getline x < f) > 0) src[f, ++n] = x
                close(f)
                loaded[f] = 1
            }
            {
                if (!($1 in loaded)) load($1)
                if (src[$1, $2] ~ /\/\/ newtype: *[^ ]/) next
                if (src[$1, $2 - 1] ~ /^[ \t]*\/\/ newtype: *[^ ]/) next
                print
            }' |
        sort -t$'\t' -k1,1 -k2,2n
}

# "file count" per file with findings, sorted by file.
counts() {
    cut -f1 | sort | uniq -c | awk '{ print $2, $1 }'
}

# "file baseline current" for every file in either, sorted by file.
compare() {
    awk 'FILENAME == ARGV[1] { b[$1] = $2; next }
         { c[$1] = $2 }
         END {
             for (f in b) print f, b[f], (f in c ? c[f] : 0)
             for (f in c) if (!(f in b)) print f, 0, c[f]
         }' "$baseline" "$1" | sort
}

tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT

case "${1:-}" in
check)
    [ -f "$baseline" ] || { echo "newtypes: no $baseline; create it with: just newtypes-baseline --initial" >&2; exit 1; }
    findings > "$tmp/findings"
    counts < "$tmp/findings" > "$tmp/counts"
    compare "$tmp/counts" > "$tmp/compared"
    status=0
    while read -r file allowed now; do
        if [ "$now" -gt "$allowed" ]; then
            echo "newtypes: $file has $now primitives where a newtype belongs; its baseline is $allowed:" >&2
            awk -F'\t' -v f="$file" '$1 == f { printf "  %s:%s:%s: %s\n", $1, $2, $3, $4 }' "$tmp/findings" >&2
            status=1
        elif [ "$now" -lt "$allowed" ]; then
            echo "newtypes: $file is down to $now from $allowed; run \`just newtypes-baseline\` so the baseline stays true" >&2
            status=1
        fi
    done < "$tmp/compared"
    if [ "$status" -ne 0 ] && awk '$3 > $2 { found = 1 } END { exit !found }' "$tmp/compared"; then
        echo "newtypes: give each new one a newtype, or put \`// newtype: <why>\` on its line or alone on the line before (lints/newtypes.yml)" >&2
    fi
    exit "$status"
    ;;
baseline)
    findings | counts > "$tmp/counts"
    if [ "${2:-}" = --initial ]; then
        [ ! -f "$baseline" ] || { echo "newtypes: $baseline exists; --initial only creates it" >&2; exit 1; }
    else
        [ -f "$baseline" ] || { echo "newtypes: no $baseline; create it with: just newtypes-baseline --initial" >&2; exit 1; }
        compare "$tmp/counts" > "$tmp/compared"
        if awk '$3 > $2 { printf "newtypes: %s would go from %s to %s; the baseline only shrinks\n", $1, $2, $3; found = 1 }
                END { exit !found }' "$tmp/compared" >&2; then
            exit 1
        fi
    fi
    cp "$tmp/counts" "$baseline"
    echo "newtypes: $baseline holds $(awk '{ n += $2 } END { print n + 0 }' "$baseline") in $(wc -l < "$baseline") files"
    ;;
*)
    echo "usage: newtypes.sh check | baseline [--initial]" >&2
    exit 2
    ;;
esac
