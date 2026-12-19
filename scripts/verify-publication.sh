#!/usr/bin/env bash
# Run without upload credentials. Only the workflow's cargo publish step needs them.
set -euo pipefail

package=rustfs-erasure-codec
tag=${GITHUB_REF_NAME:?missing release tag}
version=${tag#v}
[[ "$GITHUB_EVENT_NAME" == push && "$GITHUB_REF" == "refs/tags/$tag" ]] || exit 1
[[ "$GITHUB_SHA" =~ ^[0-9a-f]{40}$ && "$(git rev-parse HEAD)" == "$GITHUB_SHA" ]] || exit 1
tracked=$(git status --porcelain --untracked-files=no)
[[ -z "$tracked" ]] || exit 1
cargo xtask check-release --tag "$tag"

publication="${CARGO_TARGET_DIR:-target}/publication"
archive="${CARGO_TARGET_DIR:-target}/package/$package-$version.crate"
mkdir -p "$publication"
agent="rustfs-erasure-codec-release (https://github.com/$GITHUB_REPOSITORY)"
endpoint="https://crates.io/api/v1/crates/$package/$version"
registry_status() {
    curl --silent --show-error --location --retry 3 --retry-delay 2 \
        --user-agent "$agent" --output "$publication/registry.json" \
        --write-out '%{http_code}' "$endpoint"
}

case "${1:-}" in
    prepare)
        git fetch --quiet --no-tags origin "refs/tags/$tag"
        [[ "$(git rev-parse 'FETCH_HEAD^{commit}')" == "$GITHUB_SHA" ]] || {
            echo "Remote tag no longer points at the tested commit" >&2
            exit 1
        }
        cargo package --locked --registry crates-io --package "$package"
        [[ "$(tar -xOf "$archive" "$package-$version/.cargo_vcs_info.json" | jq -er '.git.sha1')" == "$GITHUB_SHA" ]]
        status=$(registry_status)
        if [[ "$status" == 404 ]]; then
            cargo publish --dry-run --locked --registry crates-io --package "$package"
            echo 'upload=true' >> "$GITHUB_OUTPUT"
            exit 0
        fi
        ;;
    confirm)
        for attempt in {1..30}; do
            status=$(registry_status)
            [[ "$status" == 404 ]] || break
            echo "Waiting for crates.io indexing, attempt $attempt"
            sleep 10
        done
        ;;
    *) echo "Expected prepare or confirm" >&2; exit 2 ;;
esac

[[ "$status" == 200 ]] || { echo "Unexpected registry response $status" >&2; exit 1; }
expected=$(jq -er --arg version "$version" --arg package "$package" \
    '.version | select(.num == $version and .crate == $package and .yanked == false) | .checksum' \
    "$publication/registry.json")
[[ "$(sha256sum "$archive" | cut -d ' ' -f 1)" == "$expected" ]] || {
    echo "Local package differs from registry" >&2
    exit 1
}
curl --fail --silent --show-error --location --retry 3 --user-agent "$agent" \
    "$endpoint/download" --output "$publication/registry.crate"
[[ "$(sha256sum "$publication/registry.crate" | cut -d ' ' -f 1)" == "$expected" ]]
jq -n --arg version "$version" --arg tag "$tag" --arg source "$GITHUB_SHA" --arg checksum "$expected" \
    '{version:$version,tag:$tag,source_commit:$source,registry_checksum:$checksum,registry_verified:true,qualification:"functional-and-compatibility",performance_approved:false}' \
    > "$publication/receipt.json"
if [[ "$1" == prepare ]]; then
    echo 'upload=false' >> "$GITHUB_OUTPUT"
fi
