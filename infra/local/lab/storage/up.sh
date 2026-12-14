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
kubectl rollout status statefulset/redis --timeout=300s
kubectl rollout status deployment/redis-router --timeout=180s
writer=$(redis_writer)
printf 'Redis primary %s\n' "$writer"
ping=$(redis_cmd redis PING)
[ "$ping" = PONG ]
