# Lantern

Un lecteur pour ton serveur [Jellyfin](https://jellyfin.org), en deux applications :

- **Ordinateur** (Linux sous Wayland, Windows) : en Rust, avec GPUI pour l'interface et libmpv pour la lecture.
- **Android TV / Google TV** : en Kotlin, avec Jetpack Compose et la même libmpv.

L'interface est disponible en français et en anglais. L'application pour ordinateur lit aussi les fichiers locaux, sans serveur, et permet le téléchargement hors-ligne.

## Ce que Lantern sait faire

**Catalogue**
- Accueil avec « Reprendre », « À suivre » et « Favoris », bibliothèques, playlists, collections et recherche (titres, acteurs, réalisateurs, ainsi que répliques de sous-titres avec lecture directe au bon passage via le plugin serveur `Lantern.Server`).
- Bibliothèques triées par nom, date d'ajout, année, note, durée ou au hasard, avec panneau « Filtres » unifié (non vus, favoris, 4K, HDR, note minimale, décennie/année et multi-genres).
- Fiches des films et des séries : choix de version, actions par épisode, favoris, sagas/collections, distribution, titres similaires, bande-annonce, informations techniques.
- Page d'un acteur, avec tous ses titres présents sur le serveur.
- Catalogue tenu à jour en direct : un ajout ou une lecture sur un autre appareil apparaît sans recharger.
- Plusieurs comptes (avec avatars), sur un ou plusieurs serveurs, sans se déconnecter.
- Connexion par Quick Connect ou par mot de passe, serveur trouvé tout seul sur le réseau local.
- Vérification de mise à jour (GitHub Releases) dans « À propos ».

**Lecture**
- Lecture directe du fichier d'origine, ou transcodage par le serveur si une qualité plus basse est choisie.
- Choix de la langue et des sous-titres (français, anglais, japonais, espagnol, allemand, italien, portugais, coréen, originale ; incrustation serveur des sous-titres image en transcodage), réglages du son (dialogues, mode nuit, normalisation, passthrough HDMI, vitesse, volume).
- Aperçus et chapitres sur la barre de progression, saut des génériques, écran « Épisode suivant » avec compte à rebours.
- **SyncPlay** : regarder ensemble dans un groupe synchronisé entre appareils (avec événements de groupe et réactions rapides lorsque le plugin serveur `Lantern.Server` est installé).
- Pilotage à distance depuis Jellyfin Web ou l'application mobile : lancer un titre, pause, avance, arrêt, épisode suivant.
- Sur ordinateur : téléchargement et lecture hors-ligne (avec synchronisation de la progression au retour en ligne), agrandissement de l'image par shaders (Anime4K, FSRCNNX) réglable par catégorie, aide et personnalisation des raccourcis clavier.

Les bandes-annonces s'ouvrent dans YouTube : le navigateur sur ordinateur, l'application YouTube sur la TV.

### Limite connue : l'accueil de Google TV

Lantern transmet ses titres en cours à la rangée « Continuer à regarder » du système, par l'interface
prévue par Android. Sur le Google TV testé, les titres sont bien enregistrés mais l'accueil ne les
affiche pas. Il semble réservé à certaines applications ; la documentation de Google ne le précise pas.
L'affichage sur un accueil Android TV classique n'a pas été vérifié.

## Compiler

### Linux

Il faut Rust (édition 2024), une session Wayland et libmpv : `mpv-devel` sous Fedora, `libmpv-dev` sous
Debian et Ubuntu.

```sh
cargo run --release
```

Au premier lancement, Lantern ajoute son icône et son lanceur dans `~/.local/share`.

### Windows (depuis Linux)

Il faut `rustup`, `curl`, `tar`, `7z` et `wine` (pour compiler les shaders Direct3D avec le `fxc.exe` de Microsoft). Le reste est téléchargé dans `target/`.

```sh
scripts/build-windows.sh
```

Copie ensuite tout le dossier `target/windows-dist/Lantern/` sur le PC et lance `lantern.exe`.

### Android TV

Il faut un JDK 17 ou plus récent, `curl` et `unzip`. Le script télécharge le SDK Android dans `target/`
et en accepte les licences.

```sh
scripts/build-android.sh
adb connect <adresse de la TV>
adb install -r target/android-dist/Lantern-tv.apk
```

Le mode développeur et le débogage doivent être activés sur la TV.

Pour activer le passthrough Dolby / DTS (envoi direct à un ampli ou une barre de son via HDMI) ainsi
que les filtres audio ffmpeg (normalisation du volume, renfort des dialogues, mode nuit sans mixage
stéréo), lance d'abord :

```sh
scripts/build-android-ffmpeg.sh
scripts/build-android.sh
```

Sans cette première étape, l'APK fonctionne normalement mais le son reste décodé par l'appareil.
Même avec les bibliothèques FFmpeg embarquées, le passthrough HDMI est désactivé par défaut (à activer
dans *Réglages → Son* si le volume est géré par la TV ou l'ampli).

#### Signature de l'APK (release publique)

Par défaut, `assembleRelease` utilise la clé debug locale pour le sideloading personnel. Pour
produire un APK distribuable avec une clé stable entre machines et mises à jour, crée un keystore
(hors du dépôt) puis configure soit `android/keystore.properties` (ignoré par git) :

```properties
storeFile=/chemin/vers/lantern-release.jks
storePassword=...
keyAlias=lantern
keyPassword=...
```

soit les variables d'environnement `LANTERN_KEYSTORE_FILE`, `LANTERN_KEYSTORE_PASSWORD`,
`LANTERN_KEY_ALIAS` et `LANTERN_KEY_PASSWORD`.

### Plugin serveur Jellyfin (`Lantern.Server`)

Optionnel. Il débloque la recherche par répliques (indexation des sous-titres de la bibliothèque) et
les événements/réactions SyncPlay (« qui a mis en pause ? », réactions rapides). L'indexation ménage
les disques : lecture limitée à 30 Mo/s et pause pendant les lectures, réglables dans la page du plugin.

#### Depuis le tableau de bord Jellyfin

Le plugin demande Jellyfin 12.4 ou plus récent.

1. Dans **Tableau de bord → Plugins → Gérer les dépôts** (*Repositories*), ajoute ce dépôt :

   ```
   https://raw.githubusercontent.com/Sebastien-Moraz/Lantern/master/manifest.json
   ```

2. Installe **Lantern** depuis le catalogue, puis redémarre Jellyfin.

Jellyfin installe ensuite les nouvelles versions lui-même ; elles prennent effet au redémarrage suivant.

Le serveur Jellyfin télécharge sans s'identifier : le dépôt GitHub et ses releases doivent être
publics. Une version apparaît dans le catalogue une fois sa release publiée.

#### À la main

Il faut `curl` et `zip` (le SDK .NET 10 est téléchargé une fois dans `target/`).

```sh
scripts/build-plugin.sh
```

Extrais ensuite `target/plugin-dist/Lantern.Server-<version>.zip` dans
`<dossier de données Jellyfin>/plugins/Lantern_<version>/` puis redémarre Jellyfin.

#### Publier une version

Augmente le numéro dans `server-plugin/Lantern.Server/Lantern.Server.csproj` (`Version`,
`AssemblyVersion`) et dans `server-plugin/meta.json` (`version`, `changelog`), puis pousse un tag
`v*`. Le workflow de release joint le zip à la release et ajoute la version, avec son empreinte MD5,
à `manifest.json` sur `master`.

### Paquets (AppImage, Flatpak, installateur Windows)

- **AppImage (Linux)** : `scripts/build-appimage.sh` produit `target/appimage-dist/Lantern-<version>-x86_64.AppImage`.
- **Flatpak (Linux)** : manifeste et métadonnées dans `packaging/flatpak/`.
- **Installateur Windows** : si `iscc` (Inno Setup) est installé, `scripts/build-windows.sh` génère aussi l'installateur depuis `packaging/windows/lantern.iss`.

## Raccourcis clavier (personnalisables dans Préférences)

| Touche | Action |
|---|---|
| `Espace`, `K` | Lecture / pause |
| `←` `→` | Reculer / avancer de 5 s |
| `J` `L` | Reculer / avancer de 10 s |
| `↑` `↓` | Volume |
| `M` | Couper le son |
| `F`, `F11` | Plein écran |
| `C` | Sous-titres suivants |
| `S` | Passer le générique |
| `Page préc.` `Page suiv.`, `[` `]` | Chapitre précédent / suivant |
| `I` | Statistiques de lecture |
| `?`, `F1` | Aide des raccourcis clavier |
| `<` `>` | Ralentir / accélérer la lecture (fixe) |
| `0`–`9` | Aller à 0–90 % de la vidéo (fixe) |
| `Échap` | Fermer le menu, quitter le plein écran ou revenir en arrière (fixe) |
| `Retour arrière`, `Ctrl+W` | Fermer la vidéo |
| `Q`, `Ctrl+Q` | Quitter |

## Tests

```sh
cargo test                                      # ordinateur
cd android && ./gradlew testDebugUnitTest       # Android, sans TV ni serveur
scripts/build-plugin.sh                         # plugin serveur (.NET, compile et lance les tests)
```

Les tests Android ont besoin du SDK : lance d'abord `scripts/build-android.sh`.

## Où sont les données

Sous Linux, les comptes, les préférences et les fichiers récents sont dans `~/.local/state/lantern/`,
le cache d'images dans `~/.cache/lantern/` et les téléchargements hors-ligne dans
`~/.local/share/lantern/offline/` (sous Windows : `%APPDATA%\Lantern` et `%LOCALAPPDATA%\Lantern`).
`jellyfin.json` et `accounts.json` contiennent les jetons de connexion : ne les partage pas.

## Organisation du code

| Dossier | Contenu |
|---|---|
| `src/browse` | Catalogue, fiches, comptes, SyncPlay, hors-ligne et préférences |
| `src/jellyfin` | Échanges avec le serveur, images, comptes, SyncPlay |
| `src/player`, `src/mpv` | Lecteur et liaison avec libmpv |
| `android/` | Application Android TV |
| `server-plugin/` | Plugin serveur Jellyfin (`Lantern.Server`, C# / .NET) |
| `shaders/` | Shaders intégrés au programme |
| `packaging/`, `scripts/` | Empaquetage (AppImage, Flatpak, Windows) et scripts de compilation |
| `patches/` | Copie modifiée du moteur de rendu Direct3D 11 de GPUI (voir [patches/README.md](patches/README.md)) |

## Crédits

- Shaders Anime4K (bloc97), FSRCNNX et KrigBilateral (igv) : voir [shaders/LICENCES.md](shaders/LICENCES.md).
- Mesures de tête KEMAR, W. G. Gardner et K. D. Martin, MIT Media Lab : voir [assets/audio/README.md](assets/audio/README.md).
- Police Figtree, sous licence OFL : voir [assets/fonts/OFL.txt](assets/fonts/OFL.txt).

Lantern est un projet indépendant, sans lien avec Jellyfin. Le code propre à Lantern est publié sous
licence [PolyForm Noncommercial 1.0.0](LICENSE) (utilisation, modification et redistribution autorisées
à des fins non commerciales uniquement). Les bibliothèques FFmpeg optionnelles compilées par
`scripts/build-android-ffmpeg.sh` sont sous GPLv3 et ne doivent pas être redistribuées sous des termes
plus restrictifs.
