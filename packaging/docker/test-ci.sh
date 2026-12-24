#!/usr/bin/env bash
# Exercise a native static CLI from the current workflow job.
set -euo pipefail

cd "$(dirname "$0")/../.."
task docker:build -- "$1" icatalog:test

(
  export ICATALOG_CATALOGUE_DIR=/tmp/icatalog-compose-catalogue
  export ICATALOG_MEDIA_DIR=/tmp/icatalog-compose-media
  docker compose -f packaging/docker/compose.yml config --quiet
  ICATALOG_USERNS_MODE=keep-id ICATALOG_CATALOGUE_FILE=Library.icatalog \
  docker compose -f packaging/docker/compose.yml config --quiet
  ICATALOG_TLS_HOST=nas.example ICATALOG_SECURITY_DIR=/tmp/icatalog-compose-security \
  docker compose -f packaging/docker/compose.yml -f packaging/docker/compose.secure.yml config --quiet
)

ICATALOG_TEST_COMPOSE=1 task docker:test -- icatalog:test
