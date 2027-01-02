# <img src="src-tauri/icons/128x128.png" width="40" height="40" alt="" align="absmiddle"> RustCord

<!-- rustapps-community -->
[English](README.en.md) · [Site officiel](https://devnsanchez.github.io/RustApps/#RustCord) · [Discussions](https://github.com/devnsanchez/RustApps/discussions) · [Signaler un bug](https://github.com/devnsanchez/RustCord/issues/new?template=bug.md) · [Contribuer](CONTRIBUTING.md)
<!-- /rustapps-community -->

RustCord ouvre **Discord Web dans une application indépendante pour Windows**. Les menus en français et les réglages de partage sont intégrés. Vous pouvez choisir une fenêtre, régler la vidéo et limiter le son partagé à l’application sélectionnée.

[Réglages du partage](#réglages-vidéo-pendant-un-partage) · [Fenêtre et démarrage](#fenêtre-et-démarrage) · [Installation](#installation-et-mise-à-jour)

| Thème sombre | Thème clair |
|:---:|:---:|
| ![Choix de la résolution et du nombre d’images par seconde avant le partage en thème sombre](docs/apercus/partage-sombre.png) | ![Même sélecteur en thème clair avec 1080p et 60 images par seconde sélectionnés](docs/apercus/partage-clair.png) |

*Sélecteur vidéo de démonstration. Le réglage choisi est **1080p à 60 images par seconde**. La qualité reçue dépend de la connexion et des limites de Discord.*

Le partage natif nécessite Vencord et son extension WebScreenShare. Pendant le partage, **Ctrl + Maj + F8** permet de modifier la résolution ou la fréquence sans interrompre l’appel.

> Diffusion à revoir. Les [règles de Discord](https://discord.com/safety/platform-manipulation-policy-explainer) interdisent les modifications du client. La version du code peut différer des installateurs publiés. Vérifiez la signature de l’éditeur avant installation. [Sécurité](SECURITY.md) · [Données personnelles](PRIVACY.md)

Le sélecteur de partage propose **Applications** et **Écrans**. Choisissez une source, puis **Vidéo fluide** (720p à 60 images par seconde) pour un jeu ou **Texte net** (1080p à 30 images par seconde) pour un document. Les résolutions et les fréquences restent réglables séparément. Vérifiez le son avant de choisir **Go Live**.

Sur les cartes compatibles, RustCord réduit l’image sur le GPU avant son transfert vers le processeur. Pour une source 4K partagée en 1080p, chaque image BGRA transférée passe de 33,2 à 8,3 Mo. En cas d’incompatibilité, WebView2 redimensionne l’image. **Qualité du stream** permet de changer les réglages pendant la diffusion. **Ctrl + Maj + F8** affiche la vidéo envoyée et indique si le débit ou le processeur limite l’envoi.

La version 7.1.15 conserve les règles de sécurité du site dans WebView2 et retire le relais HTTP natif. Shelter est intégré à la compilation. RustCord vérifie la taille et l’empreinte des scripts et styles de Vencord et d’Equicord avant leur utilisation. Un fichier absent ou différent est ignoré. Une nouvelle version de RustCord est nécessaire pour changer ces références.

Les thèmes locaux restent disponibles. Les modules qui nécessitent les anciennes commandes réseau ou des ressources bloquées par Discord peuvent cesser de fonctionner. Installer uniquement des extensions et des modules locaux de confiance.

La version 7.1.14 réduit les copies en mémoire au démarrage et pendant le partage. Elle libère les tampons inutilisés après une baisse durable de résolution. Les badges d’appel et de partage conservent le logo de RustCord. Le sélecteur WebView respecte le refus du son enregistré. Les essais Windows de la version 7.1.14 couvrent l’installation et la migration. Ils ne valident ni les appels et le partage en conditions réelles ni la compatibilité avec les règles du service.

[Historique des versions Windows x64](https://github.com/devnsanchez/RustCord/releases/latest) · [Bibliothèque RustApps](https://github.com/devnsanchez/RustApps/releases/latest)

## Installation et mise à jour

1. Terminer l’appel ou le partage et quitter l’ancien client depuis son icône près de l’horloge.
2. Choisir **Installer** dans RustApps ou exécuter le programme d’installation Windows de la dernière publication. Windows 10 ou 11 x64 et une connexion Internet sont nécessaires. Le programme utilise Microsoft Edge WebView2 et propose son installation silencieuse si le composant manque.
3. Dans les paramètres de RustCord, ouvrir **Mises à jour → Mettre à jour**. Cette commande existe aussi dans la zone de notification. RustApps fournit l’assistant de mise à jour RustPilot. Sans cet assistant, utiliser le lien GitHub. Si **Me prévenir des mises à jour** est activé, RustPilot vérifie les publications GitHub au lancement puis toutes les six heures, même dans la zone de notification. Seule une nouvelle version stable de RustCord déclenche une proposition.
4. Après confirmation, RustPilot attend la fin de l’activité avant de remplacer le client. Si la session Discord reste impossible à vérifier, quitter normalement le client. Le redémarrage charge aussi la version disponible de Discord Web. La commande **Vérifier Discord** compare la version web chargée à la version publiée sur le canal stable.

Les profils, les comptes et les préférences restent dans leurs emplacements précédents. L’identifiant historique de notification et le protocole de connexion sont conservés pour les mises à niveau. Les composants de rendu, d’accessibilité et de sécurité de Microsoft WebView2 utilisent leurs propres processus. La distribution de RustCord ne nécessite aucun compagnon permanent.

## Fenêtre et démarrage

Le sélecteur de partage reprend les onglets, les couleurs et les contrôles de Discord en mode sombre ou clair. Des pictogrammes locaux remplacent les miniatures avant le consentement au partage. Les thèmes personnalisés de Discord gardent leurs propres couleurs.

Dans **Paramètres de RustCord → Fenêtre**, l’option **Fermer dans la zone de notification** laisse le client actif. Depuis l’icône près de l’horloge, choisissez **Ouvrir RustCord** ou **Quitter RustCord**. Si l’icône est indisponible, la fenêtre reste accessible dans la barre des tâches. Les fenêtres détachées se ferment normalement.

Dans **Démarrage**, l’option **Démarrer avec Windows** est indépendante du comportement de la croix. **Démarrer en mode réduit** s’applique à l’ouverture de session.

Le logo violet reste visible près de l’horloge. Le badge précise l’activité en cours.

| Disponible | Non lu | En appel | Micro coupé | Son coupé | Parole | Caméra | Partage |
|:---:|:---:|:---:|:---:|:---:|:---:|:---:|:---:|
| ![RustCord](src-tauri/icons/32x32.png) | ![Message non lu](src-tauri/icons/tray/unread.png) | ![En appel](src-tauri/icons/tray/connected.png) | ![Micro coupé](src-tauri/icons/tray/muted.png) | ![Son coupé](src-tauri/icons/tray/deafened.png) | ![En train de parler](src-tauri/icons/tray/speaking.png) | ![Caméra active](src-tauri/icons/tray/video.png) | ![Partage vidéo](src-tauri/icons/tray/streaming.png) |

## Réglages vidéo pendant un partage

Avec Vencord et son extension WebScreenShare activés, choisissez une source dans le sélecteur de RustCord. Pendant le partage natif, ouvrez **Qualité du stream → Régler la vidéo** ou utilisez **Ctrl + Maj + F8** pour modifier la résolution ou la fréquence sans relancer le partage. Le son reste sur la même piste. La cible de capture peut différer de la qualité reçue, selon le débit disponible et les limites de Discord.

Après la sélection de l’écran ou de la fenêtre, RustCord demande à Windows de retirer la bordure jaune. Si Windows demande une autorisation, acceptez-la pour masquer la bordure. Si Windows la refuse ou si une autre application impose la bordure sur la même source, celle-ci reste visible. Vous pouvez arrêter le partage depuis RustCord ou son icône près de l’horloge.

Pour une fenêtre, **Uniquement cette application** est actif à chaque nouvelle sélection. Seuls le processus sélectionné et ses sous-processus peuvent être audibles. Les autres fenêtres ou onglets du même processus peuvent donc être inclus. Si Windows refuse cet accès, si le processus disparaît ou si son identité change, le partage ne bascule jamais automatiquement sur le son du PC.

Pour un écran ou si vous désactivez cette limite, **Partager le son** peut inclure les autres applications audibles. **Exclure les voix Discord** est activé par défaut à chaque partage. RustCord récupère séparément le son des applications et écarte les clients Discord reconnus ainsi que le retour de RustMeeter. Vous continuez à entendre l’appel et votre micro reste inchangé.

Le filtre ignore les sons système et les sources que Windows ne peut pas attribuer à une application. Il ne sépare pas les voix déjà mélangées dans un jeu ou un navigateur. Si une application reste muette, vous pouvez désactiver le filtre avant de partager. Dans ce cas, le retour d’un mixeur peut retransmettre les voix.

## Construire

Installer Git, Rust stable pour Windows MSVC, les outils de compilation Visual Studio C++, Node 24, pnpm dans la version indiquée par package.json et PowerShell 7. Depuis la racine du dépôt, exécuter les commandes suivantes.

~~~powershell
pnpm install --frozen-lockfile
node scripts/rustcord-icons.mjs --check-tray
./packaging/Prepare-Shelter.ps1
npm run build:js
node --test "scripts/test-*.mjs" "src-tauri/injection/rustcord/test-*.cjs"
./packaging/Test-Installer.ps1
$env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=/builder"
cargo test --manifest-path src-tauri/Cargo.toml --release --locked
cargo build --manifest-path src-tauri/Cargo.toml --release --locked
./packaging/Check-Privacy.ps1 src-tauri/target/release/RustCord.exe
./packaging/Build-Installer.ps1
~~~

Le dossier de sortie est `dist`. Le programme NSIS accepte `/S` et n’ouvre aucune session. Il ne faut publier que le paquet vérifié. Chaque version modifie les numéros dans package.json, src-tauri/Cargo.toml, src-tauri/Cargo.lock et src-tauri/tauri.conf.json. La [construction Windows](.github/workflows/windows-update.yml) vérifie et diffuse la révision courante de main. Les sources du menu sont dans [injection/rustcord](src-tauri/injection/rustcord).

## Crédits

Version modifiée de [Dorion](https://github.com/SpikeHD/Dorion), sous [GNU GPL version 3](LICENSE). Voir [les modifications et mentions tierces](NOTICE.md).
