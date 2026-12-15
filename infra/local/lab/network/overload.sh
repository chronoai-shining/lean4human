#!/bin/sh
# Called by network/check.sh after it installs the bounded probe cleanup trap.
overload() {
    : "${run:?}"
    . infra/local/lab/storage/common.sh
    primary=$(mongo_primary)
    kubectl create --dry-run=client -f infra/local/lab/network/probe.yaml -o json >"$run/template"
    jq --slurpfile deployments "$run/deployments" --arg primary "$primary" '
        ($deployments[0].items[] | select(.metadata.name=="api").spec.template.spec) as $api |
        .spec as $probe |
        .metadata.labels["app.kubernetes.io/name"]="lab-overload" |
        .spec.securityContext.fsGroup=10001 |
        .spec.hostAliases=$api.hostAliases |
        .spec.volumes=($api.volumes + [{name:"samples",emptyDir:{sizeLimit:"8Mi"}}]) |
        .spec.initContainers=[
            ($probe.containers[0] + {restartPolicy:"Always"}),
            ($probe.containers[1] | del(.readinessProbe) | .name="wire" |
                .command=["curl","-q","--noproxy","*","-fsS","--retry-connrefused","--retry","2","--max-time","5","-H","Content-Type: application/json",
                    "-d",({name:"storage",listen:"127.0.0.1:27018",upstream:$primary,enabled:true}|tojson),
                    "http://127.0.0.1:8474/proxies"])
        ] |
        .spec.containers=[
            ($probe.containers[1] | .volumeMounts=[{name:"samples",mountPath:"/samples"}]),
            ($api.containers[0] | del(.lifecycle) | .securityContext.runAsUser=65532 |
                (.env[] | select(.name=="MONGODB_URI")).value="mongodb://127.0.0.1:27018/lean4human?directConnection=true&heartbeatFrequencyMS=60000&connectTimeoutMS=45000")
        ]' "$run/template" >"$run/isolated"
    kubectl create -f "$run/isolated" -o json >"$run/pod.json"
    uid=$(jq -er .metadata.uid "$run/pod.json")
    pod=$(jq -er '.metadata.name | select(startswith("lab-net-"))' "$run/pod.json")
    kubectl wait --for=condition=Ready "pod/$pod" --timeout=120s
    kubectl get pod "$pod" -o json >"$run/ready"
    jq -e --slurpfile images "$run/images.json" --arg uid "$uid" '
        .metadata.uid==$uid and any(.status.containerStatuses[]; .name=="api" and .imageID==$images[0].api.config)' "$run/ready"
    burst baseline
    burst rate
    control_proxy proxies/storage/toxics \
        '{"name":"stall","type":"latency","stream":"downstream","attributes":{"latency":24000,"jitter":0}}' >"$run/inject"
    burst busy
    control_proxy reset '{}' >"$run/reset"
    kubectl wait --for=condition=Ready "pod/$pod" --timeout=60s
    burst recovered
    jq -es 'length==192 and any(.[]; .code==429) and
        all(.[]; (.code==200 and .data.problems[0].problemId=="L4H-20261207-120000-ABCD-Arithmetic")
            or (.code==429 and .retry=="1" and .data.error=="origin_rate_limited"))' "$run/rate.jsonl"
    jq -es 'length==48 and any(.[]; .code==503) and any(.[]; .code==504) and
        all(.[]; (.code==503 and .data.error=="origin_busy")
            or (.code==504 and .data.error=="origin_timeout" and .seconds>=19.9))' "$run/busy.jsonl"
}

burst() {
    date -u +%FT%TZ >"$run/$1.start"
    kubectl exec -i "$pod" -c client -- sh -s -- "$1" <infra/local/lab/network/burst.sh >"$run/$1.jsonl" 2>"$run/$1.stderr"
    case "$1" in
        baseline|recovered)
            jq -e '.problems[0].problemId=="L4H-20261207-120000-ABCD-Arithmetic"' "$run/$1.jsonl" ;;
    esac
}
