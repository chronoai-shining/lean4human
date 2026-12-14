#!/bin/sh
# A Docker restart completes in the daemon even if the caller is interrupted.
restart_worker() {
    case "$1" in k3d-l4h-lab-agent-[012]) ;; *) return 2 ;; esac
    [ "$DOCKER_HOST" = "unix://$HOME/.colima/l4h-lab/docker.sock" ] || return 2
    [ "$(kubectl get node "$1" -o jsonpath='{.metadata.labels.lab-role}')" = worker ] || return 2
    identity=$(docker inspect -f '{{.Id}} {{.State.Running}} {{index .Config.Labels "k3d.cluster"}} {{index .Config.Labels "k3d.role"}}' "$1") || return
    node_id=${identity%% *}
    [ "${#node_id}" -eq 64 ] && [ "$identity" = "$node_id true l4h-lab agent" ] || return 2
    boot=$(docker inspect -f '{{.State.StartedAt}}' "$node_id") || return
    printf '%s %s %s\n' "$1" "$node_id" "$boot"
    docker restart --time 10 "$node_id" || return
    now=$(docker inspect -f '{{.State.StartedAt}}' "$node_id") || return
    [ -n "$now" ] && [ "$boot" != "$now" ] || return 2
    printf 'Restarted %s\n' "$now"
    kubectl wait --for=condition=Ready "node/$1" --timeout=90s
}
