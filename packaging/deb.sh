#!/bin/sh
# Construit target/deb/epistola2_<version>_<arch>.deb.
# Installé sous le nom « epistola2 », il cohabite avec l'ancien paquet « epistola ».
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked -p epistola-app

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1 | tr - '~')
arch=$(dpkg --print-architecture)
id=io.github.mrp1xel.Epistola2
out=target/deb
root=$out/debian/epistola2
rm -rf "$out"
mkdir -p "$root/DEBIAN"

install -Dm755 -s target/release/epistola "$root/usr/bin/epistola2"
for icon in data/icons/*x*/apps/$id.png; do
    install -Dm644 "$icon" "$root/usr/share/icons/hicolor/${icon#data/icons/}"
done
install -Dm644 LICENSE "$root/usr/share/doc/epistola2/copyright"
mkdir -p "$root/usr/share/applications"
sed -e 's/^Exec=.*/Exec=epistola2/' -e 's/^Name=.*/Name=Epistola 2.0/' data/$id.desktop > "$root/usr/share/applications/$id.desktop"

# dpkg-shlibdeps déduit les bibliothèques nécessaires, mais exige un debian/control.
printf 'Source: epistola2\n\nPackage: epistola2\nArchitecture: any\n' > "$out/debian/control"
depends=$(cd "$out" && dpkg-shlibdeps -O debian/epistola2/usr/bin/epistola2 | sed -n 's/^shlibs:Depends=//p')

cat > "$root/DEBIAN/control" <<EOF
Package: epistola2
Version: $version
Architecture: $arch
Section: mail
Priority: optional
Maintainer: MrP1xel <MrP1xel@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $depends, adwaita-icon-theme, librsvg2-common, ca-certificates, curl, policykit-1
Recommends: gnome-keyring | kwalletmanager, gnome-online-accounts, xdg-desktop-portal, gstreamer1.0-plugins-good, gstreamer1.0-libav
Suggests: clamav-daemon
Homepage: https://github.com/MrP1xel/Epistola-2-Linux
Description: Client mail Epistola 2.0
 Plusieurs comptes IMAP dans une seule boîte, tri automatique expliqué
 et lecture hors ligne.
EOF
dpkg-deb --build --root-owner-group "$root" "$out" >/dev/null
ls "$out"/*.deb
