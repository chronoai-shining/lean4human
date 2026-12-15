#!/bin/sh
set +x
set -eu
umask 077
export L4H_STATE="${LAB_STATE:?}/identity"
. infra/local/lab/identity/https.sh
case ${1:-check} in
    session) exec sh infra/local/login.sh session ;;
    check) ;;
    *) exit 2 ;;
esac
work=$(mktemp -d "$L4H_STATE/check.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 130' HUP INT TERM

openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj "/CN=Unrelated test CA" -days 1 -keyout "$work/other.key" -out "$work/other.crt" \
    -addext 'basicConstraints=critical,CA:TRUE,pathlen:0'
for host in lean4human.test nyxid.test; do
    if lab_curl --max-time 10 -s --cacert "$work/other.crt" -o /dev/null "https://$host:18443/"; then
        echo 'Unexpected trust in unrelated CA' >&2
        exit 1
    else
        status=$?
        [ "$status" -eq 60 ] || { echo "$host: expected TLS rejection, got curl $status" >&2; exit 1; }
    fi
    openssl s_client -connect 127.0.0.1:18443 -servername "$host" -verify_hostname "$host" \
        -verify_return_error -CAfile "$LAB_STATE/ca.crt" </dev/null >"$work/peer"
    openssl x509 -in "$work/peer" -out "$work/peer.crt"
    cmp "$L4H_STATE/tls.crt" "$work/peer.crt"
done
openssl x509 -in "$L4H_STATE/tls.crt" -noout -serial -dates
lab_curl --max-time 10 -fsS "$site/zh/" -o "$work/home"
lab_curl --max-time 10 -fsS "$site/api/app" -o "$work/app"
jq -e --slurpfile config app.config.json 'contains($config[0])' "$work/app"
sh infra/local/login.sh lab
