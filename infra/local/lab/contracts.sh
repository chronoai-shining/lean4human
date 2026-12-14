#!/bin/sh
# The lab entrypoint checks the owner, kubeconfig server and namespace UID.
set -eu
umask 077
: "${LAB_STATE:?run through the lab entrypoint}" "${KUBECONFIG:?missing local context}"
mkdir -p "$LAB_STATE/results"
run=$(mktemp -d "$LAB_STATE/results/contracts.XXXXXX")
printf 'Contract evidence %s\n' "$run"
git rev-parse HEAD >"$run/revision"
git status --porcelain >"$run/worktree"
pod=
forward=
drain=

finish() {
    status=$?
    trap - EXIT HUP INT TERM
    if [ -n "$forward" ]; then
        kill "$forward" 2>/dev/null || status=1
        wait "$forward" || { [ "$?" -eq 143 ] || status=1; }
    fi
    if [ -n "$drain" ]; then wait "$drain" || status=1; fi
    if [ -n "$pod" ]; then
        if [ "$status" -ne 0 ]; then
            kubectl logs "$pod" --all-containers >"$run/pod.log" 2>&1 || :
        fi
        if [ "$(kubectl get "$pod" -o jsonpath='{.metadata.uid}')" = "$uid" ]; then
            kubectl delete "$pod" --wait --timeout=90s || status=1
        else
            printf 'Contract pod identity changed, preserving %s\n' "$pod" >&2
            status=1
        fi
    fi
    printf '%s\n' "$status" >"$run/exit"
    exit "$status"
}
trap finish EXIT
trap 'exit 130' HUP INT TERM

export CARGO_PROFILE_DEV_DEBUG=0
unset TEST_REDIS_CA_FILE L4H_DISPATCH_TEST_PEER
api_test() {
    rustup run --install 1.97.0 cargo test --locked --manifest-path api/Cargo.toml \
        --target-dir .chrono-harness/state/api/cargo "$@"
}

# Keep compilation and its network downloads outside the assertion expiry window.
api_test --no-run
kubectl create -f infra/local/lab/contracts.yaml -o json >"$run/pod.json"
uid=$(jq -er '.metadata.uid | select(length>0)' "$run/pod.json")
pod=$(jq -er '.metadata.name | select(startswith("contracts-")) | "pod/" + .' "$run/pod.json")
kubectl wait "$pod" --for=condition=Ready --timeout=180s

# Read both native startup notifications once. A failed forward closes the FIFO.
mkfifo "$run/listeners"
kubectl port-forward --address 127.0.0.1 "$pod" :27017 :6379 >"$run/listeners" 2>"$run/forward.log" &
forward=$!
exec 3<"$run/listeners"
IFS= read -r mongo <&3
IFS= read -r redis <&3
cat <&3 > /dev/null &
drain=$!
exec 3<&-
port() {
    printf '%s\n' "$1" | jq -Rer --arg remote "$2" '
        capture("^Forwarding from 127[.]0[.]0[.]1:(?<port>[0-9]+) -> (?<remote>[0-9]+)$")
        | select(.remote == $remote) | .port'
}
mongo_port=$(port "$mongo" 27017)
redis_port=$(port "$redis" 6379)
export TEST_MONGODB_URI="mongodb://127.0.0.1:$mongo_port"
export TEST_REDIS_URL="redis://127.0.0.1:$redis_port/"
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost

check_contract() {
    file="$run/$1"
    rc=0
    api_test "$2" -- --ignored --exact --test-threads=1 --show-output >"$file.log" 2>&1 || rc=$?
    printf '%s\n' "$rc" >"$file.exit"
    [ "$rc" -eq 0 ] || { printf 'Contract failed, see %s.log\n' "$file" >&2; exit "$rc"; }
    # A logger can interrupt the progress line. Use the named successes footer
    # and the final count, since a filter matching zero tests exits zero.
    grep -Fx "    $2" "$file.log"
    grep -E '^test result: ok[.] 1 passed; 0 failed;|^15001 fresh |^research actors: ' "$file.log"
    grep -q '^test result: ok[.] 1 passed; 0 failed;' "$file.log"
}
check_contract mongo replay::tests::mongo_replicas_claim_live_assertions_and_reject_every_replay
check_contract redis replay::tests::redis_replicas_claim_live_assertions_and_reject_every_replay
check_contract dispatch live::coordinator::tests::two_replicas_share_a_mailbox_and_recover_after_owner_exit
check_contract authenticated auth::tests::redis_proxy_validates_signature_claims_and_single_use
