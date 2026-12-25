# Epistola 2.0

Client mail pour Linux, écrit en Rust avec GTK 4, Libadwaita et WebKitGTK.
Plusieurs comptes IMAP dans une seule boîte, tri automatique expliqué, lecture hors ligne.

![Epistola, thème clair](docs/clair.png)
![Epistola, thème sombre](docs/sombre.png)

Les captures montrent des messages inventés (`epistola --demo`).

Le [guide illustré](docs/aide.md) décrit chaque fonction. Les nouveautés sont dans le [changelog](CHANGELOG.md).

## Installer

Pour Ubuntu 24.04 et ses dérivées (Zorin OS 18, Linux Mint 22), sur PC 64 bits, télécharge le paquet `.deb` de la [dernière version](https://github.com/MrP1xel/Epistola-2-Linux/releases), puis, dans le dossier du téléchargement :

```sh
sudo apt install ./epistola2_*_amd64.deb
```

Il installe la commande `epistola2`, à côté de l'ancienne version si elle est présente.

## Compiler

Il faut Rust 1.93 ou plus récent, et les bibliothèques GTK 4.14, Libadwaita 1.5 et WebKitGTK 6.0.

```sh
# Ubuntu 24.04 et suivantes, Debian 13
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libwebkitgtk-6.0-dev

cargo install --locked --path crates/epistola-app
```

Pour l'avoir dans le menu des applications :

```sh
install -Dm644 data/io.github.mrp1xel.Epistola2.desktop -t ~/.local/share/applications
install -Dm644 data/icons/256x256/apps/io.github.mrp1xel.Epistola2.png -t ~/.local/share/icons/hicolor/256x256/apps
```

`epistola --demo` ouvre l'application avec de faux messages, sans toucher à tes données.

Pour Ubuntu 24.04 et ses dérivées, `packaging/deb.sh` fabrique un paquet `.deb` dans `target/deb`.

## Ajouter un compte

Le bouton « Ajouter » propose d'abord les comptes de messagerie déjà configurés dans les Comptes en ligne du bureau (Google, Microsoft, IMAP). Epistola s'y connecte sans recopier leurs identifiants. Les comptes Exchange, sans accès IMAP, ne peuvent pas être repris ainsi.

Pour les autres, il demande l'adresse, le mot de passe et les serveurs, puis vérifie la connexion avant d'enregistrer quoi que ce soit.
Sans passer par les Comptes en ligne, Gmail demande un [mot de passe d'application](https://myaccount.google.com/apppasswords).

Les mots de passe vont dans le trousseau du système (GNOME Keyring, KWallet), jamais dans un fichier.
Le courrier est dans `~/.local/share/epistola2` et `~/.cache/epistola2`.

## Ce qui marche

- Réception IMAP avec notification immédiate (IDLE), dossiers, étiquettes Gmail, envoi SMTP
- Toute la réception, ou triée en Principale, Transactions, Mises à jour et Promotions, avec les boîtes Colis et Factures. Le motif est écrit au-dessus du message, et « Changer » corrige le classement, une fois ou pour tous les mails de l'expéditeur.
- Désinscription des listes de diffusion en un clic, quand l'expéditeur la propose
- Suivi des colis dans la liste (« En livraison · Livraison aujourd'hui »), d'après les mails d'Amazon, Colissimo, Chronopost, Mondial Relay, DPD, UPS… Aucun transporteur n'est interrogé.
- Notification à chaque nouveau mail et nombre de non lus sur l'icône (docks d'Ubuntu, de Zorin OS et de KDE). Un réglage permet de continuer fenêtre fermée.
- Archiver, supprimer, déplacer, étiqueter, signaler et rappeler plus tard, avec annulation. Les actions faites hors ligne partent à la reconnexion.
- Recherche dans les messages téléchargés, avec un formulaire de filtres (expéditeur, dates, pièce jointe) ou au clavier : `from:claire has:attachment before:2026-12-01 -promo`. Les recherches utiles se gardent dans la colonne.
- Rédaction mise en forme : police, taille, couleurs, listes, citations, liens, images dans le texte et pièces jointes. Brouillons enregistrés tout seuls, annulation d'envoi pendant 5 secondes, envoi programmé (Epistola doit être ouvert à l'heure dite).
- Aperçu des images, des PDF et des textes joints sous le message, et « Tout enregistrer »
- Antivirus : avec `clamav-daemon`, les pièces jointes sont analysées sur la machine à leur téléchargement, avant ouverture et avant envoi. Les fichiers infectés sont bloqués et réunis dans « Menaces ». Même sans lui, Epistola signale les doubles extensions, les faux types, les macros, le JavaScript des PDF et les archives chiffrées.
- Dossiers et étiquettes : créer, renommer, supprimer, réordonner, masquer. Les doublons du type « Sent » et « Trash » rejoignent Envoyés et Corbeille.
- Sélection multiple avec actions groupées, glisser-déposer vers un dossier ou une étiquette, tri et filtres de la liste
- Logo de l'expéditeur dans la liste, pris sur son propre site. Un réglage permet de ne garder que ses initiales.
- Bandeau en haut du message si la société qui écrit a été victime d'une fuite de données, d'après le catalogue de [Have I Been Pwned](https://haveibeenpwned.com) (CC BY 4.0), téléchargé en entier : le site ne sait pas qui t'écrit
- Vidéos YouTube et cartes Google Maps affichées sous le message. `gstreamer1.0-libav` est nécessaire pour les vidéos. Les réglages permettent de ne les charger que sur demande.
- Images distantes bloquées par défaut, HTML nettoyé, scripts coupés
- Signatures : une globale ou une par compte, mise d'office dans le message, et changeable dans la fenêtre de rédaction
- Clic droit sur un compte : nom, couleur, image ou icône, signature et favoris. La vue « Toutes » montre quelle boîte a reçu chaque message.
- Raccourcis clavier : `Ctrl+?` donne la liste
- Aide illustrée dans l'application : `F1`

## Pas encore fait

- Connexion Google par navigateur (OAuth2)
- Paquet Flatpak
- Règles de tri personnalisées, carnet d'adresses CardDAV, chiffrement PGP

La synchronisation est testée sur un serveur Dovecot local. Elle n'a presque pas servi sur de vrais comptes : garde ton client habituel à côté pour les premiers essais.

## Code

| Crate | Rôle |
| --- | --- |
| `epistola-core` | Modèle, tri, analyse et composition des messages, sans réseau ni interface |
| `epistola-store` | Base SQLite, recherche plein texte, file d'actions |
| `epistola-sync` | IMAP, SMTP, trousseau |
| `epistola-app` | Interface |

```sh
cargo test                                          # rapide, sans réseau
cargo test -p epistola-sync -- --include-ignored    # demande dovecot-imapd et clamav-daemon
```

À chaque changement de code envoyé sur `main`, une [action GitHub](.github/workflows/release.yml) teste, construit le paquet et publie une release. Son numéro vient de `Cargo.toml`. S'il est déjà publié, un chiffre s'ajoute, comme `2.0.0-alpha.14.2`.

Licence GPL-3.0 ou ultérieure. Les icônes de comptes viennent de Material Design Icons (voir `data/icons/LICENCES.md`).
