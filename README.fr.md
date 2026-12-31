# Regbee

[English](README.md) · **Français**

Explorateur de registres **Modbus** open source, en Rust, pour Linux, macOS et Windows. Une fenêtre graphique pour explorer un appareil, une ligne de commande pour automatiser.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/main-dark.fr.png">
  <img alt="Regbee : fenêtre principale, vue en direct et état de la liaison" src="docs/main-light.fr.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/raw-dark.fr.png">
  <img alt="Regbee : toutes les lectures des registres bruts d'une ligne" src="docs/raw-light.fr.png">
</picture>

## Pourquoi Regbee ?

Explorer un appareil Modbus inconnu, c'est souvent jongler entre un vieil outil Windows, quelques scripts à moitié finis et une calculatrice pour deviner l'ordre des octets. Regbee réunit tout dans un petit programme gratuit et multiplateforme :

- **Trouver et connecter** : Modbus TCP, RTU sur TCP (passerelles) et RTU série (RS-485 / USB), avec un assistant « Ajouter un appareil » pas à pas et des scans réseau / série.
- **Décoder en un clic** : clique sur la valeur brute d'une ligne pour voir les mêmes registres lus de toutes les façons (16/32/64 bits, signé / non signé / flottant, ASCII, tous les ordres d'octets), puis choisis la bonne.
- **Voir la santé de la liaison** : temps de réponse en direct (moyenne / max), taux de réussite sur les 20 dernières requêtes, alerte « liaison instable » et dernière erreur.
- **Réutiliser son travail** : import / export des tables en CSV, rapports horodatés (CSV, JSON, texte), rejeu d'un plan de lecture en ligne de commande.

> ⚠ Regbee lit par défaut. L'écriture est désactivée appareil par appareil et demande une confirmation explicite. **N'écris jamais sur un équipement en production** : utilise un appareil de test ou le simulateur. L'écriture (FC05 / FC06 / FC16) n'a pas encore été éprouvée sur du matériel réel.

## Installation

Télécharge le fichier de ton système sur la [page Releases](https://github.com/Tsau5646/Regbee/releases) :

| Système | Fichier | Comment |
|---|---|---|
| **macOS** 11 ou plus récent, Apple silicon et Intel | `Regbee-…-macos-universal.dmg` | Ouvre-le et fais glisser **Regbee** sur **Applications**. |
| **Windows** 10 / 11, 64 bits | `Regbee-…-windows-x64-setup.exe` | Lance-le : entrée dans le menu Démarrer, icône de bureau en option, désinstallation depuis Paramètres › Applications. Pas besoin des droits administrateur. |
| **Linux** Debian, Ubuntu, Mint… | `regbee_…_amd64.deb` | `sudo apt install ./regbee_…_amd64.deb` : Regbee apparaît dans le menu des applications. |
| **Linux** autres distributions | `Regbee-…-x86_64.AppImage` | Rends-le exécutable (`chmod +x Regbee-*.AppImage`), puis ouvre-le. |

Les archives `.tar.gz` / `.zip` contiennent toujours les exécutables seuls, `regbee-gui` (fenêtre) et `regbee` (ligne de commande), sans installation.

### Premier lancement

Regbee n'est pas encore signé avec un certificat payant Apple ou Microsoft : le système demande donc une confirmation, une seule fois.

- **macOS** : macOS indique d'abord qu'il ne peut pas vérifier Regbee. Ferme ce message, ouvre **Réglages Système › Confidentialité et sécurité**, descends jusqu'à **Sécurité** et clique sur **Ouvrir quand même** à côté de Regbee, puis confirme. (Jusqu'à macOS 14, clic droit sur Regbee › Ouvrir fonctionne aussi.) Dans un terminal, `xattr -dr com.apple.quarantine /Applications/Regbee.app` fait la même chose.
  La première fois que Regbee contacte un appareil de ton réseau, macOS demande d'autoriser l'accès au **réseau local** : clique sur **Autoriser**, sinon les appareils TCP restent injoignables (pour changer d'avis : Réglages Système › Confidentialité et sécurité › Réseau local).
- **Windows** : SmartScreen affiche « Windows a protégé votre ordinateur » : clique sur « Informations complémentaires » › « Exécuter quand même ».
- **Linux** : pour un port série (adaptateur USB RS-485), ajoute-toi au groupe `dialout` (`sudo usermod -aG dialout $USER`, puis reconnecte-toi). La fenêtre demande un pilote graphique (Vulkan ou OpenGL), présent sur tout bureau.

### Outil en ligne de commande

L'outil en ligne de commande `regbee` est livré avec l'application :

- **macOS** : `/Applications/Regbee.app/Contents/MacOS/regbee`. Pour taper simplement `regbee` : `sudo mkdir -p /usr/local/bin && sudo ln -s /Applications/Regbee.app/Contents/MacOS/regbee /usr/local/bin/regbee`.
- **Windows** : `regbee.exe`, dans le dossier d'installation (`%LOCALAPPDATA%\Programs\Regbee` par défaut).
- **Linux** (.deb) : `regbee` est déjà dans le `PATH`.

**macOS avec [Homebrew](https://brew.sh)**, autre possibilité (aucun avertissement au premier lancement : Homebrew compile Regbee sur ta machine, ce qui prend quelques minutes) :

```bash
brew tap Tsau5646/regbee
brew install Tsau5646/regbee/regbee
```

### À partir des sources

Avec Rust stable :

```bash
cargo build --release                    # ligne de commande : target/release/regbee
cargo build --release --features gui     # + fenêtre : target/release/regbee-gui
```

### Pour les équipes IT

Regbee est un logiciel libre (GPL-3.0-or-later). Ses exécutables **ne sont pas encore signés avec un certificat commercial** (sur macOS, seulement une signature ad hoc). Si vos postes n'exécutent que des logiciels approuvés :

- Chaque release contient un fichier `SHA256SUMS` avec les empreintes des exécutables, des installateurs et des archives. Calcule l'empreinte d'un fichier avec `shasum -a 256 <fichier>` (macOS/Linux) ou `Get-FileHash <fichier>` (Windows PowerShell) et compare-la à la ligne correspondante.
- Tu peux aussi relire le code et le compiler toi-même (`cargo build --release --features gui`, Rust stable), puis signer le résultat avec ton propre certificat interne.
- Pas de télémétrie ni de vérification de mise à jour : Regbee ne parle qu'aux appareils et ports série que tu lui indiques. L'exploration est en lecture seule (voir [Sécurité](#sécurité)).

## S'entraîner sans matériel

```bash
regbee sim              # appareil simulé sur 127.0.0.1:5020, esclave 1
```

Puis, dans la fenêtre de Regbee : **+ Ajouter**, Modbus TCP, `127.0.0.1`, port `5020`. (Où trouver `regbee` : voir [Outil en ligne de commande](#outil-en-ligne-de-commande).)

## La fenêtre

| Fonction | Où |
|---|---|
| Cartes d'appareils avec voyants (en ligne / hors ligne / trouvé) | à gauche ; **+ Ajouter** (assistant en 3 étapes), **Scanner** (réseau ou série) |
| Table d'échange : lignes à la main, import CSV, lecture de l'appareil, profils | **+ Ajouter des lignes** |
| Lecture unique ou vue en direct | **Lire une fois** (`⌘R`) · **Vue en direct** (`⌘L`) |
| Courbes : une par ligne, vue agrandie et export CSV (300 derniers points) | colonne **Tendance**, clic pour agrandir |
| Profils d'équipements : bibliothèque commune à tous les projets, import / export | **Outils** › Profils d'équipements |
| Réglages validés + état de la liaison (qualité sur les 20 dernières requêtes) | ligne sous le nom de l'appareil, qui ouvre le volet **Liaison** |
| Toutes les lectures des registres bruts (16/32/64 bits, tous les ordres, ASCII), en lisant jusqu'à 4 registres à partir de la ligne | clic sur une ligne : volet de droite |
| Des bits au lieu d'un nombre : tous, ou un seul bit par ligne | colonne **Bit** |
| Scan de la table d'un appareil, avec suggestion de flottants | **+ Ajouter des lignes** › Scanner la table de l'appareil |
| Formats : entiers 8–64 bits, float32/64, ASCII, hex ; 4 ordres d'octets (`ABCD` `CDAB` `BADC` `DCBA`) ; coefficient / décalage | colonnes Type, Taille, Ordre, Coef. |
| Groupes colorés, lignes déplaçables, modes Simple / Expert / Perso | menu **Groupes**, poignée ⠿, boutons au-dessus de la table (masquables : menu **Affichage**) |
| Comparaison avant / après | sélectionne des lignes, puis **Comparer avant / après** |
| Écriture protégée (mot de déverrouillage « Regbee ») | **Lecture seule**, en haut de l'appareil |
| Journal des trames | `⌘J` |
| Rapport CSV / JSON / texte, horodaté (UTC) | `⌘E` |
| Décodeur de trame hexa | menu **Outils** |
| Apparence du système (couleur d'accent, clair / sombre), ou claire / sombre fixe | menu **Affichage** |
| Aide complète avec recherche | `F1` |

Les projets (appareils + tables) sont enregistrés automatiquement et exportables en JSON (Fichier › Enregistrer le projet sous…).

Format d'import CSV (séparateur `;` `,` ou tabulation, en-tête facultatif) : `nom;zone;adresse;type;ordre;échelle;décalage` (les noms de colonnes anglais sont acceptés ; les anciennes colonnes `attendu` / `tolérance` sont ignorées). Les adresses Modicon (40001 = holding 0, 30001 = input 0, 10001 = discrete 0) sont converties.

## Ligne de commande

Choisis le scénario qui correspond à ton besoin.

**1 · Découvrir un bus inconnu**

```bash
regbee scan net 192.168.1.0/24                                  # découverte sur le réseau
regbee scan net 192.168.1.10-50 --units 1-247 --framing rtu-over-tcp
regbee ports                                                    # ports série
regbee scan serial --ports /dev/ttyUSB0 --bauds 9600,19200 --units 1-10
```

**2 · Cartographier la table d'un appareil et l'exporter**

```bash
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 2000 -o rapport.json
regbee probe --serial /dev/ttyUSB0 --baud 19200 --parity even --unit 5 --format csv -o table.csv
```

**3 · Décoder une trame capturée sur site**

```bash
regbee decode "00 01 00 00 00 07 11 03 04 42 F6 E9 79"          # décoder une trame
regbee decode "42 F6 E9 79" --format f32 --order abcd --expect 123.456 --tolerance 0.001   # code de sortie 1 si ça diffère
```

**4 · Rejouer un plan de lecture (test rapide / CI)**

`plan.json` liste les registres à lire. `verify` les lit tous et sort avec le code 1 si une lecture échoue :

```json
{
  "checks": [
    { "name": "Courant",  "zone": "holding", "address": 4, "format": "u16", "scale": 0.2, "unit": "A" },
    { "name": "Énergie",  "zone": "holding", "address": 6, "format": "u32", "order": "abcd" }
  ]
}
```

```bash
regbee verify plan.json --tcp 192.168.1.20 --unit 1
```

`verify` accepte aussi, à la place du plan, un profil d'équipement exporté depuis la fenêtre.

`--address-base 1` : numérotation « comme un manuel » (le premier registre porte le n° 1). Si les valeurs semblent décalées d'un cran, essaie l'autre choix. Les messages de la ligne de commande suivent la langue du système (français ou anglais).

## Sécurité

- Scanner et explorer sont **en lecture seule**. En ligne de commande, l'écriture n'existe que derrière `--allow-write` (la valeur est restaurée ensuite).
- Ne scanne que des réseaux que tu as le droit de scanner. Sur un vieil automate, utilise `--delay-ms`.
- Dans la fenêtre, chaque échange (écritures comprises) apparaît dans le journal.

## Feuille de route

- Profils d'équipements prêts à l'emploi (compteurs d'énergie, variateurs, régulateurs CVC), vérifiés sur le matériel.
- Exécutables macOS et Windows signés / notariés.

## Contribuer

Les issues et pull requests sont les bienvenues. `cargo test --release` doit passer ; la CI compile aussi la fenêtre sur les trois systèmes.

Tu as essayé Regbee sur un vrai appareil ? [docs/hardware-tests.fr.md](docs/hardware-tests.fr.md) donne une courte procédure de test en lecture et en écriture, et le tableau pour noter le résultat.

## Licence

GPL-3.0-or-later : voir [LICENSE](LICENSE).
