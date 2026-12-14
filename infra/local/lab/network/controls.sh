#!/bin/sh
control_proxy() {
    kubectl exec "${pod:?missing network probe}" -c client -- curl -q --noproxy '*' -fsS --max-time 4 \
        -H 'Content-Type: application/json' -X POST -d "$2" "http://127.0.0.1:8474/$1"
}

reset_proxy() {
    control_proxy reset '{}' || return
    remaining=$(kubectl exec "$pod" -c client -- curl -q --noproxy '*' -fsS --max-time 4 \
        http://127.0.0.1:8474/proxies/catalog/toxics) || return
    [ "$remaining" = '[]' ]
}

inject() {
    case "$1" in
        delay|combined)
            control_proxy proxies/catalog/toxics \
                '{"name":"delay","type":"latency","stream":"downstream","attributes":{"latency":300,"jitter":0}}' ;;
        reset)
            control_proxy proxies/catalog/toxics \
                '{"name":"cut","type":"reset_peer","stream":"downstream","attributes":{"timeout":0}}' ;;
        *) return 2 ;;
    esac
}

dispose_probe() {
    case "$pod" in lab-net-?*) ;; *) return 2 ;; esac
    actual=$(kubectl get pod "$pod" -o jsonpath='{.metadata.uid}') || return
    [ -n "$uid" ] && [ "$actual" = "$uid" ] || return 2
    kubectl delete pod "$pod" --wait --timeout=30s
}

probe() {
    kubectl exec -i "$pod" -c client -- sh -s -- "$1" <infra/local/lab/network/request.sh
}

verify_response() {
    case "$1" in
        reset) [ "$2" = 56 ] || [ "$2" = 52 ] || return 1
               [ "$3" = 000 ] && [ "$4" = empty ] ;;
        baseline|recovered|pressure|delay|combined)
            [ "$2" = 0 ] && [ "$3" = 200 ] && [ "$4" = L4H-20261207-120000-ABCD-Arithmetic ] || return 1
            case "$1" in
                delay|combined) [ "$5" -ge 300 ] ;;
                *) [ "$5" -lt 1000 ] ;;
            esac ;;
        *) return 2 ;;
    esac
}

verify_probe() {
    jq -ser --arg phase "$1" '
        [ .[] | select(.type=="http") ] as $http |
        [ .[] | select(.type=="cpu") ] as $cpu |
        select(($http|map(.sample)) == [1,2,3] and ($cpu|length)==1) |
        select(if $phase=="pressure" or $phase=="combined"
               then $cpu[0].after > $cpu[0].before else true end) |
        $http[] | [.curl,.status,
            (if .body==null then "empty" else .body.problems[0].problemId end),
            (.seconds*1000|floor)] | @tsv' "$2" >"$2.tsv" || return
    while read -r code http problem ms; do
        verify_response "$1" "$code" "$http" "$problem" "$ms" || return
    done <"$2.tsv"
}
