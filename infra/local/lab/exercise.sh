#!/bin/sh
set -eu
umask 077
: "${LAB_STATE:?use the lab entrypoint}"
case "$1" in
    fault|rollout|migration) rate=32; seconds=60 ;;
    scale) rate=320; seconds=150 ;;
    websocket) rate=12; seconds=120 ;;
    node) rate=16; seconds=120 ;;
    *) exit 2 ;;
esac
mkdir -p "$LAB_STATE/results"
run=$(mktemp -d "$LAB_STATE/results/$1.XXXXXX")
printf 'Exercise evidence %s\n' "$run"
. infra/local/lab/images.sh
record_images "$run"
selector=app.kubernetes.io/name=api
kubectl rollout status deployment/api --timeout=90s
kubectl get pods -o json -l "$selector" >"$run/before"
jq -e '[.items[]|select(any(.status.conditions[]; .type=="Ready" and .status=="True"))]
    | (map(.spec.nodeName)|unique|length) == 3' "$run/before"
kubectl top pods >"$run/start"
if [ "$1" = node ]; then
    . infra/local/lab/storage/common.sh
    . infra/local/lab/node.sh
    storage_snapshot "$run/before"
    kubectl get pods -n kube-system -l svccontroller.k3s.cattle.io/svcname=traefik \
        -o json >"$run/listeners"
    jq -e '(.items | length)==1 and .items[0].spec.nodeName=="k3d-l4h-lab-server-0"
        and all(.items[0].status.containerStatuses[]; .ready)' "$run/listeners"
    kubectl get pods -o wide >"$run/placement"
fi
if [ "$1" = migration ]; then
    . infra/local/lab/storage/common.sh
    # Restore only the missing derived aliases from the original synthetic input.
    # shellcheck disable=SC2016 # $unset is a MongoDB operator.
    mongo_command "$mongo_uri" lean4human '{"update":"proofProblems","updates":[
        {"q":{"labFixture":"catalog-v1","tags":[],"tagKeyAliases":[]},"multi":true,
        "u":{"$unset":{"tagKeyAliases":""}}}]}' >"$run/fixture"
    jq -e '.ok==1 and .nModified==10000' "$run/fixture"
fi
if [ "$1" = scale ]; then
    kubectl wait --for=condition=AbleToScale hpa/api --timeout=90s
    kubectl wait --for=jsonpath='{.status.readyReplicas}'=3 deployment/api --timeout=180s
fi
target=.chrono-harness/state/lab-load/cargo
rustup run 1.97.0 cargo build --locked --release --manifest-path infra/local/lab/load/Cargo.toml --target-dir "$target"
mkfifo "$run/events"
traffic=
reader=
# shellcheck disable=SC2329 # Called by the EXIT trap.
finish() {
    status=$?
    trap - EXIT HUP INT TERM
    if [ -n "$traffic" ]; then
        kill "$traffic" 2>/dev/null || :
        wait "$traffic" || :
    fi
    if [ -n "$reader" ]; then wait "$reader" || status=2; fi
    rm -f "$run/events"
    printf '%s\n' "$status" >"$run/exit"
    exit "$status"
}
trap finish EXIT
trap 'exit 130' HUP INT TERM
shasum -a 256 "$target/release/l4h-lab-load" >"$run/checksum"
if [ "$1" = websocket ]; then
    "$target/release/l4h-lab-load" websocket "$LAB_STATE/ca.crt" "$rate" "$seconds" >"$run/events" &
else
    "$target/release/l4h-lab-load" steady "$LAB_STATE/ca.crt" "$rate" "$seconds" "$LAB_STATE/voter.json" >"$run/events" &
fi
traffic=$!
# Transfer the same stream to the recorder after the first completed window.
exec 3<"$run/events"
IFS= read -r start <&3
printf '%s\n' "$start" >"$run/load.jsonl"
if [ "$1" = websocket ]; then
    printf '%s\n' "$start" | jq -e --argjson n "$rate" '.event=="ready" and .connections==$n'
else
    IFS= read -r window <&3
    printf '%s\n' "$window" >>"$run/load.jsonl"
    printf '%s\n' "$window" | jq -e --argjson rate "$rate" '
        .event=="window" and .elapsed_seconds==10 and
        (.completed_window.counts | .sent >= $rate*9 and .good == .sent)'
fi
cat <&3 >>"$run/load.jsonl" &
reader=$!
exec 3<&-
date -u +%FT%TZ >"$run/trigger"
case "$1" in
    node)
        primary=$(mongo_primary)
        worker=$(kubectl get pod "${primary%%.*}" -o jsonpath='{.spec.nodeName}')
        jq -e --arg node "$worker" 'any(.items[]; .spec.nodeName==$node)' "$run/before"
        restart_worker "$worker" >"$run/restart"
        ;;
    fault|migration)
        pod=$(jq -er '.items[0].metadata.name | select(startswith("api-"))' "$run/before")
        uid=$(jq -er '.items[0].metadata.uid' "$run/before")
        [ "$(kubectl get pod "$pod" -o jsonpath='{.metadata.uid}')" = "$uid" ]
        kubectl delete pod "$pod" --wait --timeout=60s
        kubectl rollout status deployment/api --timeout=90s
        ;;
    rollout|websocket)
        kubectl rollout restart deployment/api
        kubectl rollout status deployment/api --timeout=120s
        # Deployment availability can precede completion of preStop on the last old pod.
        for name in $(jq -r '.items[].metadata.name' "$run/before"); do
            kubectl wait --for=delete "pod/$name" --timeout=60s
        done
        ;;
    scale)
        kubectl wait --for='jsonpath={.status.conditions[?(@.type=="ScalingActive")].status}=True' hpa/api --timeout=90s
        kubectl get deployment api --watch --request-timeout=120s -o json |
            jq -en 'first(inputs | select(.status.readyReplicas > 3)) | .status.readyReplicas > 3'
        kubectl get hpa api -o json >"$run/expanded"
        jq -e '.status.desiredReplicas > 3 and .status.desiredReplicas <= 10' "$run/expanded"
        ;;
esac
date -u +%FT%TZ >"$run/observed"
metrics=0
kubectl top pods >"$run/during" 2>"$run/during.stderr" || metrics=$?
printf '%s\n' "$metrics" >"$run/during.exit"
if [ "$metrics" -ne 0 ]; then
    cat "$run/during.stderr" >&2
fi
kubectl get pods -o json -l "$selector" >"$run/after"
rc=0
wait "$traffic" || rc=$?
traffic=
reader_status=0
wait "$reader" || reader_status=$?
reader=
[ "$reader_status" -eq 0 ] || exit "$reader_status"
if [ "$1" = scale ]; then
    kubectl wait --for=jsonpath='{.status.readyReplicas}'=3 deployment/api --timeout=300s
    kubectl get hpa api -o json >"$run/recovered"
    jq -e '.status.desiredReplicas == 3' "$run/recovered"
elif [ "$1" = node ]; then
    kubectl wait --for=condition=Ready pod -l "$selector" --timeout=90s
    kubectl get pods -o json -l "$selector" >"$run/recovered"
    jq -e --arg node "$worker" '
        any(.items[]; .spec.nodeName==$node and .status.containerStatuses[0].ready)' "$run/recovered"
    storage_snapshot "$run/after"
    since=$(cat "$run/trigger")
    leader=$(jq -er '.members[] | select(.stateStr=="PRIMARY") | .name | split(".")[0]' "$run/after-mongo")
    kubectl logs "$leader" --since-time="$since" >"$run/election.log"
    kubectl logs deployment/api-router --since-time="$since" >"$run/router.log"
    kubectl logs -n kube-system deployment/traefik --since-time="$since" >"$run/ingress.log"
    jq -es '
        [.[]|select(.event=="window")][-3:] as $last |
        [.[]|select(.event=="vote")]|select(length==1)|
        {windows:[$last[].elapsed_seconds], consistent:.[0].audit.consistent,
         recovered:(.[0].audit.exit==0 and [$last[].elapsed_seconds]==[90,100,110] and
            all($last[]; .completed_window.counts | .sent>=144 and .good==.sent))} |
        select(.recovered)' "$run/load.jsonl" >"$run/recovery.json"
else
    jq -e --slurpfile old "$run/before" --arg mode "$1" '
        [.items[]|select(any(.status.conditions[]; .type=="Ready" and .status=="True"))|.metadata.uid] as $new |
        ($new|length) >= 3 and
        (([$old[0].items[].metadata.uid] - $new)|length) >= (if $mode=="rollout" or $mode=="websocket" then 3 else 1 end)' "$run/after"
    if [ "$1" = migration ]; then
        mongo_command "$mongo_uri" lean4human '{"count":"proofProblems","query":{"labFixture":"catalog-v1","tagKeyAliases":[]}}' >"$run/restored"
        jq -e '.ok==1 and .n==10000' "$run/restored"
    fi
fi
kubectl get events -o json >"$run/timeline"
kubectl top pods >"$run/end"
jq -c 'select(.event != "window")' "$run/load.jsonl"
if [ "$metrics" -ne 0 ] && [ "$rc" -eq 0 ]; then exit 2; fi
exit "$rc"
