#!/bin/sh
# Provision the empty project-local NyxID via its public developer APIs.
set +x
set -eu
umask 077
nyx=http://localhost:13921
site=http://localhost:5173
transfer() { curl -q --noproxy '*' "$@"; }
case ${1:-compose} in
    compose) ;;
    lab)
        . infra/local/lab/identity/https.sh
        transfer() { lab_curl "$@"; }
        ;;
    *) exit 2 ;;
esac
cd "${L4H_STATE:?missing cluster state}"
base=$nyx/api/v1
work=$(mktemp -d ./setup.XXXXXX)
trap 'rm -rf "$work"' EXIT
trap 'exit 130' HUP INT TERM

post() {
    path=$1
    shift
    transfer -fsS --max-time 15 -H 'Content-Type: application/json' "$@" "$base/$path"
}

account() {
    if [ -s "keys/$1.json" ]; then
        status=$(transfer -sS --max-time 15 -H 'Content-Type: application/json' \
            --data-binary "@keys/$1.json" -o "$work/login" -w '%{http_code}' "$base/auth/login")
        case $status in
            200) return ;;
            401) ;;
            *) echo "Local NyxID login returned HTTP $status" >&2; exit 1 ;;
        esac
    else
        openssl rand -hex 24 >"$work/password"
        jq -Rn --arg email "$1@example.test" '{email:$email,password:input}' <"$work/password" >"keys/$1.json"
    fi
    if [ "$1" = account ]; then
        post auth/setup --data-binary @keys/account.json -o /dev/null
    else
        post admin/invite-codes -H "@$work/header" --data '{"max_uses":1}' -o "$work/invite"
        jq --slurpfile invite "$work/invite" '.invite_code = $invite[0].code' keys/second.json >"$work/register"
        post auth/register --data-binary "@$work/register" -o /dev/null
    fi
    post auth/login --data-binary "@keys/$1.json" -o "$work/login"
}

account account
jq -er '.access_token | select(length>0) | "Authorization: Bearer " + .' "$work/login" >"$work/header"
account second
jq -n --arg callback "$site/api/auth/nyxid/callback" '{
  "name":"Lean4Human local", "client_type":"confidential", "allowed_scopes":["openid","profile"],
  "redirect_uris":[$callback],
  "delegation_scopes":"", "broker_capability_enabled":false
}' >"$work/config"
post developer/oauth-clients -H "@$work/header" -o "$work/client" --data-binary "@$work/config"
openssl rand -base64 32 >"$work/session"
jq -er --rawfile session "$work/session" '
    select(.id and .client_secret) |
    "NYXID_OAUTH_CLIENT_ID=\(.id)\nNYXID_OAUTH_CLIENT_SECRET=\(.client_secret)\nNYXID_OAUTH_ENCRYPTION_KEY=\($session)"
' "$work/client" >"$work/api.env"
mv "$work/api.env" api.env
