#!/bin/sh
# Creates throwaway keys, then starts the servers and proxies for the tests.
set -e
cd "$(dirname "$0")"

mkdir -p keys
[ -f keys/id_ed25519 ] || ssh-keygen -q -t ed25519 -N "" -C qshell-test -f keys/id_ed25519
[ -f keys/id_rsa_enc ] || ssh-keygen -q -t rsa -b 3072 -N key-pass -C qshell-test-rsa -f keys/id_rsa_enc
cat keys/*.pub > keys/authorized_keys

# Other images build on these.
docker compose build ssh ssh-docker
docker compose up -d --build

for server in ssh-docker ssh-nas; do
  echo "Waiting for the Docker daemon inside $server"
  for _ in $(seq 1 60); do
    docker compose exec -T "$server" docker info >/dev/null 2>&1 && break
    sleep 1
  done
done
docker compose exec -T -u qshell ssh-docker sh -c 'cd ~/demo && docker compose up -d'
# Reuse the demo image so NAS integration tests never contact a registry.
docker compose exec -T ssh-docker docker image save redis:alpine | docker compose exec -T ssh-nas docker image load
