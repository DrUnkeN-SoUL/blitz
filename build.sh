#!/bin/bash
set -euo pipefail

if ! command -v docker &>/dev/null; then
    echo "Error: docker is not installed" >&2
    exit 1
fi

docker build -t blitz-builder .
id=$(docker create blitz-builder)
docker cp "$id:/usr/local/bin/blitz" ./blitz
docker rm "$id"
size=$(du -h blitz | cut -f1)
echo "Done: ./blitz (${size})"
