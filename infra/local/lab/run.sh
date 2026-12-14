#!/bin/sh
set -eu
: "${LAB_STATE:?run through the lab entrypoint}"
profile=$1
case "$profile" in
    steady) rate=16; seconds=30 ;;
    step) rate=32; seconds=30 ;;
    spike) rate=64; seconds=20 ;;
    soak) rate=16; seconds=28800 ;;
    *) exit 2 ;;
esac
dir="$LAB_STATE/results"
mkdir -p "$dir"
run=$(mktemp -d "$dir/$profile.XXXXXX")
printf 'Lab evidence %s\n' "$run"
git rev-parse HEAD >"$run/revision"
git status --porcelain >"$run/worktree"
kubectl get deploy api web -o json >"$run/deployments"
jq -e '[.items[]|{deployment:.metadata.name,
    images:[.spec.template.spec.containers[].image],ready:.status.readyReplicas}] | select(length==2)' "$run/deployments" >"$run/images.json"
kubectl top pods >"$run/start.txt"
rc=0
target=.chrono-harness/state/lab-load/cargo
rustup run 1.97.0 cargo build --locked --release --manifest-path infra/local/lab/load/Cargo.toml \
    --target-dir "$target"
shasum -a 256 "$target/release/l4h-lab-load" >"$run/checksum"
mkfifo "$run/events"
traffic=
# shellcheck disable=SC2329 # Called by the EXIT trap.
cleanup() {
    status=$?
    trap - EXIT HUP INT TERM
    if [ -n "$traffic" ]; then
        kill "$traffic" 2>/dev/null || :
        wait "$traffic" || :
    fi
    rm -f "$run/events"
    printf '%s\n' "$status" >"$run/exit"
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' HUP INT TERM
"$target/release/l4h-lab-load" "$profile" "$LAB_STATE/ca.crt" \
    "${LAB_RPS:-$rate}" "${LAB_SECONDS:-$seconds}" "$LAB_STATE/voter.json" >"$run/events" &
traffic=$!
while IFS= read -r event; do
    printf '%s\n' "$event" >>"$run/results.jsonl"
    if [ "$profile" = soak ]; then
        elapsed=$(printf '%s\n' "$event" | jq -er '.elapsed_seconds // 0')
        if [ "$elapsed" -gt 0 ] && [ $((elapsed % 300)) = 0 ]; then
            kubectl top pods >"$run/resources-$elapsed.txt"
            sh infra/local/lab/identity/check.sh session </dev/null
        fi
    fi
done <"$run/events"
wait "$traffic" || rc=$?
traffic=
printf '%s\n' "$rc" >"$run/exit"
jq -c 'select(.event!="window")' "$run/results.jsonl"
kubectl top pods >"$run/end.txt"
exit "$rc"
