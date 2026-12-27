#!/usr/bin/env bash
# Publish an existing tag and its crates.io archive. Never create or move a tag.
set -euo pipefail

repo=${GITHUB_REPOSITORY:?}
tag=${RELEASE_TAG:?}
package=rustfs-erasure-codec
[[ "$tag" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]] || {
    echo "Expected a version tag with an optional v prefix" >&2
    exit 1
}
version=${tag#v}
revision=$(git rev-parse --verify "refs/tags/$tag^{commit}")
git merge-base --is-ancestor "$revision" origin/main
case "$GITHUB_EVENT_NAME" in
    push)
        [[ "$GITHUB_REF" == "refs/tags/$tag" && "$GITHUB_SHA" == "$revision" ]] || exit 1
        [[ "${EXPECTED_CHECKSUM:-}" =~ ^[0-9a-f]{64}$ ]] || exit 1
        ;;
    workflow_dispatch) [[ "$GITHUB_REF" == refs/heads/main ]] || exit 1 ;;
    *) exit 1 ;;
esac

# An API failure must not be interpreted as a missing release. Preserve drafts
# and hand-edited notes on retries.
existing=$(gh api --paginate "repos/$repo/releases?per_page=100" |
    jq -sr --arg tag "$tag" '.[][] | select(.tag_name == $tag) | if .draft then "draft" else "published" end')
if [[ "$existing" == published ]]; then
    echo "GitHub Release $tag already exists"
    exit 0
elif [[ -n "$existing" ]]; then
    echo "Review the existing draft for $tag before retrying" >&2
    exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
archive="$work/$package-$version.crate"
endpoint="https://crates.io/api/v1/crates/$package/$version"
fetch=(curl --fail --silent --show-error --location --retry 4 --retry-all-errors
    --max-time 60 --user-agent "$repo release")
"${fetch[@]}" --output "$work/registry.json" "$endpoint"
checksum=$(jq -er --arg package "$package" --arg version "$version" \
    '.version | select(.crate == $package and .num == $version and .yanked == false) | .checksum' "$work/registry.json")
[[ "$checksum" =~ ^[0-9a-f]{64}$ && "$checksum" == "${EXPECTED_CHECKSUM:-$checksum}" ]] || {
    echo "Registry checksum does not match the publication receipt" >&2
    exit 1
}
"${fetch[@]}" --output "$archive" "$endpoint/download"
echo "$checksum  $archive" | sha256sum --check
tar -xOf "$archive" "$package-$version/.cargo_vcs_info.json" |
    jq -e --arg sha "$revision" '.git.sha1 == $sha and (.git.dirty // false) == false' >/dev/null

# Read notes from the tagged commit even when backfilling from a later main.
notes="$work/notes.md"
git show "$revision:CHANGELOG.md" | awk -v heading="## $version" '
    /^## / { include = ($0 == heading); next }
    include { print }
' > "$notes"
args=(--repo "$repo" --verify-tag --title "$package $version" --notes-file "$notes")
if ! grep -q '[^[:space:]]' "$notes"; then
    args+=(--generate-notes)
fi
if [[ "${version%%+*}" == *-* ]]; then
    args+=(--prerelease)
fi
printf '\n[crates.io](https://crates.io/crates/%s/%s) · [API docs](https://docs.rs/%s/%s) · [Changelog](https://github.com/%s/blob/%s/CHANGELOG.md)\n' \
    "$package" "$version" "$package" "$version" "$repo" "$tag" >> "$notes"

[[ "$(gh api "repos/$repo/commits/refs/tags/$tag" --jq .sha)" == "$revision" ]] || {
    echo "Tag $tag changed after verification" >&2
    exit 1
}
gh release create "$tag" "$archive" "${args[@]}"
