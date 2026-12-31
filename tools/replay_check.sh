#!/usr/bin/env bash
# Checks that a change does not alter gameplay. Plays fixed-seed AI-vs-AI games in the
# headless client and compares everything they print and log, byte for byte, with a
# recording made before the change.
#
#   tools/replay_check.sh record    before the change: record the baseline
#   tools/replay_check.sh check     after it: play the games again and compare
#
# Recordings go under target/replay/. The time each game took is printed next to the
# recorded time, so the same two commands show whether the engine got faster.
set -euo pipefail
cd "$(dirname "$0")/.."

case "${1:-}" in
    record) out=target/replay/baseline ;;
    check) out=target/replay/current ;;
    *)
        echo "usage: $0 record|check" >&2
        exit 2
        ;;
esac
baseline=target/replay/baseline

# Name and headless arguments of each game: a long small game with a lot of combat,
# two on the desktop client's map size, and a crowded game with hundreds of units.
games=(
    "duel --seed 42 --max-turns 200"
    "four_players --seed 7 --width 60 --height 60 --players 4 --max-turns 120"
    "three_players --seed 144 --width 60 --height 60 --players 3 --max-turns 200"
    "crowded --seed 99 --width 30 --height 20 --max-turns 300"
)

cargo build --release --quiet -p fc3_headless
if [[ $out != "$baseline" && ! -d $baseline ]]; then
    echo "no baseline: run '$0 record' on the code before the change" >&2
    exit 2
fi
rm -rf "$out"
mkdir -p "$out"

status=0
for game in "${games[@]}"; do
    read -r name args <<<"$game"
    start=$(date +%s%N)
    # The log's path is printed, and differs between the two recordings
    # shellcheck disable=SC2086
    target/release/fc3_headless $args --verbose --save-log "$out/$name.json" 2>&1 |
        grep -v '^Game log saved to' >"$out/$name.txt"
    elapsed=$((($(date +%s%N) - start) / 1000000))
    echo "$elapsed" >"$out/$name.ms"

    if [[ $out == "$baseline" ]]; then
        echo "$name: recorded (${elapsed} ms)"
    elif cmp -s "$out/$name.txt" "$baseline/$name.txt" &&
        cmp -s "$out/$name.json" "$baseline/$name.json"; then
        echo "$name: same (${elapsed} ms, was $(cat "$baseline/$name.ms") ms)"
    else
        echo "$name: DIFFERENT (compare $out/$name.txt with $baseline/$name.txt)"
        status=1
    fi
done
exit $status
