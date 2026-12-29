#!/bin/bash
# Starts a fresh cluster of one engine on every data node, over SSH, and waits until all nodes are in it. The data of the
# cluster that ran there before is deleted.
#
#   HOSTS=$(terraform output -raw hosts) NODES=$(terraform output -raw nodes) bench/cluster/start.sh edgewit|opensearch
#
# HOSTS are the addresses for SSH, NODES the ones the nodes use between them. BENCH_IMAGE and BENCH_HEAP go on to node.sh.
set -euo pipefail
engine=$1
IFS=, read -ra hosts <<<"${HOSTS:?}"
IFS=, read -ra nodes <<<"${NODES:?}"
[ "${#hosts[@]}" = "${#nodes[@]}" ] || { echo "HOSTS and NODES differ in length" >&2; exit 64; }
names=$(for i in "${!nodes[@]}"; do echo "bench-$((i + 1))"; done | paste -sd,)

for i in "${!hosts[@]}"; do
  ssh "ec2-user@${hosts[i]}" \
    "BENCH_IMAGE='${BENCH_IMAGE:-}' BENCH_HEAP='${BENCH_HEAP:-}' bash -s -- \
    '$engine' 'bench-$((i + 1))' '${nodes[i]}' '$names' '$NODES'" <"$(dirname "$0")/node.sh" &
done
failed=0
for job in $(jobs -p); do wait "$job" || failed=1; done
[ "$failed" = 0 ] || { echo "a node did not start" >&2; exit 1; }

health="http://localhost:9200/_cluster/health?wait_for_nodes=${#nodes[@]}&timeout=30s"
for _ in $(seq 20); do
  if ssh "ec2-user@${hosts[0]}" "curl -fsS '$health'" 2>/dev/null; then
    echo
    exit 0
  fi
  sleep 5
done
echo "the cluster did not form; see 'docker logs bench-1' on ${hosts[0]}" >&2
exit 1
