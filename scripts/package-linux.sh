#!/usr/bin/env bash
# Build an unsigned Debian development package from this checkout.
set -euo pipefail
umask 022
cd "$(dirname "$0")/.."
arch=$(dpkg --print-architecture)
version=$(node -p 'require("./crates/vectocode-desktop/tauri.conf.json").version')
# Let package managers distinguish this preview from earlier dev1 installers.
version="${version}~dev2"
out=${1:-target/package}
release=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$out"
npm --prefix ui run build
cargo build --locked --release -p vectocode-desktop -p vectocode-server

stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
chmod 755 "$stage"
mkdir -p "$stage"/{DEBIAN,usr/share/vectocode/ui}
install -Dm755 "$release/vectocode-desktop" "$stage/usr/bin/vectocode-desktop"
install -Dm755 "$release/vectocode-server" "$stage/usr/lib/vectocode/vectocode-server"
# The standalone server needs its own UI, independent of the current directory.
cp -R ui/dist/. "$stage/usr/share/vectocode/ui/"
chmod -R a+rX "$stage/usr/share/vectocode/ui"
cat > "$stage/usr/bin/vectocode-server" <<'SERVER'
#!/bin/sh
resolved=$(/usr/bin/readlink -f -- "$0") || exit 1
prefix=${resolved%/bin/*}
export VECTOCODE_UI_DIR=${VECTOCODE_UI_DIR:-"$prefix/share/vectocode/ui"}
exec "$prefix/lib/vectocode/vectocode-server" "$@"
SERVER
chmod 755 "$stage/usr/bin/vectocode-server"
for size in 32x32 128x128; do
  install -Dm644 "crates/vectocode-desktop/icons/$size.png" "$stage/usr/share/icons/hicolor/$size/apps/vectocode.png"
done
install -Dm644 LICENSE "$stage/usr/share/doc/vectocode/copyright"
install -m644 docs/licenses/VectoCheck-MIT.txt "$stage/usr/share/doc/vectocode/"
install -m644 docs/platinum/licenses/{inter,geist-mono}.txt "$stage/usr/share/doc/vectocode/"
mkdir -p "$stage/usr/share/applications"
cat > "$stage/usr/share/applications/vectocode.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=VectoCode
Comment=Local coding workbench
Exec=vectocode-desktop
Icon=vectocode
Categories=Development;IDE;
Terminal=false
DESKTOP
cat > "$stage/DEBIAN/control" <<CONTROL
Package: vectocode
Version: $version
Section: devel
Priority: optional
Architecture: $arch
Maintainer: VectoCode Contributors
Installed-Size: $(du -sk "$stage/usr" | cut -f1)
Depends: libc6 (>= 2.38), libgcc-s1, libgtk-3-0t64, libwebkit2gtk-4.1-0, libayatana-appindicator3-1, libxdo3, libdbus-1-3, librsvg2-common, git
Recommends: python3, ffmpeg, poppler-utils, bubblewrap, libreoffice-writer, libreoffice-impress
Description: VectoCode desktop and local server
 Local coding workbench with project chat, review and voice controls.
 Speech models are optional and installed separately.
CONTROL
deb="$out/vectocode_${version}_${arch}.deb"
dpkg-deb --root-owner-group -Zxz -z4 --build "$stage" "$deb"
dpkg-deb --info "$deb"
sha256sum "$deb"
