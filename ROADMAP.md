# Fonctionnalités à faire (Roadmap)

Liste des fonctionnalités manquantes identifiées pour Lantern (ordinateur et Android TV), mises de côté pour de futures itérations.

## 1. Fonctionnalités Jellyfin (ordinateur & Android TV)

- **Favoris** : bouton favori sur les fiches (le champ `is_favorite` est déjà désérialisé), filtre « Favoris » en bibliothèque et/ou section dédiée.
- **Choix de version (`MediaSources` multiples)** : permettre de sélectionner une version lorsqu'un film possède plusieurs fichiers (ex. 4K / 1080p, Director's Cut / Theatrical) au lieu de prendre systématiquement `media_sources.first()`.
- **Actions par épisode sur la fiche série** : marquer un épisode individuel vu / non vu, ouvrir sa fiche détaillée ou le recommencer depuis le début sans lancer directement la lecture.
- **Chapitres** : marqueurs sur la barre de progression, liste des chapitres et saut chapitre précédent / suivant.
- **Sagas / Collections liées et Playlists** : affichage de la collection sur la fiche d'un film, accès et gestion des playlists (actuellement masquées de la navigation).
- **Recherche et filtres avancés** :
  - recherche par acteur / réalisateur depuis la barre de recherche ;
  - tri par note, durée ou aléatoire ;
  - filtres par année, note, résolution / HDR et sélection de plusieurs genres simultanément.
- **SyncPlay** : lecture synchronisée à plusieurs.
- **File d'attente à distance** : « Lire ensuite » et « Ajouter à la file » depuis un autre client Jellyfin (la lecture immédiate et les commandes de lecture sont déjà prises en charge).
- **Téléchargement / mode hors-ligne** : mise en cache locale de films ou d'épisodes.
- **Autres types de bibliothèques Jellyfin** : musique, TV en direct / DVR, photos, livres / livres audio.
- **Avatars utilisateurs** : afficher les images de profil Jellyfin à la place des simples initiales.

## 2. Fonctionnalités du lecteur vidéo

- **Décalage audio et sous-titres** (`audio-delay`, `sub-delay`) pour corriger une désynchronisation en cours de lecture.
- **Personnalisation des sous-titres** : taille, police, couleur, fond / contour, position verticale, et recherche / téléchargement de sous-titres via les plugins Jellyfin.
- **Zoom / recadrage et ratio d'aspect** : remplir un écran 21:9, forcer 4:3 ou 16:9.
- **Écran « Épisode suivant » avec compte à rebours** en fin d'épisode (au lieu d'un enchaînement immédiat à la fin du fichier).
- **File d'attente / lecture multi-fichiers locale** sur ordinateur (glisser-déposer plusieurs fichiers ou ouvrir un dossier complet).
- **Aide des raccourcis clavier** intégrée dans l'interface ordinateur (et personnalisation éventuelle).

## 3. Langues, plateformes et distribution

- **Internationalisation et langues préférées** : traduction de l'interface (actuellement uniquement en français) et ouverture des préférences audio / sous-titres au-delà de Français / Japonais / Anglais.
- **Nouvelles plateformes** : Linux sous X11, macOS, smartphones / tablettes Android et iOS.
- **Packaging et mises à jour** : vérification automatique des nouvelles versions et paquets de distribution (Flatpak, AppImage, installateur Windows).
