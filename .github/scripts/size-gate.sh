#!/usr/bin/env bash
# Report image size against the base branch image and, on pull requests, require a human-applied
# approval label when the image grows more than SIZE_GROWTH_LIMIT_PERCENT. Human-owned.
#
# Usage: size-gate.sh <arch> <local-image> <base-image>
# Env:   SIZE_GROWTH_LIMIT_PERCENT, SIZE_APPROVAL_LABEL, GITHUB_REPOSITORY, PR_NUMBER (empty on push), GH_TOKEN
set -euo pipefail
arch=$1 image=$2 base_image=$3
script_dir=$(dirname "$0")

size=$("$script_dir/image-size.sh" "$image")
if docker pull --quiet --platform "linux/$arch" "$base_image" >/dev/null 2>&1; then
  base=$("$script_dir/image-size.sh" "$base_image")
else
  base=0
fi

mib() { awk -v b="$1" 'BEGIN { printf "%.2f MiB", b / 1048576 }'; }
if [ "$base" -gt 0 ]; then
  growth=$(awk -v s="$size" -v b="$base" 'BEGIN { printf "%.1f", (s - b) * 100 / b }')
else
  growth="n/a"
fi

{
  echo "### Image size (linux/$arch)"
  echo "| | compressed |"
  echo "|---|---|"
  echo "| this build | $(mib "$size") |"
  echo "| base \`$base_image\` | $( [ "$base" -gt 0 ] && mib "$base" || echo "not found" ) |"
  echo "| growth | ${growth}% (limit ${SIZE_GROWTH_LIMIT_PERCENT}%) |"
} >>"${GITHUB_STEP_SUMMARY:-/dev/stdout}"

[ -n "${PR_NUMBER:-}" ] && [ "$growth" != "n/a" ] || exit 0
awk -v g="$growth" -v l="$SIZE_GROWTH_LIMIT_PERCENT" 'BEGIN { exit !(g > l) }' || exit 0

# Over the limit: pass only if a repository admin or maintainer applied the approval label.
actor=$(gh api "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/events" --paginate \
  --jq "[.[] | select(.event == \"labeled\" and .label.name == \"$SIZE_APPROVAL_LABEL\")] | last | .actor.login // empty")
labels=$(gh api "repos/$GITHUB_REPOSITORY/issues/$PR_NUMBER/labels" --jq '.[].name')
if [ -n "$actor" ] && grep -qx "$SIZE_APPROVAL_LABEL" <<<"$labels"; then
  permission=$(gh api "repos/$GITHUB_REPOSITORY/collaborators/$actor/permission" --jq .permission)
  if [ "$permission" = "admin" ] || [ "$permission" = "maintain" ]; then
    echo "Size growth ${growth}% approved by $actor."
    exit 0
  fi
fi

echo "::error::Image grew ${growth}% (limit ${SIZE_GROWTH_LIMIT_PERCENT}%). The reviewer must post a size investigation (cargo tree / cargo bloat diff) on the PR; then a human maintainer may apply the '$SIZE_APPROVAL_LABEL' label."
exit 1
