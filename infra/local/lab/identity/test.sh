#!/bin/sh
set -eu
. infra/local/lab/identity/material.sh
ca=/mock/ca.crt
key=/mock/identity/ca.key
L4H_STATE=/mock/identity
mongo_uri=mock
identity_file() {
    if [ "$1" = "$missing" ]; then printf 'missing'; else printf '%s' "$files"; fi
}
kubectl() {
    case "$*" in
        'get configmap/lab-root secret/lab-tls secret/nyxid-config secret/lab-oauth pvc/nyxid-signing deployment/nyxid --ignore-not-found -o name')
            printf '%s' "$inventory"
            return "$status" ;;
        'get pvc/nyxid-signing -o name') return 0 ;;
        'get secret/lab-tls -o jsonpath={.metadata.resourceVersion}{" "}{.data.tls\.crt}') printf '10 %s' "$cert" ;;
        'get configmap/lab-root -o jsonpath={.data}') printf '%s' "$root" ;;
        'get secret/nyxid-config -o jsonpath={.data}') printf '%s' "$encryption" ;;
        'get secret/lab-oauth -o jsonpath={.data}') printf '%s' "$oauth" ;;
        'create configmap lab-root --from-file=ca.crt=/mock/ca.crt --dry-run=client -o jsonpath={.data}') printf 'root' ;;
        'create secret generic nyxid-config --from-file=ENCRYPTION_KEY=/mock/identity/encryption --dry-run=client -o jsonpath={.data}') printf 'encryption' ;;
        'create secret generic lab-oauth --from-env-file=/mock/identity/api.env --dry-run=client -o jsonpath={.data}') printf 'oauth' ;;
        *) printf 'Unexpected kubectl arguments\n' >&2; return 99 ;;
    esac
}
openssl() {
    [ "$*" = 'base64 -A -in /mock/identity/tls.crt' ] || return 99
    printf 'leaf'
}
mongo_command() {
    [ "$*" = 'mock nyxid {"listCollections":1,"nameOnly":true}' ] || return 99
    printf '%s\n' "$database"
    return "$mongo_status"
}
jq() {
    [ "$*" = '-e .ok == 1 and .cursor.id == 0 and .cursor.firstBatch == []' ] || return 99
    read -r data
    [ "$data" = empty ]
}
expect_status() {
    rc=0
    identity_bootstrap >/dev/null 2>&1 || rc=$?
    [ "$rc" -eq "$1" ] || { echo "Expected $1, got $rc" >&2; exit 1; }
}
status=0
mongo_status=0
database=empty
inventory=
files=missing
missing=
root=root
cert=leaf
encryption=encryption
oauth=oauth
expect_status 0
[ "$bootstrap" = yes ]
database=occupied
expect_status 2
mongo_status=124
expect_status 124
files=present
expect_status 2
inventory=existing
expect_status 0
[ "$bootstrap" = no ]
[ "$tls_version" = 10 ]
for missing in "$ca" "$key" "$L4H_STATE/tls.crt" "$L4H_STATE/encryption" "$L4H_STATE/api.env" \
    "$L4H_STATE/keys/account.json" "$L4H_STATE/keys/second.json"; do
    expect_status 2
done
missing=
cert=other
expect_status 2
cert=leaf
root=changed
expect_status 2
root=root
encryption=changed
expect_status 2
encryption=encryption
oauth=changed
expect_status 2
status=124
expect_status 124
printf 'Lab identity material checks passed.\n'
