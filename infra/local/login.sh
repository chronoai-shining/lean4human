#!/bin/sh
# Exercise the local cluster's real OAuth endpoints with two isolated cookie jars.
set +x
set -eu
umask 077
state=${L4H_STATE:?missing project-local NyxID state}
work=$(mktemp -d "$state/login.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP

nyx=http://localhost:13921
site=http://localhost:5173
consent_origin=http://localhost:3000
first=http://localhost:3001/api/auth/nyxid
second=http://localhost:3002/api/auth/nyxid
third=http://localhost:3003/api/auth/nyxid

request() {
    curl -q --noproxy '*' --globoff --fail --silent --show-error --max-time 15 "$@"
}

case ${1:-compose} in
    compose) ;;
    lab|session)
        . infra/local/lab/identity/https.sh
        first=$site/api/auth/nyxid
        second=$first
        third=$first
        request() { lab_curl --fail --silent --show-error --max-time 15 "$@"; }
        ;;
    *) exit 2 ;;
esac

check_session() {
    request -b "$work/$1.cookies" -o "$work/session" "$third/session"
    jq -e --slurpfile login "$work/$1.json" '
        .enabled and .user.subject == $login[0].user_id and (.user.subject | length > 0)
    ' "$work/session" >/dev/null || { echo "Unexpected session for $1 on API C" >&2; exit 1; }
}

sign_in() {
    echo "Checking local NyxID for $1"
    request -H 'Content-Type: application/json' --data-binary "@$state/keys/$1.json" \
        -o "$work/$1.json" "$nyx/api/v1/auth/login"
    jq -er '.access_token | select(length > 0) | "Authorization: Bearer " + .' \
        "$work/$1.json" > "$work/header"

    # Tokens and callback codes stay out of command arguments and logs.
    request -c "$work/$1.cookies" -o /dev/null -w '%{redirect_url}' \
        "$first/authorize" > "$work/redirect"
    jq -Rser --arg prefix "$nyx/oauth/authorize?" \
        'select(startswith($prefix)) | "url = " + @json' "$work/redirect" > "$work/url"
    request -H "@$work/header" -K "$work/url" -o "$work/body" \
        -w '%{redirect_url}' > "$work/consent"
    if jq -Rse --arg prefix "$site/api/auth/nyxid/callback?" 'startswith($prefix)' "$work/consent" >/dev/null; then
        mv "$work/consent" "$work/body"
    elif [ -s "$work/consent" ]; then
        jq -Rserj --arg prefix "$consent_origin/oauth-consent?" 'select(startswith($prefix)) |
            split("?")[1] + "&decision=allow"' "$work/consent" > "$work/form"
        request -H "@$work/header" --data-binary "@$work/form" \
            -o "$work/body" -w '%{redirect_url}' "$nyx/oauth/authorize/decision" >"$work/location"
        if [ -s "$work/location" ]; then
            jq -Rse --arg prefix "$site/api/auth/nyxid/callback?" 'startswith($prefix)' "$work/location" >/dev/null
            mv "$work/location" "$work/body"
        fi
    fi

    # NyxID sends a Location for HTTPS and an HTML success page for loopback.
    jq -Rser --arg callback "$site/api/auth/nyxid/callback?" --arg target "$second/callback?" '
        split($callback)[1] | split("\"")[0] | gsub("&amp;"; "&") |
        select(test("(^|&)code=")) | "url = " + (($target + .) | @json)
    ' "$work/body" > "$work/url"
    request -b "$work/$1.cookies" -c "$work/$1.cookies" -o /dev/null -K "$work/url"
    check_session "$1"
}

sign_out() {
    request -b "$work/$1.cookies" -c "$work/$1.cookies" -H "Origin: $site" \
        -X POST -o /dev/null "$first/logout"
    request -b "$work/$1.cookies" -o "$work/session" "$third/session"
    jq -e '.enabled and has("user") and .user == null' "$work/session" >/dev/null ||
        { echo "Session still present after logout for $1" >&2; exit 1; }
}

lab_cookie() {
    jq -Rer -s '
        [split("\n")[] | split("\t") | select(.[5] == "__Host-chrono-session" and .[3] == "TRUE") |
            .[5] + "=" + .[6]] | select(length == 1) | .[0]
    ' "$work/$1.cookies"
}

check_replicas() {
    # Use the same internal HTTP hop as Traefik after TLS termination. Send
    # the cookie via stdin so the API server never logs it in exec arguments.
    lab_cookie "$1" >"$work/secure"
    sed 's/^/Cookie: /' "$work/secure" >"$work/cookie-header"
    while read -r name ip; do
        kubectl exec -i deploy/nyxid -c backend -- curl -q --noproxy '*' -fsS \
            --max-time 8 -H @- "http://$ip:8080/api/auth/nyxid/session" \
            <"$work/cookie-header" >"$work/replica"
        jq -e --slurpfile login "$work/$1.json" '
            .enabled and .user.subject == $login[0].user_id and (.user.subject | length > 0)
        ' "$work/replica" >/dev/null
        echo "Session for $1 confirmed by $name"
    done <"$work/pods"
}

if [ "${1:-compose}" = session ]; then
    sign_in second
    lab_cookie second >"$work/secure"
    jq -Re --slurpfile session "$work/session" \
        --arg problem "${LAB_PROBLEM_ID:-L4H-20261207-120000-ABCD-Arithmetic}" '
        {cookie:., subject:($session[0].user.subject | @uri), problemId:$problem}
    ' "$work/secure" >"$work/voter.json"
    mv "$work/voter.json" "$LAB_STATE/voter.json"
    exit 0
fi

sign_in account
if [ "${1:-compose}" = lab ]; then
    kubectl get pods -l app.kubernetes.io/name=api -o json >"$work/api"
    jq -er '[.items[] | select(.metadata.deletionTimestamp == null and
        any(.status.conditions[]; .type == "Ready" and .status == "True"))]
        | select(length >= 3) | .[] | [.metadata.name,.status.podIP] | @tsv' "$work/api" >"$work/pods"
    check_replicas account
fi
sign_in second
jq -es '.[0].user_id != .[1].user_id' "$work/account.json" "$work/second.json" >/dev/null ||
    { echo "Local test accounts must be distinct" >&2; exit 1; }
sign_out account
check_session second
if [ "${1:-compose}" = lab ]; then check_replicas second; fi
sign_out second
echo "Two distinct NyxID accounts and logout isolation verified."
