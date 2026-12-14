#!/bin/sh
set -eu
umask 077
. infra/local/lab/storage/common.sh

run_id=$(openssl rand -hex 12)
db="storage_$run_id"
report="$LAB_STATE/$db"
mkdir "$report"
printf 'Storage evidence %s\n' "$report"
trap 'printf "Storage check stopped at %s, artifacts %s\n" "$phase" "$report" >&2' EXIT
phase=replication

verify_snapshot() {
    mongo_command "$1" "$db" '{"find":"proofProblemVotes","filter":{},"sort":{"_id":1},"readConcern":{"level":"majority"}}' "$2" >"$report/$3-votes.json"
    mongo_command "$1" "$db" '{"listIndexes":"proofProblemVotes"}' "$2" >"$report/$3-indexes.json"
    jq -e '.ok == 1 and .cursor.firstBatch == [{"_id":1,"problemId":"p","voter":"a","voteCount":1}]' "$report/$3-votes.json"
    jq -e '.ok == 1 and any(.cursor.firstBatch[]; .name == "one_vote_per_problem_and_account"
        and .key == {"problemId":1,"voter":1} and (.key|keys_unsorted) == ["problemId","voter"] and .unique)' "$report/$3-indexes.json"
}

mongo_command "$mongo_uri" admin '{"replSetGetStatus":1}' >"$report/replication.json"
jq -e '[.members[].stateStr] | sort == ["PRIMARY","SECONDARY","SECONDARY"]' "$report/replication.json"
primary=$(mongo_primary)
mongo_command "$mongo_uri" "$db" '{"createIndexes":"proofProblemVotes","indexes":[
    {"name":"one_vote_per_problem_and_account","key":{"problemId":1,"voter":1},"unique":true}]}' >"$report/create.json"
jq -e '.ok == 1 and .numIndexesAfter == 2' "$report/create.json"
mongo_command "$mongo_uri" "$db" '{"insert":"proofProblemVotes",
    "documents":[{"_id":1,"problemId":"p","voter":"a","voteCount":1}],
    "writeConcern":{"w":"majority","j":true,"wtimeout":5000}}' >"$report/write.json"
jq -e '.ok == 1 and .n == 1 and .writeConcernError == null and .writeErrors == null' "$report/write.json"
verify_snapshot "$mongo_uri" mongo-0 before
kubectl exec mongo-0 -- mongodump --uri "$mongo_uri" --db "$db" --archive >"$report/mongo.archive"

phase=mongo-election
start=$(date +%s)
mongo_command "mongodb://$primary/?directConnection=true" admin '{"replSetStepDown":60,"secondaryCatchUpPeriodSecs":10}' >"$report/stepdown.json"
jq -e '.ok == 1' "$report/stepdown.json"
replacement=$(mongo_primary)
[ "$primary" != "$replacement" ]
mongo_command "$mongo_uri" admin '{"replSetGetStatus":1}' >"$report/election.json"
jq -e --arg old "$primary" 'any(.members[]; .name == $old and .stateStr == "SECONDARY")' "$report/election.json"
verify_snapshot "$mongo_uri" mongo-0 elected
printf 'MongoDB %s -> %s, verified after %ss\n' "$primary" "$replacement" "$(($(date +%s)-start))"

phase=redis-failover
writer=$(redis_writer)
voters=0
for peer in redis-0 redis-1 redis-2; do
    kubectl exec "$peer" -c redis -- redis-cli -e --raw -p 26379 INFO sentinel >"$report/$peer-sentinel"
    if grep -q '^sentinel_tilt:0' "$report/$peer-sentinel"; then voters=$((voters + 1)); fi
    grep -q '^master0:name=lab,status=ok,.*slaves=2,sentinels=3' "$report/$peer-sentinel"
done
[ "$voters" -ge 2 ] || { echo 'Sentinel TILT inhibits quorum' >&2; exit 2; }
key="lab:claim:$run_id"
confirm_claim "$key" >"$report/aof"
start=$(date +%s)
# A bounded pause guarantees automatic release even if the controller exits.
kubectl exec "$writer" -c redis -- redis-cli -e CLIENT PAUSE 20000 ALL
kubectl exec "$writer" -c redis -- timeout 30 redis-cli -e PING >"$report/resume"
grep -qx PONG "$report/resume"
[ "$(($(date +%s)-start))" -ge 19 ]
kubectl wait --for=condition=Ready pod/redis-0 pod/redis-1 pod/redis-2 --timeout=90s
new_writer=$(redis_writer)
[ "$writer" != "$new_writer" ]
redis_cmd "$writer.redis-nodes" INFO replication >"$report/old-writer"
grep -q '^role:slave' "$report/old-writer"
redis_cmd "$new_writer.redis-nodes" INFO replication >"$report/new-writer"
grep -q '^role:master' "$report/new-writer"
reject_replay "$key" >"$report/replay"
printf 'Redis %s -> %s, replay rejected after %ss\n' "$writer" "$new_writer" "$(($(date +%s)-start))"

phase=restore
start=$(date +%s)
kubectl create -f infra/local/lab/storage/restore.yaml -o json >"$report/restore-pod.json"
target=$(jq -er '.metadata.name | select(startswith("mongo-restore-"))' "$report/restore-pod.json")
uid=$(jq -er .metadata.uid "$report/restore-pod.json")
kubectl wait --for=condition=Ready "pod/$target" --timeout=120s
direct='mongodb://127.0.0.1:27017/?directConnection=true'
mongo_command "$direct" "$db" '{"listCollections":1}' "$target" >"$report/empty.json"
jq -e '.ok == 1 and .cursor.firstBatch == []' "$report/empty.json"
kubectl exec -i "$target" -- mongorestore --archive --stopOnError <"$report/mongo.archive"
verify_snapshot "$direct" "$target" restored
printf 'MongoDB restored into %s after %ss\n' "$target" "$(($(date +%s)-start))"
phase=cleanup
[ "$(kubectl get pod "$target" -o jsonpath='{.metadata.uid}')" = "$uid" ]
kubectl delete pod "$target" --wait --timeout=60s
mongo_command "$mongo_uri" "$db" '{"dropDatabase":1}' >"$report/drop.json"
jq -e '.ok == 1' "$report/drop.json"
mongo_command "$mongo_uri" admin "{\"listDatabases\":1,\"filter\":{\"name\":\"$db\"},\"nameOnly\":true}" >"$report/cleanup.json"
jq -e '.ok == 1 and .databases == []' "$report/cleanup.json"
trap - EXIT
