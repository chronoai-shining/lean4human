#!/bin/sh
set -eu
. infra/local/lab/storage/common.sh
# Use the same published shape as hot_snapshot_growth_matches_full_rebuild.
# Keep server-maintained evidence intact on repeated runs.
query='{"count":"proofProblems","query":{"labFixture":"catalog-v1","stage":"ready"}}'
existing=$(mongo_command "$mongo_uri" lean4human "$query")
rows=$(printf '%s\n' "$existing" | jq -er 'select(.ok == 1) | .n')
case "$rows" in
    10000) printf 'Existing catalog-v1 rows: %s\n' "$rows"; exit 0 ;;
    0) ;;
    *) printf 'Incomplete catalog-v1: %s rows, preserve for diagnosis\n' "$rows" >&2; exit 2 ;;
esac
sample=$(mktemp "$LAB_STATE/catalog.XXXXXX")
trap 'rm -f "$sample"' EXIT
jq -nc 'range(0;10000) as $n | ($n|tostring) as $id |
    (if $n==0 then "Arithmetic" else "Load"+("00000000"+$id)[-8:] end) as $slug |
    {_id:{"$oid":("67400000"+("0000000000000000"+$id)[-16:])},
     labFixture:"catalog-v1",problemId:("L4H-20261207-120000-ABCD-"+$slug),
     stage:"ready",title:("Arithmetic proposition "+$id),subjects:["Geometry"],
     tags:[],references:[],publishedAt:{"$date":{"$numberLong":((1765000000000-$n)|tostring)}},
     publicEvidence:{version:{"$numberLong":"1"},status:"unproved"},
     repository:{id:((100000+$n)|tostring),installationId:"77",url:("https://github.com/lean4human/"+$slug)},
     target:{id:"target",digest:"c40c9b0d14e28bd1e6bbf8c5876b3b0c8f408bed7b4be0438f966a1a72c89c4e",
             baselineSha:("a"*40)}}' >"$sample"
shasum -a 256 "$sample"
kubectl exec -i mongo-0 -- mongoimport --uri "mongodb://$members/lean4human?replicaSet=lab" \
    --collection proofProblems --mode=insert --stopOnError <"$sample"
count=$(mongo_command "$mongo_uri" lean4human "$query")
printf '%s\n' "$count" | jq -e '., (.ok==1 and .n==10000)'
