# Source from the project root. The OAuth clients consume these fixed local origins.
nyx=https://nyxid.test:18443
export site=https://lean4human.test:18443
export consent_origin=$nyx
lab_curl() {
    curl -q --noproxy '*' --globoff --proto '=https' \
        --resolve nyxid.test:18443:127.0.0.1 --resolve lean4human.test:18443:127.0.0.1 \
        --cacert "${LAB_STATE:?}/ca.crt" "$@"
}
