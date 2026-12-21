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
APP_DIR="${STAGE}/app"
mkdir -p "${APP_DIR}/payload/lib" "${APP_DIR}/payload/hbr"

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

python3 - "$VERSION" "$APP_ID" "$APP_DIR" "$IPK_PATH" <<'PY'
import io, json, os, stat, sys, tarfile, time
from pathlib import Path

version, app_id, app_dir_s, ipk_path_s = sys.argv[1:]
app_dir = Path(app_dir_s)
ipk_path = Path(ipk_path_s)
mtime = int(time.time())

AR_MAGIC = b"!<arch>\n"
EXPECTED_MEMBERS = ("debian-binary", "control.tar.gz", "data.tar.gz")

def make_tar_dir(arcname):
    info = tarfile.TarInfo(arcname)
    info.type = tarfile.DIRTYPE
    info.mode = 0o775
    info.uid = 0
    info.gid = 5000
    info.mtime = mtime
    return info

def add_bytes(tf, arcname, data, mode):
    info = tarfile.TarInfo(arcname)
    info.mode = mode
    info.uid = 0
    info.gid = 5000
    info.mtime = mtime
    info.size = len(data)
    tf.addfile(info, io.BytesIO(data))
    return len(data)

def ensure_dirs(tf, seen, rel):
    acc = "."
    for part in (p for p in rel.split("/") if p):
        acc = f"{acc}/{part}"
        arc = acc + "/"
        if arc not in seen:
            seen.add(arc)
            tf.addfile(make_tar_dir(arc))

def add_tree(tf, seen, src, dest_rel):
    total = 0
    ensure_dirs(tf, seen, dest_rel)
    for root, dirs, files in os.walk(src):
        dirs.sort()
        files.sort()
        sub = Path(root).relative_to(src)
        cur = dest_rel if str(sub) == "." else f"{dest_rel}/{sub.as_posix()}"
        ensure_dirs(tf, seen, cur)
        for name in files:
            fp = Path(root) / name
            data = fp.read_bytes()
            mode = 0o755 if (stat.S_IMODE(fp.stat().st_mode) & 0o111) else 0o644
            total += add_bytes(tf, f"./{cur}/{name}", data, mode)
    return total

def ar_member(name, data):
    hdr = f"{name:<16}{mtime:<12}{0:<6}{0:<6}{100644:<8}{len(data):<10}`\n".encode("ascii")
    assert len(hdr) == 60
    return hdr + data + (b"\n" if len(data) % 2 else b"")

data_buf = io.BytesIO()
seen = set()
with tarfile.open(fileobj=data_buf, mode="w:gz", format=tarfile.USTAR_FORMAT) as tf:
    total_bytes = add_tree(tf, seen, app_dir, f"usr/palm/applications/{app_id}")
    pkg_rel = f"usr/palm/packages/{app_id}"
    ensure_dirs(tf, seen, pkg_rel)
    pkg_info = (json.dumps({"id": app_id, "version": version, "app": app_id}, indent=2) + "\n").encode("utf-8")
    total_bytes += add_bytes(tf, f"./{pkg_rel}/packageinfo.json", pkg_info, 0o644)

control_txt = (
    f"Package: {app_id}\n"
    f"Version: {version}\n"
    "Section: misc\n"
    "Priority: optional\n"
    "Architecture: arm\n"
    f"Installed-Size: {total_bytes}\n"
    "Maintainer: vlad-sumkin\n"
    "Description: Russian Android TV-style Home launcher for rooted LG webOS TVs (Bolli YouTube, Litefin, Lampa/CUB).\n"
    "webOS-Package-Format-Version: 2\n"
    "webOS-Packager-Version: 1.0.0\n"
).encode("utf-8")

ctrl_buf = io.BytesIO()
with tarfile.open(fileobj=ctrl_buf, mode="w:gz", format=tarfile.USTAR_FORMAT) as tf:
    add_bytes(tf, "./control", control_txt, 0o644)

out = bytearray(AR_MAGIC)
out += ar_member("debian-binary", b"2.0\n")
out += ar_member("control.tar.gz", ctrl_buf.getvalue())
out += ar_member("data.tar.gz", data_buf.getvalue())
ipk_path.write_bytes(bytes(out))

# Verify webOS IPK container structure
raw = ipk_path.read_bytes()
assert raw.startswith(AR_MAGIC)
off, order, members = len(AR_MAGIC), [], {}
while off < len(raw):
    hdr = raw[off:off+60]
    assert len(hdr) == 60 and hdr[58:60] == b"`\n"
    nm = hdr[0:16].decode("ascii").rstrip()
    assert not nm.endswith("/"), f"GNU ar slash rejected by webOS: {nm}"
    sz = int(hdr[48:58].decode("ascii").strip())
    order.append(nm)
    members[nm] = raw[off+60:off+60+sz]
    off += 60 + sz + (sz % 2)
assert tuple(order) == EXPECTED_MEMBERS, f"Bad members: {order}"
assert members["debian-binary"] == b"2.0\n"
with tarfile.open(fileobj=io.BytesIO(members["data.tar.gz"]), mode="r:gz") as arc:
    for m in arc.getmembers():
        assert m.uid == 0 and m.gid == 5000, f"Bad uid/gid on {m.name}"
        if m.isdir():
            assert m.mode == 0o775, f"Bad dir mode on {m.name}: {oct(m.mode)}"
print(f"Verified webOS IPK container: {ipk_path} ({len(raw)} bytes)")
PY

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
