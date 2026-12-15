#!/bin/sh
set -eu
. infra/local/lab/storage/common.sh
storage=infra/local/lab/storage
mongo_direct='mongodb://127.0.0.1:27017/?directConnection=true'

kubectl apply -f "$storage/mongo.yaml" -f "$storage/redis.yaml"
kubectl rollout status statefulset/mongo --timeout=300s
hello=$(mongo_command "$mongo_direct" admin '{"hello":1}')
if printf '%s\n' "$hello" | jq -e '.isreplicaset == true and .setName == null' >/dev/null; then
    init=$(mongo_command "$mongo_direct" admin '{"replSetInitiate":{"_id":"lab","members":[
        {"_id":0,"host":"mongo-0.mongo:27017"},
        {"_id":1,"host":"mongo-1.mongo:27017"},
        {"_id":2,"host":"mongo-2.mongo:27017"}]}}')
    printf '%s\n' "$init" | jq -e '.ok == 1'
fi
primary=$(mongo_primary)
printf 'MongoDB primary %s\n' "$primary"
config=$(mongo_command "$mongo_uri" admin '{"replSetGetConfig":1}')
# Detect the missing peer early on this single-host network. Preserve catch-up
# and majority writes, and leave the application's selection deadline alone.
timing='{"electionTimeoutMillis":1500,"heartbeatIntervalMillis":250,"heartbeatTimeoutSecs":1}'
update=$(printf '%s\n' "$config" | jq -ec --argjson timing "$timing" '
    select(.ok==1 and .config._id=="lab") | .config |
    select([.members[].host]|sort==["mongo-0.mongo:27017","mongo-1.mongo:27017","mongo-2.mongo:27017"]) |
    if .settings | contains($timing)
    then "configured"
    else .version+=1 | .settings+=$timing |
        {replSetReconfig:.,maxTimeMS:20000} end')
if [ "$update" != '"configured"' ]; then
    confirmed=$(mongo_command "$mongo_uri" admin "EJSON.deserialize($update)") || {
        printf '%s\n' "$confirmed" >&2
        exit 1
    }
    printf '%s\n' "$confirmed" | jq -e '.ok==1'
    mongo_command "$mongo_uri" admin '{"replSetGetConfig":1}' |
        jq -e --argjson timing "$timing" '.config.settings | contains($timing)'
fi
kubectl rollout status statefulset/redis --timeout=300s
kubectl rollout status deployment/redis-router --timeout=180s
writer=$(redis_writer)
printf 'Redis primary %s\n' "$writer"
ping=$(redis_cmd redis PING)
[ "$ping" = PONG ]
