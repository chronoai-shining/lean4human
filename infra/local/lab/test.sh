#!/bin/sh
set -eu
. infra/local/lab/images.sh
actual=1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef
check_digest "sha256:$actual"
for invalid in "" "sha256:" "$actual" "sha256:${actual}0" "sha256:${actual%?}" "sha256:z${actual%?}"; do
    if check_digest "$invalid"; then exit 1; fi
done
git() {
    case "$*" in
        "diff --quiet old new -- .dockerignore api/Dockerfile api/Cargo.toml api/Cargo.lock api/config/app.toml api/src app.config.json locales.json web docs")
            return "$status" ;;
        *) return 99 ;;
    esac
}
for status in 0 1 128; do
    code=0
    same_sources old new || code=$?
    [ "$code" = "$status" ]
done
printf 'Image input checks passed.\n'
. infra/local/lab/node.sh
DOCKER_HOST=unix://$HOME/.colima/l4h-lab/docker.sock
node=k3d-l4h-lab-agent-0
label=l4h-lab
restarted=no
kubectl() {
    case "$*" in
        "get node $node -o jsonpath={.metadata.labels.lab-role}") printf worker ;;
        "wait --for=condition=Ready node/$node --timeout=90s") return 0 ;;
        *) return 99 ;;
    esac
}
docker() {
    case "$*" in
        "inspect -f {{.Id}} {{.State.Running}} {{index .Config.Labels \"k3d.cluster\"}} {{index .Config.Labels \"k3d.role\"}} $node")
            printf '%s true %s agent' "$actual" "$label" ;;
        "inspect -f {{.State.StartedAt}} $actual") printf '%s' "$restarted" ;;
        "restart --timeout 10 $actual") restarted=yes; return "$status" ;;
        *) return 99 ;;
    esac
}
if restart_worker k3d-l4h-lab-server-0; then exit 1; fi
label=other
if restart_worker "$node"; then exit 1; fi
[ "$restarted" = no ]
label=l4h-lab
status=124
code=0
restart_worker "$node" >/dev/null || code=$?
[ "$code" = 124 ]
restarted=no
status=0
restart_worker "$node" >/dev/null
[ "$restarted" = yes ]
printf 'Worker ownership checks passed.\n'
