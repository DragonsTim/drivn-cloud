#!/bin/sh
# Smoke-tests a built image: start, log in, upload, download, ZIP. Usage: smoke-test.sh IMAGE
set -eu
IMAGE=$1
docker run -d --name drivn-smoke -p 8080:8080 \
  -e DRIVN_ADMIN_USER=admin -e DRIVN_ADMIN_PASSWORD=smoke-test-pass "$IMAGE"
trap 'docker logs drivn-smoke; docker rm -f drivn-smoke >/dev/null' EXIT
for i in $(seq 1 30); do curl -sf localhost:8080/api/health >/dev/null && break; sleep 1; done
J=$(mktemp)
curl -sf -c "$J" -H 'content-type: application/json' \
  -d '{"username":"admin","password":"smoke-test-pass"}' localhost:8080/api/auth/login >/dev/null
printf 'hello from %s\n' "$(uname -m)" > /tmp/smoke.txt
SIZE=$(wc -c < /tmp/smoke.txt | tr -d ' ')
UP=$(curl -sf -b "$J" -H 'content-type: application/json' \
  -d "{\"parent_id\":null,\"name\":\"smoke.txt\",\"size\":$SIZE}" localhost:8080/api/uploads)
UID_=$(echo "$UP" | sed -E 's/.*"id":"([^"]+)".*/\1/')
FILE=$(curl -sf -b "$J" -X PATCH --data-binary @/tmp/smoke.txt "localhost:8080/api/uploads/$UID_?offset=0")
FID=$(echo "$FILE" | sed -E 's/.*"file":\{"id":([0-9]+).*/\1/')
curl -sf -b "$J" "localhost:8080/api/files/$FID/content" | cmp - /tmp/smoke.txt
curl -sf -b "$J" "localhost:8080/api/zip?ids=$FID" | head -c 2 | grep -q PK
echo "smoke test passed on $(docker image inspect -f '{{.Architecture}}' "$IMAGE")"
