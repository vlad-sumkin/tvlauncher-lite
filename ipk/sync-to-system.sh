#!/bin/sh
set -eu

SRC_DIR=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
PAYLOAD="$SRC_DIR/payload"
DEST="/media/developer/tvlauncher"

if [ ! -f "$PAYLOAD/tvlauncher" ]; then
    echo "ERROR: payload/tvlauncher not found" >&2
    exit 1
fi

mkdir -p "$DEST/lib" "$DEST/hbr"

cp "$PAYLOAD/tvlauncher" "$DEST/tvlauncher.new"
chmod 755 "$DEST/tvlauncher.new"
mv "$DEST/tvlauncher.new" "$DEST/tvlauncher"

for f in takeover.sh boot.sh debloat.sh; do
    if [ -f "$PAYLOAD/$f" ]; then
        cp "$PAYLOAD/$f" "$DEST/$f"
        chmod 755 "$DEST/$f"
    fi
done

if [ -d "$PAYLOAD/lib" ]; then
    cp -f "$PAYLOAD"/lib/* "$DEST/lib/"
fi

if [ -d "$PAYLOAD/hbr" ]; then
    cp -f "$PAYLOAD"/hbr/* "$DEST/hbr/"
    chmod 755 "$DEST/hbr/"*.sh 2>/dev/null || true
fi

if [ -f "$PAYLOAD/VERSION" ]; then
    cp "$PAYLOAD/VERSION" "$DEST/.ipk-version"
fi

if grep -q ' /usr/bin/com.webos.app.home ' /proc/mounts 2>/dev/null; then
    sh "$DEST/takeover.sh" off >/dev/null 2>&1 || true
    sh "$DEST/takeover.sh" on >/dev/null 2>&1 || true
    echo "UPDATED_AND_RESTARTED"
else
    echo "UPDATED_INACTIVE"
fi
