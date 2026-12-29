#!/bin/bash
# Runs once as root when a machine starts (main.tf): Docker, the kernel setting OpenSearch needs, and the local NVMe disk,
# if there is one, on /bench.
set -euo pipefail
dnf install -y docker
echo 'vm.max_map_count = 262144' >/etc/sysctl.d/90-opensearch.conf
sysctl --system
mkdir -p /bench
disk=$(lsblk -dpno NAME,MODEL | awk '/Instance Storage/ {print $1; exit}')
if [ -n "$disk" ]; then
  mkfs.xfs -f "$disk"
  mount -o noatime "$disk" /bench
fi
usermod -aG docker ec2-user
systemctl enable --now docker
touch /bench/.ready
