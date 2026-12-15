#!/bin/sh
set -eu
umask 077
: "${LAB_STATE:?use the lab entrypoint}" "${KUBECONFIG:?missing lab context}"
. infra/local/lab/network/controls.sh

mkdir -p "$LAB_STATE/results"
run=$(mktemp -d "$LAB_STATE/results/$1.XXXXXX")
printf 'Network evidence %s\n' "$run"
. infra/local/lab/images.sh
record_images "$run"
pod=
uid=
# shellcheck disable=SC2329
finish() {
    status=$?
    trap - EXIT HUP INT TERM
    if [ -n "$pod" ]; then
        if [ "$status" -ne 0 ]; then
            kubectl get pod "$pod" -o json >"$run/failure" || :
            kubectl logs "$pod" --all-containers --tail=30 >"$run/failure.log" || :
        fi
        dispose_probe || status=2
    fi
    printf '%s\n' "$status" >"$run/exit"
    exit "$status"
}
trap finish EXIT
trap 'exit 130' HUP INT TERM

sample() {
    date -u +%FT%TZ >"$run/$2.start"
    probe "$1" >"$run/$2.jsonl" 2>"$run/$2.stderr"
    verify_probe "$1" "$run/$2.jsonl"
}

if [ "$1" = overload ]; then
    . infra/local/lab/network/overload.sh
    overload
    exit 0
fi
kubectl create -f infra/local/lab/network/probe.yaml -o json >"$run/pod.json"
uid=$(jq -er .metadata.uid "$run/pod.json")
pod=$(jq -er '.metadata.name | select(startswith("lab-net-"))' "$run/pod.json")
kubectl wait --for=condition=Ready "pod/$pod" --timeout=100s
control_proxy proxies '{"name":"catalog","listen":"127.0.0.1:8888","upstream":"api:8080","enabled":true}' >"$run/catalog"
sample baseline baseline
for fault in delay reset pressure combined; do
    if [ "$fault" != pressure ]; then
        inject "$fault" >"$run/$fault.inject"
    fi
    sample "$fault" "$fault"
    if [ "$fault" != pressure ]; then
        reset_proxy >"$run/$fault.reset"
    fi
    sample recovered "$fault-recovered"
done
