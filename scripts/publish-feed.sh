#!/usr/bin/env bash
set -euo pipefail

tag=${1:?Supply the release tag}
index=${2:?Supply the published repo.json}
repo=${GITHUB_REPOSITORY:?Supply the GitHub owner/repository}
app_id="io.github.vladsumkin.tvlauncher"

if [[ ! $tag =~ ^v?[0-9]+\.[0-9]+\.[0-9]+$ || ! $repo =~ ^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$ ]]; then
    echo "Invalid release tag or repository" >&2
    exit 1
fi

ref=refs/heads/feed
set --
remote=$(git ls-remote --refs origin "$ref")
if [[ -n $remote ]]; then
    parent=${remote%%[[:space:]]*}
    git fetch --no-tags --no-write-fetch-head origin "$parent"
    if [[ $(git ls-tree --name-only "$parent") != repo.json ]]; then
        echo "Expected only repo.json on feed" >&2
        exit 1
    fi
    set -- -p "$parent"
fi

latest=$(gh api "repos/$repo/releases/latest")
latest_tag=$(jq -er '.tag_name' <<<"$latest")
if [[ $latest_tag != "$tag" ]]; then
    echo "Skipping feed update for $tag because latest release is $latest_tag"
    exit 0
fi

digest=$(sha256sum "$index" | awk '{print $1}')
jq -e --arg digest "sha256:$digest" \
    'any(.assets[]; .name == "repo.json" and .digest == $digest)' <<<"$latest" >/dev/null || {
    echo "Index differs from uploaded repo.json for $tag" >&2
    exit 1
}

package=$(jq -er '.packages[0].manifest.ipkUrl | split("/") | last' "$index")
hash=$(jq -er '.packages[0].manifest.ipkHash.sha256 | select(test("^[a-f0-9]{64}$"))' "$index")
jq -e --arg id "$app_id" --arg ver "${tag#v}" \
    '.packages[0].manifest.id == $id and .packages[0].manifest.version == $ver' "$index" >/dev/null
jq -e --arg name "$package" --arg digest "sha256:$hash" \
    'any(.assets[]; .name == $name and .digest == $digest)' <<<"$latest" >/dev/null || {
    echo "Package differs from uploaded IPK for $tag" >&2
    exit 1
}

blob=$(git hash-object -w --no-filters -- "$index")
tree=$(printf '100644 blob %s\trepo.json\n' "$blob" | git mktree)
if [[ -n $remote && $(git rev-parse "$parent^{tree}") == "$tree" ]]; then
    echo "Homebrew feed already matches $tag"
    exit 0
fi
commit=$(git commit-tree "$tree" "$@" -m "chore: publish Homebrew feed for $tag")
git push origin "$commit:$ref"
