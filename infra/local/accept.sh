#!/bin/sh
set -eu
: "${COMPOSE_FILE:?run through the local cluster task}" "${COMPOSE_PROJECT_NAME:?missing project}"

compose() {
    if command -v docker-compose >/dev/null 2>&1; then
        docker-compose "$@"
    else
        docker compose "$@"
    fi
}

restore_b() {
    restore=0
    compose up -d --no-deps --no-recreate --wait --wait-timeout 60 api-b
}

cleanup() {
    status=$?
    trap - EXIT HUP INT TERM
    if [ "$restore" = 1 ]; then restore_b || status=1; fi
    if [ "$status" = 0 ]; then
        rm -r "$work"
    else
        printf 'Local acceptance failed. Responses and timings retained in %s\n' "$work" >&2
    fi
    exit "$status"
}

restore=0
work=$(mktemp -d)
trap cleanup EXIT
trap 'exit 130' HUP INT TERM
origin=http://127.0.0.1:5173

read_replica() {
    compose exec -T "$1" curl --noproxy '*' -fsS --max-time 5 "http://127.0.0.1:$2/api/app" >"$work/$1"
    cmp "$work/reference" "$work/$1"
}

check_proxy() {
    for request in 1 2 3; do
        curl --noproxy '*' -fsS --max-time 5 "$origin/api/app" >"$work/proxy-$request"
        cmp "$work/reference" "$work/proxy-$request"
    done
    compose exec -T web node --test cluster.test.ts
}

curl --noproxy '*' -fsS --max-time 5 "$origin/api/app" >"$work/reference"
jq -e --slurpfile config app.config.json 'contains($config[0])' "$work/reference" >/dev/null
read_replica api-a 3001
read_replica api-b 3002
read_replica api-c 3003
check_proxy

# URL fragments give each transfer its own output file without changing the HTTP path.
curl --noproxy '*' -fsS --fail-early --max-time 5 --parallel --parallel-max 12 --parallel-immediate \
    -o "$work/body-#1" -w '%{json}\n' "$origin/api/app#[1-120]" >"$work/times"
jq -se --slurpfile expected "$work/reference" \
    'length == 120 and all(.[]; . == $expected[0])' "$work"/body-* >/dev/null
jq -se '{requests:length, success:map(select(.http_code == 200)) | length,
    concurrency:12, p95_ms:(map(.time_total) | sort | .[113] * 1000)}
    | ., (.requests == 120 and .success == 120 and .p95_ms < 1000)' "$work/times"

restore=1
compose stop api-b
if compose exec -T api-a curl --noproxy '*' -sS --max-time 5 http://127.0.0.1:3002/api/app; then
    echo "api-b still accepts connections" >&2
    exit 1
else
    # Only a failed connection proves the listener disappeared. A timeout is inconclusive.
    [ "$?" = 7 ]
fi
read_replica api-a 3001
read_replica api-c 3003
check_proxy
restore_b
read_replica api-b 3002
check_proxy
echo 'HTTP responses and WebSocket upgrades verified before, during and after api-b shutdown.'
