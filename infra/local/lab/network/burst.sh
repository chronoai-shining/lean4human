#!/bin/sh
# Run only on the throwaway replica's loopback network.
set -eu
base=http://127.0.0.1:8080/api
endpoint="$base/v1/problems?limit=1&q=L4H-20261207-120000-ABCD-Arithmetic"
case "$1" in
    baseline|recovered)
        exec curl -q --noproxy '*' -fsS --max-time 3 "$endpoint" ;;
    rate) count=192; concurrency=24 ;;
    busy) count=48; concurrency=48; endpoint="$base/v1/problems?limit=1" ;;
    *) exit 2 ;;
esac
# The URL fragment selects output files without changing the server query.
mkfifo /samples/replies
curl -q --noproxy '*' -sS --no-buffer --max-time 27 --parallel --parallel-immediate --parallel-max "$concurrency" \
    -o '/samples/r#1' -w '%{filename_effective} %{http_code} %{time_total} %header{retry-after}\n' \
    "$endpoint#[1-$count]" >/samples/replies &
requests=$!
health=0
while read -r file code duration retry; do
    if [ "$1" = busy ] && [ "$code" = 503 ] && [ "$health" = 0 ]; then
        health=$(curl -q --noproxy '*' -sS --max-time 2 "$base/healthz" -o /samples/health -w '%{http_code}') || health=failed
        printf 'Health during saturation %s\n' "$health" >&2
    fi
    printf '{"code":%s,"seconds":%s,"retry":"%s","data":' "$code" "$duration" "$retry"
    cat "$file"
    printf '}\n'
done </samples/replies
wait "$requests"
rm /samples/replies
[ "$1" != busy ] || [ "$health" = 200 ]
