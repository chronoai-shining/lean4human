#!/bin/sh
set +x
set -eu
umask 077
: "${LAB_STATE:?}" "${LAB_API_IMAGE:?}" "${LAB_WEB_IMAGE:?}"
here=infra/local/lab/identity
. infra/local/lab/identity/https.sh
. infra/local/lab/storage/common.sh
. infra/local/lab/identity/material.sh
export L4H_STATE="$LAB_STATE/identity"
mkdir -p "$L4H_STATE/keys"
work=$(mktemp -d "$L4H_STATE/bootstrap.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 130' INT TERM HUP

# Only the public root enters the pods. Keep the CA key off the cluster.
ca=$LAB_STATE/ca.crt
key=$L4H_STATE/ca.key
identity_bootstrap
if [ "$bootstrap" = yes ]; then
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
        -subj "/CN=Lean4Human isolated lab" -days 365 -keyout "$key" -out "$ca" \
        -addext 'basicConstraints=critical,CA:TRUE,pathlen:0' -addext 'keyUsage=critical,keyCertSign'
fi
openssl x509 -in "$ca" -noout -checkend 604800
openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -subj "/CN=lean4human.test" -keyout "$work/tls.key" -out "$work/tls.csr"
printf '%s\n' 'basicConstraints=critical,CA:FALSE' 'keyUsage=critical,digitalSignature' \
    'extendedKeyUsage=serverAuth' 'subjectAltName=DNS:lean4human.test,DNS:nyxid.test' >"$work/ext"
openssl x509 -req -in "$work/tls.csr" -CA "$ca" -CAkey "$key" -days 7 -out "$work/tls.crt" \
    -set_serial "0x$(openssl rand -hex 15)" -extfile "$work/ext"
openssl verify -CAfile "$ca" -purpose sslserver "$work/tls.crt"

if [ "$bootstrap" = yes ]; then
    kubectl create configmap lab-root --from-file="ca.crt=$ca"
    openssl rand -hex 32 >"$work/raw"
    tr -d '\n' <"$work/raw" >"$L4H_STATE/encryption"
    kubectl create secret generic nyxid-config --from-file="ENCRYPTION_KEY=$L4H_STATE/encryption"
    kubectl create secret tls lab-tls --cert="$work/tls.crt" --key="$work/tls.key"
else
    kubectl create secret tls lab-tls --cert="$work/tls.crt" --key="$work/tls.key" \
        --dry-run=client -o json >"$work/tls.json"
    jq --arg version "$tls_version" '{metadata:{resourceVersion:$version},data}' \
        "$work/tls.json" >"$work/patch.json"
    kubectl patch secret/lab-tls --type=merge --patch-file "$work/patch.json"
fi
cp "$work/tls.crt" "$L4H_STATE/tls.crt"
kubectl apply -f "$here/issuer.yaml"
kubectl wait -n kube-system deploy/traefik --timeout=180s \
    --for='jsonpath={.spec.template.spec.nodeSelector.node-role\.kubernetes\.io/control-plane}=true'
kubectl rollout status -n kube-system deploy/traefik --timeout=180s
issuer=$(kubectl -n kube-system get service l4h-lab-issuer -o jsonpath='{.spec.clusterIP}')
kubectl apply -f "$here/nyxid.yaml"
kubectl rollout status deployment/nyxid --timeout=240s
lab_curl -fsS --max-time 15 "$nyx/.well-known/openid-configuration" -o "$work/oidc"
jq -e --arg issuer "$nyx" '.issuer == $issuer and
    ([.authorization_endpoint,.token_endpoint,.jwks_uri] | all(startswith($issuer + "/")))' "$work/oidc"
if [ "$bootstrap" = yes ]; then
    sh infra/local/setup.sh lab
    kubectl create secret generic lab-oauth --from-env-file="$L4H_STATE/api.env"
fi
version=$(kubectl get secret/lab-oauth -o jsonpath='{.metadata.resourceVersion}')
config=$(shasum -a 256 "$here/app.yaml")
sed -e "s|ISSUER_IP|$issuer|" -e "s|API_IMAGE|$LAB_API_IMAGE|" -e "s|WEB_IMAGE|$LAB_WEB_IMAGE|" \
    -e "s|ROUTER_VERSION|${config%% *}|" \
    -e "s|CONFIG_VERSION|$version|" "$here/app.yaml" >"$work/app.yaml"
kubectl apply -f "$work/app.yaml"
kubectl rollout status deployment/api --timeout=240s
kubectl rollout status deployment/api-router --timeout=120s
kubectl rollout status deployment/web --timeout=150s
kubectl get pod -l 'app.kubernetes.io/name in (api,web)' -o json >"$work/rollout"
jq -r '.items[] | select(.metadata.deletionTimestamp!=null) | .metadata.name' "$work/rollout" >"$work/leaving"
while read -r name; do
    kubectl wait --for=delete "pod/$name" --timeout=60s
done <"$work/leaving"
kubectl apply -f infra/local/lab/hpa.yaml
