# ORBIT

Îlot gratuit pour Windows, en Rust, sous licence GPL-3.0.

## Règles

- Ne jamais lire, décompiler ni copier le code, les textes, les icônes ou les images d'une autre app. Seule exception : le code de Smooth (github.com/fursonek/smooth, GPL-3.0), cité en tête du fichier qui le reprend et dans `THIRD-PARTY-LICENSES.txt`. Le nom ou la marque d'une app concurrente n'apparaît jamais dans l'interface.
- Une bibliothèque, une police ou une image ajoutée ou mise à jour va avec sa licence dans `THIRD-PARTY-LICENSES.txt`, et doit être compatible avec la GPL-3.0.
- Code, identifiants et commentaires en anglais. Interface en français et en anglais.
- Le plus petit changement qui règle tout le problème. Pas de dépendance pour quelques lignes.
- Au repos, l'app ne fait rien : pas de scrutation quand Windows peut prévenir.

## Commandes

- Tests : `cargo test`
- Exécutable Windows depuis Linux : `cargo build --release --target x86_64-pc-windows-gnu` (paquet `mingw-w64`)
- Contrôle sur un PC : `orbit.exe --demo` ouvre et ferme l'îlot tout seul, puis écrit les temps d'image dans `%TEMP%\orbit.log` et des images dans `%TEMP%\orbit-N.bmp`
- `orbit.exe --diagnostic` écrit `%TEMP%\orbit-diagnostic.txt` ; `--software` dessine sans la carte graphique, pour essayer le secours

## Organisation

- `logic.rs` : calculs purs, testés sur toute plateforme
- `media.rs` : lecture en cours, sur son propre fil ; relance le service multimédia de Windows quand il ne répond plus ; `orbit.exe --probe-media` note 90 s quelle app l'îlot montrerait
- `music.rs`, `render/music.rs`, `sound.rs` : apps affichées, barre de progression, visualiseur et couleur de la pochette ; leur dessin ; le niveau du son, lu 25 fois par seconde seulement tant que le visualiseur se voit et que la musique joue
- `lyrics.rs` : paroles synchronisées (LRCLIB), sur leur propre fil, sans réseau tant que l'utilisateur ne les active pas
- `clipboard.rs` : historique du presse-papiers, épingles et extraits, sur son propre fil, chiffré sur le disque
- `paste.rs` : panneau de Win+V, chercher dans l'historique et coller là où on écrit ; `orbit.exe --probe-paste` l'enregistre en images dans `%TEMP%`, avec un contenu inventé, `--probe-paste show` l'essaie une minute sur le vrai historique
- `ocr.rs` : texte d'une image copiée, lu hors ligne par Windows, seulement à la demande
- `levels.rs`, `privacy.rs` : volume, luminosité, batterie, sortie audio et touches de verrouillage ; micro, caméra et capture en cours
- `notifications.rs` : notifications des autres apps, sur son propre fil ; `orbit.exe --probe-notifications` note dans le journal ce que Windows autorise
- `codes.rs` : le code de connexion d'une notification, repris de Smooth ; sa copie n'entre dans aucun historique
- `alerts.rs` : piles de l'onglet Alertes, message déplié, heure affichée
- `thumbs.rs` : aperçus des images copiées, des fichiers et icônes d'apps, sur leur propre fil, 3,6 Mo au plus
- `bubble.rs` : cache la bulle de volume de Windows pendant que l'îlot montre le volume ; éteint par défaut, limites en tête de fichier
- `shelf.rs` : fichiers posés sur l'îlot, glisser-déposer, surveillance des captures d'écran
- `render.rs`, `island.hlsl` : dessin ; `render/card.rs` : la carte ouverte, dans les coordonnées de `logic.rs` ; `render/probe.rs` : `orbit.exe --probe-looks`, chaque onglet et chaque thème en images avec un contenu inventé
- `widgets/` : widgets du bureau ; `skin.rs` leurs teintes, `art.rs` et `scenes.rs` leur dessin, `cards.rs` ce que disent les plus récents, `care.rs` la mémoire et les fichiers temporaires, seulement sur un clic ; `orbit.exe --probe-widgets save` les enregistre en images dans `%TEMP%`, avec un contenu inventé
- `taskbar/` : la barre des tâches ; `compact.rs` y dessine un widget du bureau en trois tailles et dit, sorte par sorte, si la barre le propose ; `center.rs` les notifications et le mois, ouverts par la date ; `orbit.exe --probe-bar` les enregistre en images dans `%TEMP%`, avec un contenu inventé, sans montrer la barre
- `wallpaper.rs`, `wallpaper.hlsl` : fond animé derrière les icônes, vidéo ou dessin ; `orbit.exe --probe-wallpaper <vidéo, rain, waves ou particles>` le montre 20 s
- `pick_app.rs` : fenêtre pour choisir l'app d'une place des Outils
- `fonts.rs`, `icons.rs`, `assets/fonts` : lettres et icônes libres, embarquées
- `build.rs`, `assets/logo` : le logo et l'icône du programme
- `look.rs` : thèmes et contraste des textes
- `ambience.rs` : ambiances, un choix qui habille l'îlot, la barre, les menus, les widgets et le fond ; les choix de l'utilisateur sont gardés à côté. Un nom d'ambiance ajouté à `--probe-bar`, `--probe-menu`, `--probe-quick` ou `--probe-widgets save fr` la met sur les images
- `rest.rs` : ce que l'îlot fermé montre au repos (heure, date, météo, batterie, processeur, événement, animal)
- `cover.rs` : îlot caché, réduit à une bande ou entier, selon le plein écran et l'app active
- `windows_search.rs` : le choix de couper la recherche de Windows (SearchHost), refait à chaque démarrage par les tâches de `windows_start.rs`
- `windows_start.rs` : coupe le menu Démarrer et la recherche de Windows par des tâches planifiées, autorisées une fois par un administrateur ; le garde (`taskbar/guard.rs`) les remet si ORBIT s'arrête ou plante
- `update.rs` : nouvelle version lue sur GitHub une fois par jour, si l'utilisateur a dit oui, et installée sur un clic ; l'adresse du dépôt est dans `REPO`. Une release a une étiquette `v0.6.0` et un seul `.exe`. `orbit.exe --probe-update` note la réponse de GitHub et enregistre les panneaux en images dans `%TEMP%`
- `phone_link.rs` : garde fermés Mobile connecté et ses programmes, sans rien changer dans Windows
- `diagnostic.rs` : fichier de diagnostic, sans donnée personnelle
- `config.rs` : réglages, profils, sauvegarde (`%APPDATA%\ilot\settings.json`)
- `settings.rs` : fenêtre de réglages, décrite par les modules
- `install.rs` : installation, mise à jour et désinstallation ; avec un argument quelconque (`--portable`), l'exe tourne sur place
- `app.rs` : fenêtres, souris, boucle principale
- `call_apps.rs` : appels des apps du PC (Discord, WhatsApp, Teams…) : sonnerie, micro, son, raccrocher, par les vrais boutons de l'app (UI Automation) ; `orbit.exe --probe-call-apps`, à lancer pendant un appel, note les boutons reconnus sans rien presser ; `--probe-call-apps ring`, à lancer avant que ça sonne, note 20 minutes ce que montrent les apps, sans aucun nom
- `agents.rs` : agents de code, par leurs hooks : branchement de Claude Code et de Codex, étapes, questions de Claude Code. Un clic n'autorise que ce qui est montré en entier. Ses questions à choix (`AskUserQuestion`) passent par le hook `PermissionRequest`, qui laisse sa fenêtre répondre aussi
- `claude_app.rs` : sessions cloud de Claude, lues dans la barre latérale de Claude Desktop (UI Automation, toutes les 5 s tant qu'il a une fenêtre) ; `orbit.exe --probe-claude-app` note ce qui est lu, sans les noms
- `face.rs` : les yeux de l'onglet des agents, calcul pur selon l'humeur et le temps ; dessinés dans `panes.rs`, seulement quand ils bougent
- `panes.rs` : onglets dessinés de l'îlot (accueil, sites, téléphone, appels, agents), en données simples ; la mesure du PC ne tourne que pendant qu'un carré de l'accueil la montre
- `home.rs` : ce que l'accueil peut montrer dans ses quatre carrés, et ce que fait son bouton du milieu
- `menu.rs` : les menus d'ORBIT, à la place de ceux de Windows ; `popup` attend le choix ; `orbit.exe --probe-menu` les enregistre en images dans `%TEMP%`, `--probe-menu show` en ouvre un sous la souris
- `tray_icon.rs` : l'icône d'ORBIT près de l'horloge ; son clic droit porte le menu général
- `panel.rs` : fenêtre dessinée hors de l'îlot (widgets, bandes, tiroirs), à créer sur le fil du module
- `explorer.rs` : l'explorateur choisi (Windows, Arke ou un autre) ; Arke cherche les fichiers par son interface publique, `arke.exe --api`
- `hub.rs`, `extras.rs` : relient les modules à l'îlot : lignes des onglets, menus, actions, sections de réglages
- Les autres fichiers sont un module chacun, décrit en tête de fichier
- `net.rs`, `json.rs`, `store.rs` : requêtes HTTP, JSON, fichiers de `%APPDATA%\ilot`

## Écrire un module

- Un fichier (ou un dossier) par module, qui tourne sur son propre fil : `X::start(…, notify)` le lance, `Drop` l'arrête et libère tout. Éteint, il ne charge rien.
- `notify` est appelé depuis le fil du module après un changement. L'état se lit par une méthode qui ne bloque pas : l'îlot l'appelle pendant qu'il dessine.
- Le calcul pur est séparé des appels Windows et testé sous Linux. Tout ce qui vient du réseau, d'un fichier ou d'une autre app est hostile : taille bornée, jamais de `unwrap`.
- `orbit.exe --probe-<module>` essaie le module seul sur un PC et écrit le résultat dans `%TEMP%\orbit.log`, sans donnée personnelle.
- Aucun appel réseau tant que l'utilisateur n'a pas activé la fonction.
