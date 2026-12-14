#!/bin/sh
set -eu
umask 077
common=$(git rev-parse --path-format=absolute --git-common-dir)
case ${1:-up} in
    lab-selftest)
        sh infra/local/lab/test.sh
        sh infra/local/lab/identity/test.sh
        sh infra/local/lab/network/test.sh
        exec sh infra/local/lab/storage/test.sh ;;
    lab-*)
        mkdir -p "$common/lean4human/reliability"
        exec lockf -t 0 "$common/lean4human/reliability/run.lock" sh infra/local/lab/lab.sh "${1#lab-}" ;;
esac
export L4H_STATE="$common/lean4human/dev-cluster/docker"
export COMPOSE_FILE="$PWD/infra/local/compose.yaml" COMPOSE_PROJECT_NAME=lean4human-local
mkdir -p "$L4H_STATE/keys"
if [ -f "$L4H_STATE/context" ]; then
    DOCKER_CONTEXT=$(cat "$L4H_STATE/context")
    export DOCKER_CONTEXT
fi
compose() {
    if command -v docker-compose >/dev/null 2>&1; then
        docker-compose "$@"
    else
        docker compose "$@"
    fi
}

case ${1:-up} in
    down) compose down; exit ;;
    up|check) ;;
    *) echo 'Expected up, check or down' >&2; exit 2 ;;
esac

# The dependency volume needs a mount point inside the read-only web checkout.
mkdir -p web/node_modules
if [ ! -s "$L4H_STATE/nyxid.env" ]; then
    key=$(openssl rand -hex 32)
    printf 'ENCRYPTION_KEY=%s\n' "$key" >"$L4H_STATE/nyxid.env"
fi
[ -f "$L4H_STATE/api.env" ] || touch "$L4H_STATE/api.env"
if command -v docker-buildx >/dev/null 2>&1; then
    docker-buildx build --load -f infra/local/api.Dockerfile -t lean4human-local-api:dev .
else
    docker buildx build --load -f infra/local/api.Dockerfile -t lean4human-local-api:dev .
fi
compose up -d --wait --wait-timeout 150 nyxid-web redis
if [ ! -s "$L4H_STATE/api.env" ]; then
    sh infra/local/setup.sh
fi
compose up -d --wait --wait-timeout 180 web
echo "Lean4Human http://localhost:5173/zh/   NyxID http://localhost:3000"
if [ "${1:-up}" = check ]; then
    sh infra/local/login.sh
    sh infra/local/accept.sh
fi
