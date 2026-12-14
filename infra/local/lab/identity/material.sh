#!/bin/sh

identity_file() {
    if [ -L "$1" ]; then
        printf invalid
    elif [ ! -e "$1" ]; then
        printf missing
    elif [ -f "$1" ] && [ -s "$1" ] && [ -r "$1" ]; then
        printf present
    else
        printf invalid
    fi
}

# Compare Kubernetes' own encodings, keeping the values off argv and logs.
same_material() {
    object=$1
    shift
    live=$(kubectl get "$object" -o 'jsonpath={.data}') || return
    expected=$(kubectl create "$@" --dry-run=client -o 'jsonpath={.data}') || return
    if [ -z "$expected" ] || [ "$expected" = '{}' ] || [ "$live" != "$expected" ]; then
        printf 'Local material differs from %s. Restore the original files before continuing.\n' "$object" >&2
        return 2
    fi
}

identity_bootstrap() {
    : "${ca:?}" "${key:?}" "${mongo_uri:?}" "${L4H_STATE:?}"
    inventory=$(kubectl get configmap/lab-root secret/lab-tls secret/nyxid-config secret/lab-oauth \
        pvc/nyxid-signing deployment/nyxid --ignore-not-found -o name) || return
    bootstrap=no
    required=present
    if [ -z "$inventory" ]; then
        bootstrap=yes
        required=missing
    fi
    for material in "$ca" "$key" "$L4H_STATE/tls.crt" "$L4H_STATE/encryption" "$L4H_STATE/api.env" \
        "$L4H_STATE/keys/account.json" "$L4H_STATE/keys/second.json"; do
        if [ "$(identity_file "$material")" != "$required" ]; then
            printf 'Expected %s to be %s. Preserve and reconcile the original identity state.\n' \
                "$material" "$required" >&2
            return 2
        fi
    done
    if [ "$bootstrap" = yes ]; then
        collections=$(mongo_command "$mongo_uri" nyxid '{"listCollections":1,"nameOnly":true}') || return
        if ! printf '%s\n' "$collections" | jq -e '.ok == 1 and .cursor.id == 0 and .cursor.firstBatch == []' >/dev/null; then
            echo 'Cannot prove NyxID database is empty. Preserve existing data and recover its original keys.' >&2
            return 2
        fi
        return 0
    fi
    kubectl get pvc/nyxid-signing -o name >/dev/null || return
    current_tls=$(kubectl get secret/lab-tls -o 'jsonpath={.metadata.resourceVersion}{" "}{.data.tls\.crt}') || return
    tls_version=${current_tls%% *}
    local_tls=$(openssl base64 -A -in "$L4H_STATE/tls.crt") || return
    if [ -z "$tls_version" ] || [ -z "$local_tls" ] || [ "$current_tls" != "$tls_version $local_tls" ]; then
        echo 'The current certificate differs from the lab record. Verify the TLS secret before rotating.' >&2
        return 2
    fi
    same_material configmap/lab-root configmap lab-root --from-file="ca.crt=$ca" || return
    same_material secret/nyxid-config secret generic nyxid-config --from-file="ENCRYPTION_KEY=$L4H_STATE/encryption" || return
    same_material secret/lab-oauth secret generic lab-oauth --from-env-file="$L4H_STATE/api.env"
}
