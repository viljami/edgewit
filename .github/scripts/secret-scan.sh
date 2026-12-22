#!/usr/bin/env bash
# Scan commits for secrets with gitleaks. Asks nothing of the GitHub API, so an API outage cannot fail it.
#
# Usage: secret-scan.sh REVISIONS        (as `git log` takes them: BASE..HEAD, or HEAD for the whole history)
set -euo pipefail
version=8.24.3
checksum=9991e0b2903da4c8f6122b5c3186448b927a5da4deef1fe45271c3793f4ee29c

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
curl --fail --silent --show-error --location --retry 6 --retry-all-errors --output "$dir/gitleaks.tar.gz" \
  "https://github.com/gitleaks/gitleaks/releases/download/v$version/gitleaks_${version}_linux_x64.tar.gz"
echo "$checksum  $dir/gitleaks.tar.gz" | sha256sum --check --quiet
tar -xzf "$dir/gitleaks.tar.gz" -C "$dir" gitleaks

"$dir/gitleaks" git --redact --verbose --log-opts="$1" .
