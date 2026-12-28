# Aide d'Epistola 2.0

Cette aide est la même que celle de l'application : touche `F1`, ou bouton « ? » en bas de la colonne de gauche.
Les captures montrent des messages inventés.

## Premiers pas

Epistola réunit plusieurs boîtes mail dans une seule fenêtre. À gauche, tes comptes et tes dossiers. Au milieu, la liste des messages. À droite, le message ouvert. Un double-clic sur un message l'ouvre aussi dans sa propre fenêtre, qui peut rester à côté.

![La fenêtre principale](aide/accueil.webp)

### Ajouter un compte

Clique sur **Ajouter**, en haut à gauche. Epistola propose d'abord les comptes déjà configurés dans les Comptes en ligne de ton bureau, sous « Déjà sur ce système » : un clic suffit, sans retaper de mot de passe.

Pour un autre compte, donne ton adresse et ton mot de passe. Les serveurs sont proposés d'après l'adresse, et tu peux les corriger. Epistola vérifie la connexion avant d'enregistrer.

![Ajouter un compte avec un mot de passe](aide/ajouter.webp)

### Gmail

Le plus simple est d'ajouter ton compte Google dans les Comptes en ligne du bureau, puis de le reprendre dans Epistola. Sinon, Gmail demande un [mot de passe d'application](https://myaccount.google.com/apppasswords), qui exige la validation en deux étapes.

### Comptes Exchange

Un compte Exchange n'est utilisable que si son serveur accepte IMAP et SMTP. Ajoute-le alors avec ses serveurs, comme un compte ordinaire.

### La première synchronisation

Les messages récents arrivent d'abord, puis Epistola remonte dans le passé. S'il en reste à télécharger, leur nombre s'affiche sous le nom du dossier.

## La fenêtre principale

### La barre d'outils

De gauche à droite : montrer ou cacher la colonne, relever le courrier, écrire, puis les actions sur le message choisi (supprimer, archiver, indésirable, déplacer, lu ou non lu, répondre, transférer, signaler, rappeler). La recherche est à droite.

### Les comptes

Les pastilles du haut choisissent le compte affiché. **Toutes** réunit toutes les boîtes, et chaque message porte alors l'image et le nom de la boîte qui l'a reçu. Le chiffre rouge compte les messages non lus.

### Les favoris

Ce sont les dossiers principaux : Boîte de réception, VIP, Signalés, Envoyés, Brouillons, Corbeille, Archives, Pourriel, Rappels et Tous les messages. Tu peux choisir ceux qui s'affichent, voir « Comptes ». Les autres restent dans « Autres dossiers », en bas de la colonne.

### Les boîtes intelligentes

Elles rassemblent des messages sans les déplacer : Aujourd'hui, Non lus, Colis, Factures et A CONSERVER. **Menaces** apparaît quand une pièce jointe infectée a été trouvée. Dessous viennent tes dossiers et étiquettes.

![Boîtes intelligentes, dossiers et étiquettes](aide/colonne.webp)

### Les onglets

**Tout** montre la réception entière. Principale, Transactions, Mises à jour et Promotions n'en montrent qu'une partie. Le chiffre sur un onglet compte ses non lus.

### Largeur des panneaux

Glisse la séparation entre la liste et le message pour changer leur largeur. Sans message ouvert, la liste occupe toute la place. Un double-clic sur un message l'ouvre dans une fenêtre à part, à la même apparence que la rédaction d'un mail.

### Thème sombre

Epistola suit le thème du système. Tu peux imposer le clair ou le sombre dans Réglages > Général.

![Le thème sombre](aide/sombre.webp)

## Lire un message

Clique sur un message dans la liste : il s'affiche à droite. Double-clique dessus pour l'ouvrir en entier dans une nouvelle fenêtre indépendante ; tu peux en ouvrir plusieurs à la fois. Dans cette fenêtre, les actions sont dans la barre rouge en haut : répondre, répondre à tous, transférer, archiver, supprimer, classer en pourriel, signaler, marquer non lu, rappeler, déplacer et étiqueter ; le menu ⋮ rassemble toutes les autres options. Tes réponses et celles de ton correspondant sont réunies : **Afficher le fil** montre les messages précédents.

![Un message ouvert](aide/lecture.webp)

### Détails

**Détails**, à côté des destinataires, montre les adresses complètes, le dossier et l'identifiant du message.

### Logo de la société

Le logo de la société qui écrit s'affiche à côté du message, dans la liste et dans le message ouvert. Il est pris sur son propre site. Sans logo, une pastille de couleur porte ses initiales. Un message que le serveur dit usurpé, ou classé en Pourriel, ne montre jamais le logo.

### Fuites de données

Un bandeau en haut du message signale si la société qui écrit a déjà été victime d'une fuite de données. **Détails** donne la date, le nombre de comptes et les données exposées. Cela ne veut pas dire que ton adresse y figure.

![Le bandeau d'une fuite de données](aide/fuite.webp)

Les fuites viennent du catalogue public [Have I Been Pwned](https://haveibeenpwned.com). Seules celles qui sont confirmées sont montrées, et la société est reconnue à son adresse mail. L'absence de bandeau ne garantit donc pas qu'il n'y a jamais eu de fuite.

### Autres actions

Le bouton « ⋮ » donne toutes les actions sur le message. Un clic droit dans la liste donne le même genre de menu.

![Le menu des actions](aide/menu.webp)

### Version texte, original et source

Pour un message mis en forme, ce menu propose aussi de lire la version texte. En thème sombre, « Voir l'original » rend au message ses vraies couleurs. « Afficher la source » montre le message brut.

### Images distantes

Les images hébergées sur un site sont bloquées, car elles peuvent signaler à l'expéditeur que tu as ouvert son mail. **Afficher** les charge une fois. **Toujours pour cet expéditeur** s'en souvient, et cela s'annule dans Réglages > Classement.

![Images bloquées et bouton de désinscription](aide/promo.webp)

### Se désinscrire

Le bouton **Se désinscrire** apparaît quand l'expéditeur le permet. Selon son choix, Epistola envoie la demande à son site, lui envoie un mail, ou ouvre sa page dans ton navigateur. Rien ne part avant ta confirmation.

### Vidéos YouTube et cartes Google Maps

Elles s'affichent sous le message, ce qui contacte YouTube ou Google. Pour les charger seulement quand tu le demandes, ou jamais, change « Vidéos YouTube et cartes » dans les réglages.

### Invitations

Quand un message contient un rendez-vous, un bandeau en donne la date. **Ajouter au calendrier** l'ouvre dans ton application d'agenda.

## Trier et ranger

### Archiver, supprimer, signaler

Survole un message dans la liste pour voir ses boutons rapides, ou utilise la barre d'outils. Archiver retire le message de la réception sans l'effacer. Supprimer le met dans la Corbeille. Signaler lui ajoute un drapeau et le range aussi dans Signalés.

### Annuler

Après une action, un message en bas de la fenêtre propose **Annuler**.

![Annuler un archivage](aide/annuler.webp)

### Sélectionner plusieurs messages

**Sélectionner**, au-dessus de la liste, affiche des cases à cocher. Les boutons du haut agissent alors sur tous les messages cochés. `Ctrl+A` sélectionne tout ce qui est affiché.

![Deux messages sélectionnés](aide/selection.webp)

### Déplacer

Le bouton **Déplacer** (ou la touche `M`) propose les dossiers du compte. Tape quelques lettres pour trouver le bon. Tu peux aussi glisser les messages vers un dossier de la colonne.

![Choisir un dossier](aide/deplacer.webp)

### Étiqueter

Un message n'est que dans un dossier, mais peut porter plusieurs étiquettes. La touche `L` les propose. Un nom nouveau crée l'étiquette.

![Choisir une étiquette](aide/etiqueter.webp)

### Rappeler plus tard

**Rappeler** (touche `S`) sort le message de la réception et le ramène à l'heure choisie. En attendant, il est dans Rappels.

![Choisir la date d'un rappel](aide/rappel.webp)

### Trier et filtrer la liste

Le premier bouton à droite de « Sélectionner » trie par date, expéditeur, objet ou taille, et rend la liste plus compacte. Le second ne garde que les non lus, les signalés ou les messages avec pièce jointe.

![Le menu de tri](aide/tri.webp)

### VIP

Ajoute un expéditeur aux VIP depuis le menu « ⋮ ». Ses messages sont réunis dans VIP et portent une étoile.

### Indésirables

**Indésirable** envoie le message dans le Pourriel. Dans ce dossier, les images restent bloquées, et **Pas un pourriel** remet le message en réception.

## Classement automatique

Epistola range chaque message reçu dans une catégorie : Principale, Transactions, Mises à jour ou Promotions. Tout se passe sur ton ordinateur, et rien ne disparaît de l'onglet **Tout**.

### Savoir pourquoi

La raison est écrite au-dessus du message, par exemple « Classé dans Promotions · Liste de diffusion ».

### Corriger

**Changer** propose les autres catégories. Active **S'en souvenir** pour classer de la même façon tous les mails de cet expéditeur.

![Changer la catégorie d'un message](aide/classer.webp)

### Oublier une règle

Les règles apprises sont dans Réglages > Classement. La corbeille à droite de chaque règle l'efface.

## Colis et factures

### Suivre un colis

Epistola lit les mails d'Amazon et des principaux transporteurs, dont Colissimo, Chronopost, Mondial Relay, DPD et UPS. L'étape de la livraison remplace alors le début du message dans la liste. Tous les mails d'un même colis montrent son état actuel.

![La boîte Colis](aide/colis.webp)

Ces informations viennent seulement de tes mails. Aucun transporteur n'est interrogé, donc l'état change quand un nouveau mail arrive.

### Retrouver ses factures

La boîte **Factures** réunit les factures et les reçus. Si l'un d'eux manque, ouvre le message, clique sur **Changer** et choisis « Transactions, boîte Factures ».

## Rechercher

Tape dans le champ en haut à droite, ou appuie sur `Ctrl+K`. La recherche porte sur les messages téléchargés, y compris leur texte.

![Résultat d'une recherche](aide/recherche.webp)

### Les filtres

Le bouton à droite du champ ouvre un formulaire : expéditeur, destinataire, objet, mots, période, pièce jointe, non lus, signalés.

![Les filtres de recherche](aide/filtres.webp)

### Enregistrer une recherche

**Enregistrer**, au-dessus des résultats, garde la recherche dans la colonne de gauche. Un clic droit dessus permet de la retirer.

### Au clavier

Les mêmes filtres s'écrivent dans le champ, et se combinent :

- `from:claire` ou `de:claire` : l'expéditeur. `to:` et `subject:` font de même pour le destinataire et l'objet.
- `has:attachment` : avec pièce jointe
- `is:unread`, `is:flagged`, `is:answered` : non lus, signalés, déjà répondus
- `before:2026-12-01`, `after:2026-11-01` : avant ou depuis une date
- `newer:7d`, `older:1y` : depuis sept jours, plus vieux qu'un an
- `larger:5M` : plus de 5 Mo
- `label:Commandes`, `account:perso` : une étiquette, un compte
- `-promo` : sans ce mot
- `(colis OR retour)` : l'un ou l'autre

## Écrire un message

**Nouveau** (`Ctrl+N`) ouvre une fenêtre à part. Tu peux la déplacer et continuer à lire tes mails à côté.

![La fenêtre de rédaction](aide/redaction.webp)

### Destinataires

Les adresses connues sont proposées dès deux lettres. `Entrée` accepte la proposition. **Cc Cci** affiche les champs de copie. Si tu as plusieurs comptes, « De » choisit celui qui envoie.

### Mise en forme

La barre donne la police, la taille, le gras, l'italique, le souligné, le barré, la couleur, le surlignage, les listes, l'alignement, les citations, les liens et les emojis. Le dernier bouton retire la mise en forme.

![Choisir une couleur](aide/couleur.webp)

### Images et fichiers

Colle une image avec `Ctrl+V`, ou glisse-la dans le texte. Clique dessus pour changer sa taille. Le trombone joint des fichiers, et un fichier glissé hors du texte est joint aussi.

### Brouillons

Le message est enregistré tout seul pendant que tu écris, et à la fermeture de la fenêtre. Tu le retrouves dans Brouillons : la touche `Entrée` le rouvre. La corbeille de la fenêtre le supprime.

### Répondre

Le champ sous un message sert aux réponses courtes. Ses trois points ouvrent la grande fenêtre, avec ce que tu as déjà écrit. `Ctrl+R` ouvre directement cette fenêtre, `Ctrl+Maj+R` répond à tous et `Ctrl+L` transfère.

### Annuler un envoi

Après **Envoyer**, tu as 5 secondes pour cliquer sur **Annuler**. Ce délai se règle jusqu'à 30 secondes.

### Programmer un envoi

L'icône à gauche d'« Envoyer » choisit la date et l'heure.

![Choisir l'heure d'envoi](aide/programmer.webp)

Les messages en attente sont dans **Envois programmés**, en bas de la colonne. Tu peux les modifier, les envoyer tout de suite ou les annuler.

![Les envois programmés](aide/programmes.webp)

Epistola doit être ouvert à l'heure prévue. Sinon, le message part à la prochaine ouverture.

## Signatures

Crée tes signatures dans Réglages > Signatures. La signature **Globale** sert à tous les comptes, sauf si tu en choisis une autre pour l'un d'eux.

![Les signatures](aide/signatures.webp)

Elle se place toute seule dans chaque nouveau message. Le menu en bas de la fenêtre de rédaction permet d'en prendre une autre, ou aucune.

## Pièces jointes

### Voir sans ouvrir

Les photos s'affichent en petit sous le message. L'œil ouvre un aperçu des images, des PDF et des textes, sans autre application.

![Photos jointes à un message](aide/photos.webp)

![Aperçu d'un PDF](aide/pdf.webp)

Les photos HEIC des iPhone n'ont pas encore d'aperçu.

### Ouvrir et enregistrer

Le dossier ouvre le fichier avec l'application prévue, la flèche l'enregistre. **Tout enregistrer** apparaît dès deux fichiers.

## Sécurité et antivirus

### Installer l'antivirus

Epistola utilise ClamAV, un antivirus libre qui travaille sur ton ordinateur. Aucun fichier n'est envoyé ailleurs. Il est facultatif et occupe environ 1,5 Go de mémoire. Pour l'installer sur Ubuntu et ses dérivées : `sudo apt install clamav-daemon`.

![État de l'antivirus](aide/securite.webp)

Réglages > Sécurité montre s'il est actif et la date de ses définitions. Tu peux y changer la taille maximale des fichiers analysés.

### Quand un fichier est analysé

À son téléchargement, avant de l'ouvrir ou de l'enregistrer, et avant de l'envoyer.

### Ce que disent les badges

- **Analysé, aucun virus connu** : ClamAV n'a rien trouvé. Un virus très récent peut lui échapper.
- **Analyse en cours** : le résultat arrive.
- **Non analysé** : ClamAV est absent ou arrêté, ou le fichier est trop gros. Le badge le précise, ou ouvre les réglages.
- **Menace détectée** : le fichier est infecté. Son ouverture et son enregistrement sont bloqués.

### Face à une menace

**Mettre en quarantaine** déplace le message dans le Pourriel, où le fichier reste bloqué. Tu peux aussi supprimer le message. « Ouvrir quand même » ne sert qu'aux fausses alertes, et demande une confirmation. La boîte **Menaces** réunit ces messages.

![Une menace détectée](aide/menace.webp)

### Fichiers suspects

Même sans ClamAV, Epistola avertit pour les programmes, les doubles extensions comme `facture.pdf.exe`, les fichiers dont le type ne correspond pas au nom, les macros, le JavaScript dans les PDF et les archives chiffrées. Il demande alors confirmation avant d'ouvrir le fichier.

## Dossiers et étiquettes

### Créer un dossier

Le premier bouton à droite de « Dossiers et étiquettes » crée un dossier dans le compte de ton choix. Chez Gmail, dossiers et étiquettes sont la même chose.

### Organiser

Le second bouton ouvre la liste complète. Tu peux y changer l'ordre, renommer, supprimer, ou masquer un dossier dans la colonne.

![Gérer les dossiers](aide/dossiers.webp)

Un clic droit sur un dossier de la colonne donne les mêmes actions.

![Le menu d'un dossier](aide/menu-dossier.webp)

### Attention à la suppression

Renommer ou supprimer un dossier agit aussi sur le serveur. Les messages d'un dossier supprimé vont dans la Corbeille. Chez Gmail, ils perdent seulement l'étiquette.

## Comptes

Un clic droit sur un compte ouvre ses paramètres.

### Nom, couleur et image

Change le nom affiché, celui que voient tes destinataires, la couleur et l'image. Tu peux prendre une icône, une illustration ou un fichier à toi.

![Les paramètres d'un compte](aide/compte.webp)

### Choisir ses favoris

L'onglet **Favoris** choisit les dossiers affichés en haut de la colonne. Désactive « Mêmes favoris pour tous les comptes » pour un choix propre à chaque compte.

![Les favoris d'un compte](aide/favoris.webp)

### Retirer un compte

« Retirer ce compte » est en bas de ses paramètres. Ses messages restent sur le serveur et disparaissent seulement d'Epistola.

## Notifications

### Nouveaux mails

Un message du bureau annonce chaque nouveau mail, et un clic dessus l'ouvre. Dans Réglages > Général, tu peux te limiter à l'onglet Principale et aux VIP, ou tout couper.

### Badge sur l'icône

L'icône d'Epistola affiche le nombre de messages non lus, si la barre de ton bureau gère ces badges. C'est le cas sur Ubuntu, Zorin OS et KDE.

### Fenêtre fermée

Par défaut, fermer la fenêtre quitte Epistola. Choisis « Continuer à relever » dans les réglages pour être prévenu quand même. `Ctrl+Q` quitte alors vraiment.

## Réglages

Ouvre-les avec le bouton en bas de la colonne, ou `Ctrl+,`.

![Réglages, page Général](aide/reglages.webp)

### Général

- **Comptes** : ajouter, retirer ou modifier un compte
- **Thème** : celui du système, clair ou sombre
- **Densité de la liste** : confortable ou compacte
- **Notifications** : toutes, Principale seulement, ou aucune
- **Délai pour annuler un envoi** : de 0 à 30 secondes
- **Quand la fenêtre est fermée** : quitter, ou continuer à relever
- **Vidéos YouTube et cartes** : affichées d'office, sur demande, ou jamais
- **Logos des expéditeurs** : les afficher contacte le site de l'expéditeur
- **Fuites de données des sociétés** : signalées ou non en haut des messages

![Suite de la page Général](aide/reglages2.webp)

### Les autres pages

- **Signatures** : les créer et choisir celle de chaque compte
- **Classement** : les règles apprises, et les expéditeurs dont les images s'affichent toujours
- **Synchronisation** : le nombre de messages présents ici et sur le serveur, dossier par dossier, et les actions que le serveur a refusées
- **Sécurité** : l'antivirus

## Hors ligne et vie privée

### Sans connexion

Les messages téléchargés restent lisibles. Ce que tu fais hors ligne, y compris les envois, part à la reconnexion.

### Où sont tes données

Le courrier est dans `~/.local/share/epistola2` et `~/.cache/epistola2`. Les mots de passe sont dans le trousseau du système, jamais dans un fichier d'Epistola.

### Ce qui sort de ton ordinateur

Epistola parle à tes serveurs de mail, et n'envoie aucune statistique. Il contacte d'autres sites dans ces cas : logos des expéditeurs, catalogue des fuites de données, vidéos et cartes, images que tu choisis d'afficher, désinscription que tu confirmes. Les trois premiers se coupent dans les réglages. Le catalogue des fuites est téléchargé en entier une fois par jour : son site ne sait pas qui t'écrit.

## Raccourcis clavier

Les raccourcis d'une seule lettre ne marchent pas pendant que tu écris dans un champ.

| Touche | Action |
| --- | --- |
| ↑ ↓ ou J K | Message suivant ou précédent |
| Entrée | Aller au message, ouvrir un brouillon |
| Ctrl+N | Nouveau message |
| Ctrl+Q | Quitter |
| Ctrl+R | Répondre |
| Ctrl+Maj+R | Répondre à tous |
| Ctrl+L | Transférer |
| E ou Ctrl+Maj+A | Archiver |
| Suppr | Corbeille |
| Maj+Suppr | Supprimer définitivement |
| F | Signaler |
| U | Lu / non lu |
| S | Rappeler |
| M | Déplacer |
| L | Étiqueter |
| Ctrl+K ou / | Rechercher |
| Ctrl+A | Tout sélectionner |
| Alt+0 | Toutes les boîtes |
| Alt+1 à Alt+9 | Un compte |
| F5 | Relever |
| F9 | Colonne de gauche |
| Ctrl+, | Réglages |
| F1 | Aide |
| Ctrl+? | Raccourcis clavier |
| Échap | Fermer la recherche ou la sélection |

Dans la fenêtre de rédaction, `Ctrl+Entrée` envoie et `Ctrl+W` ferme en gardant le brouillon.

## En cas de problème

### Il manque des messages

Vérifie que l'onglet **Tout** est choisi et qu'aucun filtre n'est actif. Regarde ensuite Réglages > Synchronisation : tu y verras si des messages restent à télécharger.

### Un envoi n'est pas parti

Il figure dans Réglages > Synchronisation, sous « Actions refusées », avec la raison donnée par le serveur. **Réessayer** le relance.

### Le mot de passe est refusé

Avec Gmail, il faut un mot de passe d'application, ou un compte ajouté dans les Comptes en ligne du bureau. Chez les autres, vérifie l'identifiant et les serveurs donnés par l'hébergeur.

### L'antivirus reste inactif

Après l'installation, ClamAV télécharge ses définitions, ce qui prend quelques minutes. Si Réglages > Sécurité indique ensuite que son service est arrêté, clique sur **Démarrer**.

### Une vidéo ne se lit pas

Il manque peut-être un module au système : `sudo apt install gstreamer1.0-libav`. Le lien « Ouvrir dans le navigateur » fonctionne dans tous les cas.

### Essayer sans risque

`epistola2 --demo` ouvre Epistola avec de faux messages, sans toucher à tes comptes.

### Signaler un problème

Décris ce que tu faisais sur la [page GitHub du projet](https://github.com/MrP1xel/Epistola-2-Linux/issues), avec le numéro de version affiché dans « À propos ». Cette page est publique : n'y mets ni mot de passe, ni message privé.
