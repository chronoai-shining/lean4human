#!/bin/sh
set -eu
KUBECONFIG=mock
LAB_STATE=mock
. infra/local/lab/storage/common.sh

kubectl() {
    case "$*" in
        "exec redis-0 -c redis -- redis-cli -e --raw -p 26379 SENTINEL GET-MASTER-ADDR-BY-NAME lab")
            printf '%s\n%s\n' "$host" "$port" ;;
        "exec -i redis-0 -c redis -- redis-cli -e --raw -h redis")
            read -r claim
            read -r wait_for_aof
            [ "$claim" = 'SET lab:claim:abcd original NX EX 300' ] || return 90
            [ "$wait_for_aof" = 'WAITAOF 1 1 2000' ] || return 91
            printf 'OK\n%s\n%s\n' "$primary" "$followers" ;;
        "exec redis-0 -c redis -- redis-cli -e --raw -h redis SET lab:claim:abcd duplicate NX EX 300")
            printf '%s\n' "$duplicate_reply" ;;
        "exec redis-0 -c redis -- redis-cli -e --raw -h redis GET lab:claim:abcd")
            printf '%s\n' "$stored" ;;
        *) printf 'unexpected argv: %s\n' "$*" >&2; return 99 ;;
    esac
    return "$status"
}

status=0
port=6379
host=redis-2.redis-nodes.l4h-lab.svc.cluster.local
[ "$(redis_writer)" = redis-2 ]
host=redis-3.redis-nodes.l4h-lab.svc.cluster.local
if redis_writer 2>/dev/null; then exit 1; fi
host=redis-0.redis-nodes.l4h-lab.svc.cluster.local
port=26379
if redis_writer 2>/dev/null; then exit 1; fi
port=6379
primary=1
followers=2
confirm_claim lab:claim:abcd >/dev/null
primary=0
if confirm_claim lab:claim:abcd >/dev/null; then exit 1; fi
primary=1
followers=1
confirm_claim lab:claim:abcd >/dev/null
followers=0
if confirm_claim lab:claim:abcd >/dev/null; then exit 1; fi
followers=2
duplicate_reply=
stored=original
reject_replay lab:claim:abcd >/dev/null
stored=duplicate
if reject_replay lab:claim:abcd >/dev/null; then exit 1; fi
stored=original
duplicate_reply=OK
if reject_replay lab:claim:abcd >/dev/null; then exit 1; fi
duplicate_reply=
status=124
for operation in redis_writer confirm_claim reject_replay; do
    code=0
    "$operation" lab:claim:abcd >/dev/null || code=$?
    [ "$code" -eq 124 ]
done
printf 'Storage command boundary checks passed.\n'
