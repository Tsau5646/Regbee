# Regbee

[English](README.md) · **Français**

Explorateur de registres **Modbus** open source, en Rust, pour Linux, macOS et Windows. Une fenêtre graphique pour explorer un appareil, une ligne de commande pour automatiser.

- **Trouver** des appareils : Modbus TCP, RTU sur TCP (passerelles), RTU série (RS-485 / USB).
- **Explorer** leur table : lecture des 4 zones (coils, discrete inputs, input registers, holding registers), décodage dans tous les formats et ordres d'octets, identification (FC 0x2B/0x0E).
- **Comparer, journaliser, exporter** : comparaison avant / après, journal des trames, rapports CSV / JSON / texte.
- **Écrire** (optionnel, verrouillé par défaut) : FC05 / FC06 / FC16, avec relecture et test réversible.
- Interface **bilingue** (français / anglais) et aide intégrée (`F1`).

> ⚠ Regbee lit par défaut. L'écriture est désactivée appareil par appareil et demande une confirmation explicite. **N'écris jamais sur un équipement en production** : teste sur un appareil de test ou sur le simulateur.

## Installation

Des exécutables sont publiés pour chaque version (onglet *Releases*). Pour compiler soi-même (Rust stable) :

```bash
cargo build --release                    # ligne de commande : target/release/regbee
cargo build --release --features gui     # + fenêtre : target/release/regbee-gui
```

Linux : la fenêtre nécessite `libxkbcommon-x11` et un pilote graphique (OpenGL / Vulkan). macOS : au premier lancement d'un exécutable non signé, clic droit › Ouvrir.

## S'entraîner sans matériel

```bash
./target/release/regbee sim              # appareil simulé sur 127.0.0.1:5020, esclave 1
./target/release/regbee-gui              # puis « ➕ Ajouter » : 127.0.0.1, port 5020
```

## La fenêtre

| Fonction | Où |
|---|---|
| Liste d'appareils, voyants (en ligne / hors ligne / détecté) | à gauche ; **Scanner** (réseau ou série) ou **Ajouter** |
| Table d'échange : saisie, import CSV, lecture de l'appareil, modèles | **➕ Ajouter des lignes** |
| Lecture unique ou vue en direct | **Lire une fois** (`⌘R`) · **Vue en direct** (`⌘L`) |
| Configuration validée + diagnostic de liaison | panneau **Configuration & état** |
| Formats : entiers 8 à 64 bits, float32/64, ASCII, hex ; 4 ordres d'octets ; coef. / décalage | colonnes Type, Taille, Ordre, Coef. |
| Groupes colorés, déplacement par glisser-déposer, modes Simplifié / Expert / Personnalisé | menu **Groupes**, poignée ⠿, barre de mode |
| Comparaison avant / après | ☆ puis **📌 Comparer** |
| Écriture protégée (mot de déverrouillage « Regbee ») | ✎ ou **🔒 Écriture** |
| Journal des trames | `⌘J` |
| Rapport CSV / JSON / texte | `⌘E` |
| Décodeur de trame hexa | menu **Outils** |
| Aide complète avec recherche | `F1` |

Les projets (appareils + tables) se sauvegardent automatiquement et s'exportent en JSON (Fichier › Enregistrer le projet sous…).

Format CSV importé (séparateur `;` `,` ou tabulation, en-tête facultatif) : `nom;zone;adresse;type;ordre;echelle;decalage;attendu;tolerance`. Les adresses Modicon (40001 = holding 0, 30001 = input 0, 10001 = discrete 0) sont converties.

## Ligne de commande

```bash
regbee scan net 192.168.1.0/24                                  # découverte réseau
regbee scan net 192.168.1.10-50 --units 1-247 --framing rtu-over-tcp
regbee ports                                                    # ports série
regbee scan serial --ports /dev/ttyUSB0 --bauds 9600,19200 --units 1-10
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 2000 -o rapport.json
regbee probe --serial /dev/ttyUSB0 --baud 19200 --parity even --unit 5 --format csv -o table.csv
regbee decode "00 01 00 00 00 07 11 03 04 42 F6 E9 79"          # décoder une trame
regbee decode "42 F6 E9 79" --format f32 --order abcd --expect 123.456 --tolerance 0.001
regbee verify plan.json --tcp 192.168.1.20 --unit 1             # code de sortie 1 si écart
```

`--address-base 1` : numérotation « comme un manuel » (le premier registre est le n° 1). Si les valeurs semblent décalées d'un cran, essaie l'autre choix.

## Sécurité

- Le scan et l'exploration sont **en lecture seule**. En ligne de commande l'écriture n'existe que derrière `--allow-write` (valeur restaurée ensuite).
- N'analyse que des réseaux dont tu as l'autorisation. Sur un vieil automate, utilise `--delay-ms`.
- Dans la fenêtre, tout échange (écritures comprises) apparaît dans le journal.

## Contribuer

Les issues et pull requests sont bienvenues. `cargo test --release` doit passer ; la CI compile aussi la fenêtre sur les trois systèmes.

## Licence

GPL-3.0-or-later : voir [LICENSE](LICENSE).
