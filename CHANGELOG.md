# Changelog

## 2.0.0-alpha.18 · 30 décembre 2026

- « Toujours pour cet expéditeur » et « Afficher » (images distantes) ne renvoient plus à la fin du message : la lecture reste au même endroit. Même correction pour les autres boutons du message, comme « Détails » ou l'aperçu d'une pièce jointe
- Un message s'ouvre toujours à son début, même si le précédent avait été défilé

## 2.0.0-alpha.17 · 28 décembre 2026

- Un double-clic sur un message de la liste l'ouvre dans une fenêtre indépendante, à la même apparence que la fenêtre de rédaction : cadre rouge cire, barre rouge en haut et contenu sur papier
- Le clic simple continue d'afficher le message dans le panneau de droite ; le panneau et sa séparation réglable restent en place
- Toutes les actions du message sont dans la barre rouge de la fenêtre : répondre, répondre à tous, transférer, archiver, corbeille, indésirable, signaler, lu / non lu, rappeler, déplacer, étiqueter, et un menu ⋮ pour les autres options (classement, VIP, version texte ou HTML, original, source, suppression définitive selon le dossier)
- Plusieurs fenêtres de lecture peuvent rester ouvertes en même temps à côté de la liste ; elles se mettent à jour avec l'antivirus, les pièces jointes, les logos et le thème sombre

## 2.0.0-alpha.16 · 25 décembre 2026

- Un bandeau en haut du message signale si la société qui écrit a été victime d'une fuite de données, d'après Have I Been Pwned
- Corrige les logos des sociétés, qui manquaient presque toujours : le nom du site était mal lu, ce qui pouvait même fermer Epistola
- Les logos sont cherchés à plus d'endroits du site, et de nouveau après une coupure du réseau
- Sans logo ni nom, l'expéditeur garde une pastille avec une silhouette

## 2.0.0-alpha.15 · 25 décembre 2026

- « À propos » cherche une version plus récente sur GitHub et peut l'installer en un clic
- `epistola2 --version` affiche la version, `epistola2 --check-update` cherche une mise à jour

## 2.0.0-alpha.14 · 24 décembre 2026

- Aide illustrée dans l'application (touche `F1`), avec une recherche
- Page « À propos » avec la version et les nouveautés
- Le bouton « ⋮ » d'un long message n'est plus recouvert par la barre de défilement
- La touche Échap ferme les fenêtres « Déplacer » et « Étiqueter »
- Les raccourcis clavier répondent encore après une fenêtre ouverte depuis un menu
- La suggestion d'adresse ne reste plus affichée devant l'objet

## 2.0.0-alpha.13 · 24 décembre 2026

- ClamAV 1.5 n'est plus pris pour un service arrêté

## 2.0.0-alpha.12 · 24 décembre 2026

- L'état de l'antivirus se met à jour tout seul, avec un bouton pour le démarrer

## 2.0.0-alpha.11 · 24 décembre 2026

- Antivirus local avec ClamAV : analyse à la réception, à l'ouverture et à l'envoi, quarantaine et boîte « Menaces »
- Avertissement pour les pièces jointes dangereuses, même sans antivirus

## 2.0.0-alpha.10 · 24 décembre 2026

- Images jointes WebP, BMP et TIFF affichées, photos remises à l'endroit
- Un message mis en forme prend toute sa hauteur

## 2.0.0-alpha.9 · 24 décembre 2026

- Filtres de recherche et recherches enregistrées
- Correction du classement, avec sa raison
- Désinscription, envoi programmé, gestion des dossiers
- Aperçu des pièces jointes et « Tout enregistrer »

## 2.0.0-alpha.8 · 24 décembre 2026

- Rédaction mise en forme, avec images dans le texte
- Sélection multiple, déplacement et glisser-déposer
- Tri et filtres de la liste, logos des expéditeurs

## 2.0.0-alpha.7 · 24 décembre 2026

- Fenêtre de rédaction à part et signatures
- Nom, couleur, image et favoris de chaque compte
- Nouvelle icône

## 2.0.0-alpha.6 · 24 décembre 2026

- Suivi des colis dans la liste
- Notification des nouveaux mails et badge sur l'icône

## 2.0.0-alpha.5 · 24 décembre 2026

- Ajout des comptes déjà configurés dans le bureau

## 2.0.0-alpha.4 · 24 décembre 2026

- La réception s'ouvre sur tous les messages

## 2.0.0-alpha.3 · 24 décembre 2026

- Les messages omis par le serveur sont redemandés
- Onglet « Tout »

## 2.0.0-alpha.2 · 24 décembre 2026

- Un message illisible ne bloque plus la synchronisation
- Archives et « Tous les messages »
- Vidéos YouTube et cartes Google Maps sous le message

## 2.0.0-alpha.1 · 24 décembre 2026

- Première version : plusieurs comptes, lecture hors ligne, classement automatique, recherche et envoi
