#!/bin/sh
# Keep the source list identical for the build context and later evidence.
image_sources() {
    "$@" .dockerignore api/Dockerfile api/Cargo.toml api/Cargo.lock api/config/app.toml api/src app.config.json locales.json web docs
}

same_sources() {
    image_sources git diff --quiet "$1" "$2" --
}

check_digest() {
    case "$1" in
        sha256:*) hex=${1#sha256:} ;;
        *) return 1 ;;
    esac
    case "$hex" in *[!a-f0-9]*) return 1 ;; esac
    [ "${#hex}" -eq 64 ]
}

image_names() {
    LAB_API_IMAGE=$(jq -er '.api.tag' "$LAB_STATE/images.json")
    LAB_WEB_IMAGE=$(jq -er '.web.tag' "$LAB_STATE/images.json")
    export LAB_API_IMAGE LAB_WEB_IMAGE
}

build_images() (
    : "${profile:?lab profile required}"
    work=$(mktemp -d "$LAB_STATE/build.XXXXXX")
    trap 'rm -rf "$work"' EXIT
    trap 'exit 130' INT TERM HUP
    rev=$(git rev-parse HEAD)
    image_sources git archive --format=tar --output="$work/input.tar" "$rev" --
    if command -v docker-buildx >/dev/null 2>&1; then
        set -- docker-buildx build --load
    else
        set -- docker buildx build --load
    fi
    "$@" -f api/Dockerfile --build-arg LAB_CA=1 --iidfile "$work/api.id" - <"$work/input.tar"
    "$@" -f web/Dockerfile --iidfile "$work/web.id" - <"$work/input.tar"
    for name in api web; do
        id=$(cat "$work/$name.id")
        check_digest "$id"
        tag="l4h-lab-$name:${id#sha256:}"
        docker tag "$id" "$tag"
        docker image save -o "$work/$name.tar" "$tag"
        tar -xOf "$work/$name.tar" manifest.json >"$work/manifest.json"
        config=$(jq -er 'select(length==1) | .[0].Config |
            capture("^blobs/sha256/(?<digest>[a-f0-9]{64})$").digest' "$work/manifest.json")
        check_digest "sha256:$config"
        jq -n --arg tag "$tag" --arg config "sha256:$config" '{tag:$tag,config:$config}' >"$work/$name.json"
    done
    jq -n --arg rev "$rev" --slurpfile api "$work/api.json" --slurpfile web "$work/web.json" \
        '{rev:$rev,api:$api[0],web:$web[0]}' >"$work/images.json"
    k3d image import -c "$profile" "$(jq -er '.api.tag' "$work/images.json")" "$(jq -er '.web.tag' "$work/images.json")"
    mv "$work/images.json" "$LAB_STATE/images.json"
)

record_images() {
    git rev-parse HEAD >"$1/revision"
    git status --porcelain >"$1/worktree"
    cp "$LAB_STATE/images.json" "$1/images.json"
    built=$(jq -er '.rev | select(test("^[a-f0-9]{40}$"))' "$1/images.json")
    same_sources "$built" "$(cat "$1/revision")" || {
        printf 'Image inputs changed or unavailable. Build and deploy this candidate first.\n' >&2
        exit 2
    }
    kubectl get deploy api web -o json >"$1/deployments"
    kubectl get pods -l 'app.kubernetes.io/name in (api,web)' -o json >"$1/pods"
    jq -e --slurpfile builds "$1/images.json" --slurpfile pods "$1/pods" '
        def matches($name):
            $builds[0][$name] as $image |
            [.items[] | select(.metadata.name==$name)] as $d |
            [$pods[0].items[] | select(.metadata.labels["app.kubernetes.io/name"]==$name)] as $p |
            ($d|length)==1 and $d[0].spec.template.spec.containers[0].image==$image.tag and
            ($p|length)>=(if $name=="api" then 3 else 2 end) and
            all($p[]; .metadata.deletionTimestamp==null and .spec.containers[0].image==$image.tag and
                .status.containerStatuses[0].ready==true and .status.containerStatuses[0].imageID==$image.config);
        matches("api") and matches("web")' "$1/deployments"
    kubectl get hpa -o json >"$1/controllers"
    kubectl top nodes >"$1/nodes"
    date -u +%FT%TZ >"$1/started"
}
