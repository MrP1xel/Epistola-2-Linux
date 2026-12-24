#!/bin/sh
# Choisit la version à publier et l'écrit dans Cargo.toml et Cargo.lock.
# Celle de Cargo.toml sert si elle n'est pas encore publiée. Sinon un numéro s'ajoute :
# 2.0.0-alpha.14 donne 2.0.0-alpha.14.2, et 2.0.0 donne 2.0.1.
# Affiche la version ; le texte de la release va dans le fichier donné en argument.
set -eu
cd "$(dirname "$0")/.."
notes=$1
base=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
taken() { git rev-parse -q --verify "refs/tags/v$1" >/dev/null; }

version=$base
n=2
while taken "$version"; do
    case $base in
        *-*) version=$base.$n ;;
        *) version=${base%.*}.$((${base##*.} + n - 1)) ;;
    esac
    n=$((n + 1))
done
if [ "$version" != "$base" ]; then
    sed -i "s/^version = \"$base\"\$/version = \"$version\"/" Cargo.toml
    # Seulement les crates du projet : une dépendance peut porter le même numéro.
    sed -i "/^name = \"epistola-/{n;s/^version = \"$base\"\$/version = \"$version\"/;}" Cargo.lock
fi

{
    if [ "$version" = "$base" ]; then
        awk -v v="$base" '/^## /{on = ($2 == v); next} on' CHANGELOG.md
    else
        previous=$(git describe --tags --abbrev=0 --match 'v*')
        git log --no-merges --format='- %s' "$previous..HEAD"
    fi
    cat <<END

## Installer

Pour Ubuntu 24.04 et ses dérivées (Zorin OS 18, Linux Mint 22), sur PC 64 bits. Télécharge le paquet \`.deb\` ci-dessous, puis, dans le dossier du téléchargement :

\`\`\`sh
sudo apt install ./epistola2_${version}_amd64.deb
\`\`\`

[Guide illustré](https://github.com/MrP1xel/Epistola-2-Linux/blob/main/docs/aide.md) · [Changelog](https://github.com/MrP1xel/Epistola-2-Linux/blob/main/CHANGELOG.md)
END
} > "$notes"
echo "$version"
