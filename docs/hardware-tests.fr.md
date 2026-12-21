# Tester Regbee sur du matériel réel

*[English](hardware-tests.md)*

Les tests automatiques (`cargo test`) passent par le simulateur intégré et par des appareils simulés. Ils ne disent rien des appareils réels, qui ont leurs propres particularités : délais de réponse, numérotation décalée d'une unité, refus silencieux, écritures acceptées mais ignorées… Cette procédure sert à le vérifier, appareil par appareil, et à remplir le tableau « testé avec ».

## Avant de commencer

- **Appareil de test uniquement.** Pas d'équipement en service : une écriture peut démarrer un moteur, ouvrir une vanne ou changer une consigne.
- Garde la **notice Modbus** de l'appareil sous la main et choisis à l'avance :
  - un **registre holding sans effet** (consigne de test, registre libre, texte de repère…), d'abord un registre 16 bits, puis une valeur 32 bits (2 registres) pour FC16 ;
  - une **bobine (coil) sans effet**, si l'appareil en a.
- Note la version de Regbee (`regbee --version`) et le firmware de l'appareil.

## 1. Lecture

```bash
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 1000 -o lecture.json
```

Pour une liaison série : `--serial /dev/ttyUSB0 --baud 19200 --parity even`. Pour RTU over TCP : `--rtu-tcp hôte:port`.

À vérifier :
- les plages trouvées correspondent à la notice. Si tout est décalé d'une unité, recommence avec `--address-base 1` et note-le ;
- l'identification (FC2B) : si elle échoue avec l'exception 0x01, l'appareil ne la gère pas, ce qui n'est pas une erreur ;
- quelques valeurs connues (numéro de série, version, mesure affichée sur l'appareil) ont le bon format et le bon ordre d'octets.

## 2. Écriture (dans la fenêtre)

Dans la fenêtre, ajoute l'appareil et crée une ligne par registre choisi, puis active **Écriture** en haut de l'appareil. Pour chaque ligne, ouvre la fenêtre d'écriture et coche **Test réversible** : Regbee lit l'ancienne valeur, écrit, relit, puis remet l'ancienne valeur et la relit.

| Test | Ligne à créer | Fonction envoyée | Résultat attendu |
|---|---|---|---|
| FC05 | zone `coil` | Write Single Coil | toutes les étapes en vert |
| FC06 | zone `holding`, format `u16` | Write Single Register | toutes les étapes en vert |
| FC16 | zone `holding`, format `u32` ou `f32` | Write Multiple Registers | toutes les étapes en vert, valeur relue identique dans le bon ordre d'octets |

Le journal des échanges montre chaque trame. En cas d'échec, copie l'étape en rouge et les trames correspondantes.

Messages à surveiller :
- **« confirmation d'écriture incohérente »** : l'appareil a répondu, mais pas par l'écho prévu par la norme (FC05 et FC06 renvoient la requête à l'identique, FC16 l'adresse et la quantité). Note la trame reçue : c'est exactement ce qu'on cherche à savoir.
- **« Relecture : … au lieu de … »** : l'appareil a accepté l'écriture mais garde une autre valeur (bornes, arrondi, registre en lecture seule de fait).
- **exception 0x01 / 0x02 / 0x03** : fonction non gérée, adresse non inscriptible ou valeur refusée.

### Variante en ligne de commande

`probe --allow-write` fait un test réversible FC06 et FC05, mais sur le **premier** registre holding et la **première** bobine trouvés. Ne l'utilise que si tu sais que ces deux-là sont sans effet.

```bash
regbee probe --tcp 192.168.1.20 --unit 1 --max-address 100 --allow-write -o ecriture.json
```

Le test échoue (`⚠ VALEUR NON ÉCRITE`) si la valeur relue n'est pas celle écrite, et (`⚠ NON RESTAURÉ`) si l'ancienne valeur n'est pas revenue.

## 3. Consigner le résultat

Une ligne par appareil et par liaison. Résultat : ✅ fonctionne, ⚠️ fonctionne avec une réserve (à préciser), ❌ ne fonctionne pas, — non testé.

| Appareil (marque, modèle, firmware) | Liaison | Regbee | Lecture | FC05 | FC06 | FC16 | Remarques |
|---|---|---|---|---|---|---|---|
| *Exemple : Marque X, compteur Y, fw 1.2* | *RTU 19200 8E1* | *0.2.2* | ✅ | — | ✅ | ⚠️ | *`--address-base 1` ; FC16 refusé au-delà de 2 registres* |
