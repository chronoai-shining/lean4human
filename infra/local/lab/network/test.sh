#!/bin/sh
set -eu
. infra/local/lab/network/controls.sh

kubectl() {
    case "$*" in
        'get pod lab-net-a -o jsonpath={.metadata.uid}') printf '%s' "$mock_uid" ;;
        'delete pod lab-net-a --wait --timeout=30s') deleted=1 ;;
        'exec lab-net-a -c client -- curl -q --noproxy * -fsS --max-time 4 -H Content-Type: application/json -X POST -d {} http://127.0.0.1:8474/reset')
            return "$rc" ;;
        'exec lab-net-a -c client -- curl -q --noproxy * -fsS --max-time 4 http://127.0.0.1:8474/proxies/catalog/toxics')
            printf '%s' "$remaining" ;;
        'exec lab-net-a -c client -- curl -q --noproxy * -fsS --max-time 4 -H Content-Type: application/json -X POST -d '*)
            [ "${19}" = 'http://127.0.0.1:8474/proxies/catalog/toxics' ] || return 91
            case "${18}" in
                *'"type":"latency"'*'"latency":300'*) effect=delay ;;
                *'"type":"reset_peer"'*'"timeout":0'*) effect=reset ;;
                *) return 92 ;;
            esac ;;
        'exec -i lab-net-a -c client -- sh -s -- pressure')
            read -r first
            [ "$first" = '#!/bin/sh' ] || return 90
            printf 'mocked\n' ;;
        *) printf 'Unexpected kubectl invocation %s\n' "$*" >&2; return 99 ;;
    esac
}

pod=lab-net-a
uid=expected
mock_uid=changed
deleted=0
if dispose_probe; then exit 1; fi
[ "$deleted" = 0 ]
mock_uid=expected
dispose_probe
[ "$deleted" = 1 ]
for phase in delay combined; do
    inject "$phase"
    [ "$effect" = delay ]
done
inject reset
[ "$effect" = reset ]
if inject unknown; then exit 1; fi
[ "$(probe pressure)" = mocked ]
rc=0
remaining='[]'
reset_proxy
remaining='[{"name":"delay"}]'
if reset_proxy; then exit 1; fi
rc=28
code=0
reset_proxy || code=$?
[ "$code" = 28 ]
id=L4H-20261207-120000-ABCD-Arithmetic
verify_response baseline 0 200 "$id" 10
verify_response combined 0 200 "$id" 300
verify_response reset 56 000 empty 5
if verify_response delay 0 200 "$id" 299; then exit 1; fi
if verify_response recovered 0 200 "$id" 1000; then exit 1; fi
if verify_response reset 28 000 empty 5000; then exit 1; fi
if verify_response baseline 0 200 unknown 10; then exit 1; fi
printf 'Network scenario mock checks passed.\n'
