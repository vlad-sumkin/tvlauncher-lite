#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:?Supply version (e.g. 0.8.0)}"
REPO="${2:?Supply GitHub owner/repo}"
TAG="${3:?Supply release tag (e.g. v0.8.0)}"

APP_ID="io.github.vladsumkin.tvlauncher"
PKG_NAME="tvlauncher-${VERSION}-webos-arm"
PAYLOAD_SRC="dist/${PKG_NAME}"
STAGE="dist/ipk-stage"
IPK_FILE="${APP_ID}_${VERSION}_arm.ipk"
IPK_PATH="dist/${IPK_FILE}"

if [[ ! -f "${PAYLOAD_SRC}/tvlauncher" ]]; then
    echo "Missing ${PAYLOAD_SRC}/tvlauncher" >&2
    exit 1
fi

rm -rf "$STAGE"
APP_DIR="${STAGE}/data/usr/palm/applications/${APP_ID}"
mkdir -p "${STAGE}/control" "${APP_DIR}/payload/lib" "${APP_DIR}/payload/hbr"

cat > "${APP_DIR}/appinfo.json" <<EOF
{
  "id": "${APP_ID}",
  "version": "${VERSION}",
  "vendor": "vlad-sumkin",
  "type": "web",
  "main": "index.html",
  "title": "TVLauncher",
  "icon": "icon.png",
  "largeIcon": "largeIcon.png",
  "iconColor": "#0c111c",
  "bgColor": "#0c111c",
  "resolution": "1920x1080",
  "appDescription": "Русскоязычный Android TV-лаунчер для LG webOS с поддержкой Bolli YouTube, Litefin и Lampa (CUB)."
}
EOF

cp ipk/icon.png ipk/largeIcon.png ipk/index.html ipk/sync-to-system.sh "${APP_DIR}/"
chmod 755 "${APP_DIR}/sync-to-system.sh"

cp "${PAYLOAD_SRC}/tvlauncher" "${PAYLOAD_SRC}/takeover.sh" "${PAYLOAD_SRC}/boot.sh" "${PAYLOAD_SRC}/debloat.sh" "${APP_DIR}/payload/"
chmod 755 "${APP_DIR}/payload/tvlauncher" "${APP_DIR}/payload/"*.sh
cp -f "${PAYLOAD_SRC}/lib/"* "${APP_DIR}/payload/lib/"
cp -f "${PAYLOAD_SRC}/hbr/"* "${APP_DIR}/payload/hbr/"
printf '%s\n' "$VERSION" > "${APP_DIR}/payload/VERSION"

cat > "${STAGE}/control/control" <<EOF
Package: ${APP_ID}
Version: ${VERSION}
Section: misc
Priority: optional
Architecture: arm
Maintainer: vlad-sumkin
Description: Russian Android TV-style Home launcher for rooted LG webOS TVs (Bolli YouTube, Litefin, Lampa/CUB).
EOF

printf '2.0\n' > "${STAGE}/debian-binary"
tar -C "${STAGE}/control" --owner=0 --group=0 -czf "${STAGE}/control.tar.gz" .
tar -C "${STAGE}/data" --owner=0 --group=0 -czf "${STAGE}/data.tar.gz" .
rm -f "$IPK_PATH"
(cd "$STAGE" && ar rc "../${IPK_FILE}" debian-binary control.tar.gz data.tar.gz)

SHA256="$(sha256sum "$IPK_PATH" | awk '{print $1}')"
BASE_URL="https://github.com/${REPO}/releases/download/${TAG}"
MANIFEST_FILE="${APP_ID}.manifest.json"
MANIFEST_PATH="dist/${MANIFEST_FILE}"

cat > "$MANIFEST_PATH" <<EOF
{
  "id": "${APP_ID}",
  "version": "${VERSION}",
  "type": "web",
  "title": "TVLauncher",
  "appDescription": "Русскоязычный Android TV-лаунчер для LG webOS с поддержкой Bolli YouTube, Litefin и Lampa (CUB).",
  "iconUri": "${BASE_URL}/largeIcon.png",
  "sourceUrl": "https://github.com/${REPO}",
  "rootRequired": true,
  "ipkUrl": "${BASE_URL}/${IPK_FILE}",
  "ipkHash": {
    "sha256": "${SHA256}"
  }
}
EOF

cp ipk/largeIcon.png dist/largeIcon.png

python3 - "$VERSION" "$REPO" "$TAG" "$APP_ID" "$BASE_URL" "$MANIFEST_PATH" <<'PY'
import json, sys
ver, repo, tag, app_id, base, manifest_path = sys.argv[1:]
manifest = json.load(open(manifest_path, encoding="utf-8"))
repo_index = {
    "paging": {"page": 1, "count": 1, "maxPage": 1, "itemsTotal": 1},
    "packages": [
        {
            "id": app_id,
            "title": "TVLauncher",
            "iconUri": f"{base}/largeIcon.png",
            "manifestUrl": f"{base}/{app_id}.manifest.json",
            "manifest": manifest,
            "shortDescription": "Русскоязычный Android TV-лаунчер (YouTube, Litefin, Lampa)",
            "fullDescriptionUrl": f"https://github.com/{repo}#readme",
            "category": "System",
            "rootRequired": True,
        }
    ],
}
with open("dist/repo.json", "w", encoding="utf-8") as f:
    json.dump(repo_index, f, ensure_ascii=False, indent=2)
    f.write("\n")
PY

rm -rf "$STAGE"
echo "Built ${IPK_PATH} (sha256: ${SHA256})"
