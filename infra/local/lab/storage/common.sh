#!/bin/sh
# The lab entrypoint validates cluster, namespace and ownership before sourcing.
: "${KUBECONFIG:?run through mise run app-dev}" "${LAB_STATE:?missing lab state}"
members=mongo-0.mongo:27017,mongo-1.mongo:27017,mongo-2.mongo:27017
mongo_uri="mongodb://$members/?replicaSet=lab&serverSelectionTimeoutMS=60000"

mongo_command() {
    kubectl exec "${4:-mongo-0}" -- mongosh --quiet --norc --json=relaxed "$1" --eval "db.getSiblingDB('$2').runCommand($3)"
}

mongo_primary() {
    hello=$(mongo_command "$mongo_uri" admin '{"hello":1}')
    printf '%s\n' "$hello" | jq -er '
        select(.setName == "lab" and .isWritablePrimary and (.hosts|length) == 3)
        | .me | select(test("^mongo-[012][.]mongo:27017$"))'
}

redis_writer() {
    address=$(kubectl exec redis-0 -c redis -- redis-cli -e --raw -p 26379 SENTINEL GET-MASTER-ADDR-BY-NAME lab) || return
    case "$address" in
        redis-[012].redis-nodes.l4h-lab.svc.cluster.local'
6379') printf '%s\n' "${address%%.*}" ;;
        *) printf 'Unexpected Sentinel reply\n' >&2; return 1 ;;
    esac
}

redis_cmd() {
    kubectl exec redis-0 -c redis -- redis-cli -e --raw -h "$@"
}

confirm_claim() {
    receipt=$(printf 'SET %s original NX EX 300\nWAITAOF 1 1 2000\n' "$1" |
        kubectl exec -i redis-0 -c redis -- redis-cli -e --raw -h redis) || return
    printf '%s\n' "$receipt"
    [ "$receipt" = "$(printf 'OK\n1\n1')" ] || [ "$receipt" = "$(printf 'OK\n1\n2')" ]
}

reject_replay() {
    duplicate=$(redis_cmd redis SET "$1" duplicate NX EX 300) || return
    value=$(redis_cmd redis GET "$1") || return
    printf 'SET NX reply=%s, stored=%s\n' "$duplicate" "$value"
    [ -z "$duplicate" ] && [ "$value" = original ]
}
