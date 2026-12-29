#!/bin/bash
# Starts one node of a benchmark cluster in Docker, after removing the node that ran here before AND ITS DATA.
# start.sh runs it on every machine.
#
#   node.sh edgewit|opensearch NAME ADDRESS NAMES ADDRESSES
#
# NAMES and ADDRESSES list every node, with commas. BENCH_DATA (/bench) holds the data, BENCH_IMAGE replaces the image,
# BENCH_HEAP (31g) is OpenSearch's heap: keep it at half the memory or below, and under 32 GB. BENCH_FILES (1048576) is how
# many files a node may open; OpenSearch wants 65536 or more.
set -euo pipefail
engine=$1 name=$2 address=$3 names=$4 addresses=$5
root=${BENCH_DATA:-/bench} files=${BENCH_FILES:-1048576}
if [ ! -e "$root/.ready" ]; then
  echo "$root/.ready is missing: the machine is not prepared (prepare.sh)" >&2
  exit 1
fi

settings=(
  -e cluster.name=bench
  -e "node.name=$name"
  -e network.host=0.0.0.0
  -e "transport.publish_host=$address"
  -e "discovery.seed_hosts=$addresses"
  -e "cluster.initial_cluster_manager_nodes=$names"
  -e DISABLE_SECURITY_PLUGIN=true
)
case $engine in
edgewit)
  image=${BENCH_IMAGE:-ghcr.io/viljami/edgewit:latest}
  data=/data
  ;;
opensearch)
  image=${BENCH_IMAGE:-opensearchproject/opensearch:3.10.1}
  data=/usr/share/opensearch/data
  heap=${BENCH_HEAP:-31g}
  settings+=(-e DISABLE_INSTALL_DEMO_CONFIG=true -e "OPENSEARCH_JAVA_OPTS=-Xms$heap -Xmx$heap")
  ;;
*)
  echo "no such engine: $engine" >&2
  exit 64
  ;;
esac

docker pull -q "$image"
docker rm -f "$name" >/dev/null 2>&1 || true
# As root in a container: the files belong to the servers' own users.
docker run --rm --user 0 --entrypoint sh -v "$root:/bench" "$image" \
  -c 'rm -rf "/bench/$1" && mkdir "/bench/$1" && chown 1000:1000 "/bench/$1"' sh "$name"
docker run -d --name "$name" --network "${BENCH_NETWORK:-host}" --ulimit "nofile=$files:$files" \
  -v "$root/$name:$data" "${settings[@]}" "$image"
