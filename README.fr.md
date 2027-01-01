<img src="assets/logo/logo.svg" width="96" alt="Logo d'ORBIT : un petit personnage blanc à deux yeux qui sort d'une vague bleue">

# ORBIT

*[English version](README.md)*

**Le centre de contrôle de ton PC Windows. Tout gravite autour de lui.**

ORBIT est un îlot gratuit pour Windows, écrit en Rust. Il se tient en haut de l'écran, se fait oublier, et s'ouvre sous la souris avec ta musique, tes notifications, tes fichiers, tes appels et tes agents de code. Il peut aussi apporter sa barre des tâches, son menu Démarrer, ses widgets de bureau et ses fonds animés.

![Six états de l'îlot ouvert : accueil, agent de code au travail, demande d'accord, notifications, appel en cours, appel entrant](docs/island.png)

## Ce qu'il fait

- **Îlot :** musique en cours, notifications, historique des copies, étagère à fichiers, réglages rapides, agenda et rappels, captures et films de l'écran. Il se cache en plein écran.
- **Win+V :** il cherche dans tout ce que tu as copié, et Entrée le colle là où tu écris.
- **Agents de code :** il suit Claude Code et Codex étape par étape. Tu peux autoriser ou refuser ce que demande Claude Code, mais « Autoriser » n'apparaît que si toute la demande est affichée. Quand il propose des choix, ils deviennent des boutons et ta réponse lui est renvoyée.
- **Appels :** répondre, couper le micro et raccrocher dans les apps d'appel du PC, comme Discord, WhatsApp ou Teams.
- **Widgets de bureau :** météo, horloges, charge du PC, tâches, photos, devises et d'autres.
- **Barre des tâches et menu Démarrer :** les siens, éteints tant que tu ne les allumes pas. Ceux de Windows reviennent quand ORBIT s'arrête ou plante.
- **Et aussi :** Alt+Tab avec les fenêtres en direct, fonds animés, une page pour échanger des fichiers avec ton téléphone, 18 thèmes, et des ambiances qui changent tout le style d'un clic.

L'interface est en français et en anglais, selon la langue de Windows.

![Widgets de bureau : météo, lune, soleil, vent, horloge mondiale, horloge à volets](docs/widgets.png)

![Widgets dans la barre des tâches](docs/taskbar.png)

*Les images montrent un contenu inventé.*

## Installer

Il faut Windows 11 et un processeur Intel ou AMD 64 bits. Windows 10 n'a pas été testé.

1. Télécharge le `.exe` dans les [releases](../../releases).
2. Ouvre-le. Le programme n'est pas signé, donc Windows peut d'abord afficher un avertissement.
3. ORBIT propose de s'installer pour ton compte, sans droits d'administrateur.

ORBIT peut te prévenir quand une nouvelle version sort, et se mettre à jour en un clic : il te le demande d'abord, une seule fois. Ouvrir toi-même une version plus récente le met aussi à jour. Il se désinstalle depuis ses réglages, page À propos, ou depuis ceux de Windows, comme toute app. Une seule option demande un administrateur : couper le menu Démarrer ou la recherche de Windows.

## Vie privée

Il n'y a ni compte, ni télémétrie, ni serveur à nous. Tes réglages restent dans `%APPDATA%\ilot`, et l'historique des copies y est chiffré pour ton compte Windows.

Une fonction n'utilise le réseau que si tu l'allumes ou la règles. Selon tes choix, ORBIT parle à LRCLIB (paroles), Open-Meteo (météo), Frankfurter et CoinGecko (cours), Alpha Vantage (bourse, avec ta clé), GitHub (nouvelles versions, activité), Bluesky, Mastodon, Twitch, YouTube, Cloudflare (test de débit), et aux agendas et sites que tu ajoutes.

## Compiler

Avec [Rust](https://rustup.rs) sous Windows :

```
cargo build --release
```

Depuis Linux, avec le paquet `mingw-w64` :

```
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu
```

`cargo test` lance les tests sur les deux. Lance le programme avec `--portable` pour l'essayer sans l'installer. Pour participer, lis [CONTRIBUTING.md](CONTRIBUTING.md).

## Licence

Copyright (C) 2026 Les auteurs d'ORBIT

ORBIT est un logiciel libre sous [licence publique générale GNU, version 3](LICENSE). Il est fourni sans aucune garantie. Les bibliothèques, polices et icônes qu'il utilise gardent leurs propres licences, listées dans [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).

ORBIT est un projet indépendant, inspiré d'autres îlots de bureau et écrit sans leur code, sauf une petite partie de [Smooth](https://github.com/fursonek/smooth), sous la même licence et citée dans [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt). Il n'est lié ni à eux, ni aux entreprises dont il utilise les apps et les services.
