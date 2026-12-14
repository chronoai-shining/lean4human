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
first=http://localhost:3001/api/auth/nyxid
second=http://localhost:3002/api/auth/nyxid
third=http://localhost:3003/api/auth/nyxid

request() {
    curl -q --noproxy '*' --globoff --fail --silent --show-error --max-time 15 "$@"
}

check_session() {
    request -b "$work/$1.cookies" -o "$work/session" "$third/session"
    jq -e --slurpfile login "$work/$1.json" '
        .enabled and .user.subject == $login[0].user_id and (.user.subject | length > 0)
    ' "$work/session" >/dev/null || { echo "Unexpected session for $1 on API C" >&2; exit 1; }
}

sign_in() {
    echo "Checking local NyxID for $1 (authorize A, callback B, session C)"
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
    if [ -s "$work/consent" ]; then
        jq -Rserj 'select(startswith("http://localhost:3000/oauth-consent?")) |
            split("?")[1] + "&decision=allow"' "$work/consent" > "$work/form"
        request -H "@$work/header" --data-binary "@$work/form" \
            -o "$work/body" "$nyx/oauth/authorize/decision"
    fi

    # NyxID returns the callback in an HTML redirect, including for prior consent.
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

sign_in account
sign_in second
jq -es '.[0].user_id != .[1].user_id' "$work/account.json" "$work/second.json" >/dev/null ||
    { echo "Local test accounts must be distinct" >&2; exit 1; }
sign_out account
check_session second
sign_out second
echo "Two distinct NyxID accounts verified across three API replicas, including logout isolation."
