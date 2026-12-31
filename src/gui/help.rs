//! Help window: table of contents on the left (with search), topic on the right, bilingual.

use eframe::egui::{self, Color32, RichText};
use regbee::prefs::Lang;

fn red() -> Color32 {
    crate::style::bad()
}
fn orange() -> Color32 {
    crate::style::warn()
}
fn grey() -> Color32 {
    crate::style::mute()
}

/// A content block. Texts are given as (French, English).
enum B {
    P(&'static str, &'static str),
    H(&'static str, &'static str),
    Li(&'static str, &'static str),
    Code(&'static str),
    Tip(&'static str, &'static str),
    Warn(&'static str, &'static str),
    /// Term, French definition, English definition.
    Kv(&'static str, &'static str, &'static str),
    /// Shortcut table, provided by the app (it follows the OS).
    Keys,
}

struct Sec {
    id: &'static str,
    title: (&'static str, &'static str),
    blocks: &'static [B],
}

fn pick(lang: Lang, p: (&'static str, &'static str)) -> &'static str {
    match lang {
        Lang::Fr => p.0,
        Lang::En => p.1,
    }
}

#[derive(Default)]
pub struct HelpState {
    pub query: String,
    pub sel: usize,
    pub focus_search: bool,
}

const SECTIONS: &[Sec] = &[
    Sec {
        id: "start",
        title: ("Premiers pas", "Getting started"),
        blocks: &[
            B::P(
                "Regbee explore un appareil Modbus (automate, compteur, variateur…) et affiche ses registres sous forme d'un tableau lisible. Il lit par défaut : rien n'est jamais écrit dans un appareil sans que tu l'actives toi-même.",
                "Regbee explores a Modbus device (PLC, meter, drive…) and shows its registers as a readable table. It reads by default: nothing is ever written to a device unless you turn writing on yourself.",
            ),
            B::H("En quatre étapes", "In four steps"),
            B::Li("1. Ajoute un appareil : « + Ajouter » dans la liste de gauche, ou Fichier › Nouvel appareil.", "1. Add a device: “+ Add” in the left list, or File › New device."),
            B::Li("2. Remplis sa table : « + Ajouter des lignes » (saisie, fichier CSV, scan de l'appareil ou profil).", "2. Fill its table: “+ Add rows” (manual entry, CSV file, scanning the device, or a profile)."),
            B::Li("3. Lis les valeurs : « Lire une fois » ou la vue en direct.", "3. Read the values: “Read once” or the live view."),
            B::Li("4. Analyse : compare avant / après, regarde le journal, exporte un rapport.", "4. Analyse: compare before / after, look at the log, export a report."),
            B::Tip(
                "Tu n'as pas la documentation de ton automate ? Utilise « Scanner la table de l'appareil » dans « + Ajouter des lignes » : Regbee liste les adresses qui répondent et tu choisis lesquelles garder.",
                "No documentation for your PLC? Use “Scan the device table” in “+ Add rows”: Regbee lists the addresses that answer and you choose which ones to keep.",
            ),
            B::Tip(
                "Pas d'appareil sous la main ? L'outil en ligne de commande livré avec Regbee simule un appareil : « regbee sim » dans un terminal écoute sur 127.0.0.1:5020 (esclave 1) pour t'entraîner.",
                "No device at hand? The command-line tool shipped with Regbee simulates one: “regbee sim” in a terminal listens on 127.0.0.1:5020 (unit 1) so you can practise.",
            ),
        ],
    },
    Sec {
        id: "devices",
        title: ("Appareils et liaisons", "Devices and links"),
        blocks: &[
            B::P("Chaque appareil a une liaison. Trois types sont possibles :", "Each device has a link. Three types are available:"),
            B::Li("Modbus TCP : adresse IP, port (502 en général) et adresse esclave (« unit id », souvent 1).", "Modbus TCP: IP address, port (usually 502) and slave address (“unit id”, often 1)."),
            B::Li(
                "RTU sur TCP (passerelle) : une boîte (Moxa NPort, ioLogik…) relie un bus RS-485 au réseau. Indique l'IP et le port de la passerelle (souvent 4001), puis l'adresse esclave.",
                "RTU over TCP (gateway): a box (Moxa NPort, ioLogik…) links an RS-485 bus to the network. Give the gateway IP and port (often 4001), then the slave address.",
            ),
            B::Li(
                "Série RTU (RS-485 / USB) : choisis le port dans la liste (ou tape son nom, par exemple COM3 ou /dev/ttyUSB0), puis vitesse, parité et adresse esclave.",
                "Serial RTU (RS-485 / USB): pick the port in the list (or type its name, e.g. COM3 or /dev/ttyUSB0), then speed, parity and slave address.",
            ),
            B::H("Réglages usuels RS-485", "Usual RS-485 settings"),
            B::Code("9600 bauds · 8 bits · pas de parité · 1 bit d'arrêt   (8N1)\n19200 bauds · 8 bits · parité paire · 1 bit d'arrêt  (8E1)"),
            B::P(
                "L'adresse esclave va de 1 à 247. L'adresse 0 est la diffusion (broadcast) : aucun appareil ne répond, c'est normal.",
                "The slave address goes from 1 to 247. Address 0 is broadcast: no device answers, that is normal.",
            ),
            B::H("Scanner", "Scanning"),
            B::P(
                "« Scanner » (en haut de la liste) cherche des appareils : sur le réseau (plage d'IP comme 192.168.1.0/24, adresses esclaves à essayer) ou sur un port série (vitesses, parités, bits d'arrêt et adresses à essayer). Les appareils qui répondent s'affichent dans une liste : coche ceux qui t'intéressent, puis « Ajouter la sélection ». L'option « Lire aussi la table de chaque appareil trouvé » ajoute en plus les registres non nuls lus. Plus il y a de combinaisons, plus c'est long : ne coche que ce que tu connais.",
                "“Scan” (top of the list) looks for devices: on the network (an IP range such as 192.168.1.0/24, slave addresses to try) or on a serial port (speeds, parities, stop bits and addresses to try). Devices that answer are listed: tick the ones you want, then “Add the selection”. The option “Also read the table of each device found” also adds the non-zero registers read. The more combinations, the longer it takes: tick only what you know.",
            ),
            B::H("Réglages et état de la liaison", "Link settings and status"),
            B::P(
                "Clique sur la ligne sous le nom de l'appareil (petites cases hexagonales : une par échange récent) pour ouvrir le volet « Liaison ». Il vérifie tes réglages (✔ cohérent, ! à vérifier, ✘ à corriger) et mesure la liaison : temps de réponse, taux de réponses, erreurs, exceptions Modbus, reconnexions. « Remettre à zéro » repart de zéro après avoir corrigé un problème. « Modifier » ouvre les réglages, dont « Adresses » (commence à 0 ou à 1).",
                "Click the line under the device name (small hexagonal cells: one per recent exchange) to open the “Link” panel. It checks your settings (✔ consistent, ! to check, ✘ to fix) and measures the link: response time, answer rate, errors, Modbus exceptions, reconnections. “Reset” starts again from zero once you have fixed a problem. “Edit” opens the settings, including “Addresses” (starts at 0 or at 1).",
            ),
        ],
    },
    Sec {
        id: "table",
        title: ("Remplir la table d'échange", "Filling the exchange table"),
        blocks: &[
            B::P("« + Ajouter des lignes » propose quatre façons :", "“+ Add rows” offers four ways:"),
            B::Li("Une ligne manuelle : tu règles ensuite nom, zone, adresse, format, coefficient, décalage et unité directement dans le tableau.", "One manual row: then set name, zone, address, format, coefficient, offset and unit directly in the table."),
            B::Li("Importer un fichier CSV : un export Excel ou le tableau du constructeur (nom, zone, adresse, format, coefficient, décalage, unité). Les adresses déjà présentes sont ignorées.", "Import a CSV file: an Excel export or the manufacturer's table (name, zone, address, format, coefficient, offset, unit). Addresses already present are skipped."),
            B::Li("Scanner la table de l'appareil : pour un appareil sans documentation. Dans « Options d'affinage », règle la plage d'adresses, les zones, le nombre de lectures, la pause entre requêtes et la précision, puis « Lancer le scan » ; Pause et Arrêter restent disponibles, avec une barre de progression. Regbee liste ensuite chaque adresse lisible avec ses indices (● lisible dans une zone clairsemée, ● non nulle, ●● varie) ; les valeurs non nulles ou qui varient sont pré-cochées. Filtre, coche ce qui t'intéresse et ajoute seulement ces lignes. Astuce : fais bouger l'installation puis « Relire maintenant » : ce qui a changé ressort et se coche. Un indice n'est pas une preuve : une valeur fixe peut être une constante, une mesure stable ou un registre inutilisé. La colonne « Suggestion » signale les paires qui ressemblent à un flottant 32 bits : coche « Ajouter les flottants suggérés » pour en faire une seule ligne. Si ce qui répond ressemble à un profil officiel livré avec Regbee, il est proposé (aucun n'est encore livré).", "Scan the device table: for a device without documentation. In “Refine options”, set the address range, zones, number of reads, pause between requests and precision, then “Start the scan”; Pause and Stop stay available, with a progress bar. Regbee then lists every readable address with its clues (● readable in a sparse zone, ● non-zero, ●● changes); non-zero or changing values are pre-ticked. Filter, tick what you want and add only those rows. Tip: make the installation move, then “Read again now”: what changed stands out and gets ticked. A clue is not proof: a fixed value can be a constant, a stable measurement or an unused register. The “Suggestion” column points out pairs that read like a 32-bit float: tick “Add the suggested floats” to make each one a single row. If what answers looks like an official profile shipped with Regbee, it is offered (none is shipped yet)."),
            B::Li("Appliquer un profil : ajoute la table enregistrée pour un modèle d'appareil. Regbee annonce d'abord les lignes ajoutées et celles ignorées (même zone, adresse et format). Aucun profil constructeur n'est livré : vérifie un profil reçu avec la documentation de ton appareil avant d'écrire.", "Apply a profile: adds the table saved for a device model. Regbee first lists the rows added and those skipped (same zone, address and format). No manufacturer profile is shipped: check a profile you were given against your device's documentation before writing."),
            B::H("Profils d'équipements", "Device profiles"),
            B::P(
                "« Enregistrer cette table comme profil… » range la table (lignes et groupes) dans une bibliothèque commune à tous les projets, avec fabricant, modèle, firmware et source. Outils › Profils d'équipements : rechercher, appliquer, importer, exporter, supprimer. Les modèles d'un projet plus ancien y sont listés et peuvent être copiés dans la bibliothèque. En ligne de commande, « regbee verify » accepte aussi un fichier profil.",
                "“Save this table as a profile…” stores the table (rows and groups) in a library shared by every project, with manufacturer, model, firmware and source. Tools › Device profiles: search, apply, import, export, delete. The templates of an older project are listed there and can be copied to the library. On the command line, “regbee verify” also accepts a profile file.",
            ),
            B::H("Saisir une adresse", "Typing an address"),
            B::P(
                "Le mode de saisie se choisit dans Affichage › Adresses : Auto, Décimal, Hexadécimal ou Modicon. En Auto : « 0x01F4 » est lu en hexadécimal, « 40001 » ou « 400001 » (5 ou 6 chiffres) comme une adresse Modicon, le reste en décimal.",
                "The entry mode is chosen in View › Addresses: Auto, Decimal, Hexadecimal or Modicon. In Auto: “0x01F4” is read as hexadecimal, “40001” or “400001” (5 or 6 digits) as a Modicon address, anything else as decimal.",
            ),
            B::Code("0xxxx  Coils (bobines)       lecture FC01 · écriture FC05\n1xxxx  Discrete Inputs       lecture FC02\n3xxxx  Input Registers       lecture FC04\n4xxxx  Holding Registers     lecture FC03 · écriture FC06/FC16"),
            B::H("Numérotation à partir de 0 ou de 1", "Numbering from 0 or from 1"),
            B::P(
                "Certains manuels comptent les registres à partir de 0, d'autres à partir de 1 (Modicon : 40001 est le premier). Si tout est décalé d'un registre, change « Adresses » (Commence à 0 / Commence à 1) dans les réglages de la liaison. Le fichier du projet garde toujours l'adresse sur le fil.",
                "Some manuals count registers from 0, others from 1 (Modicon: 40001 is the first). If everything is shifted by one register, change “Addresses” (Starts at 0 / Starts at 1) in the link settings. The project file always keeps the wire address.",
            ),
        ],
    },
    Sec {
        id: "formats",
        title: ("Formats des valeurs", "Value formats"),
        blocks: &[
            B::P(
                "Un registre Modbus fait 16 bits. Pour lire un nombre, il faut dire son type, sa taille et l'ordre des octets : ce sont des listes déroulantes dans chaque ligne (colonnes Type, Taille, Ordre).",
                "A Modbus register is 16 bits. To read a number you must give its type, size and byte order: these are dropdowns on each row (Type, Size, Order columns).",
            ),
            B::Li("Type : Float (virgule flottante), Signed (entier signé) ou Unsigned (entier non signé).", "Type: Float (floating point), Signed (signed integer) or Unsigned (unsigned integer)."),
            B::Li("Taille : 8 bits (un octet, fort ou faible), 16 bits (1 registre), 32 bits (2 registres) ou 64 bits (4 registres).", "Size: 8 bits (one byte, high or low), 16 bits (1 register), 32 bits (2 registers) or 64 bits (4 registers)."),
            B::Li(
                "Ordre des octets : ABCD (standard Modbus), BADC (octets inversés), CDAB (mots inversés), DCBA (tout inversé). Un Float32 mal lu donne souvent des valeurs absurdes : essaie les autres ordres.",
                "Byte order: ABCD (Modbus standard), BADC (swapped bytes), CDAB (swapped words), DCBA (fully reversed). A misread Float32 often gives absurd values: try the other orders.",
            ),
            B::Li(
                "Bit : coche la case pour voir des bits au lieu d'un nombre. « tous » affiche chaque bit en case (vert = 1) ; « Bit 3 » ne suit que celui-là, ce qui permet une ligne par fonction. Écrire un bit seul relit le registre juste avant et conserve les autres.",
                "Bit: tick the box to see bits instead of a number. “all” shows each bit as a box (green = 1); “Bit 3” follows that one only, so you can have one row per function. Writing a single bit reads the register again first and keeps the others.",
            ),
            B::H("Valeur affichée", "Displayed value"),
            B::Code("valeur = brut × coefficient + décalage\nexemple : brut 215, coef. 0,1, décalage −10  →  11,5"),
            B::P(
                "La colonne « Brut » (modes Expert / Perso) montre les registres tels qu'ils sont arrivés, en hexadécimal. Pour les lire autrement, clique sur la ligne, dans n'importe quel mode : le volet de droite donne toutes leurs interprétations (16, 32, 64 bits, ASCII) et leurs bits ; un clic sur une interprétation l'applique à la ligne. Celles en gris sont peu vraisemblables pour une mesure : c'est une aide, pas une certitude. En vue en direct, le volet lit jusqu'à 4 registres à partir de la ligne ; sinon, utilise « Lire aussi les registres suivants ».",
                "The “Raw” column (Expert / Custom modes) shows the registers exactly as they arrived, in hexadecimal. To read them another way, click the row, in any mode: the panel on the right gives all their interpretations (16, 32, 64 bits, ASCII) and their bits; a click on an interpretation applies it to the row. The greyed ones are unlikely for a measurement: a hint, not a certainty. In the live view the panel reads up to 4 registers from the row; otherwise use “Also read the next registers”.",
            ),
            B::Tip("Exemple : les deux registres 4210 0000 en Float32 ABCD valent 36,0.", "Example: the two registers 4210 0000 as Float32 ABCD equal 36.0."),
            B::H("Décodeur de trame hexa", "Hex frame decoder"),
            B::P(
                "Outils › Décodeur de trame hexa. « Hexa → Décimal » : colle une trame (Modbus TCP, RTU avec CRC, ou simples octets) ou une valeur, choisis la taille, le type et l'ordre des octets, et compare avec une valeur attendue. « Décimal → Hexa » : tape une valeur pour voir les octets à chercher dans la trame. Les bits s'affichent en grille, cliquables pour une valeur seule. Un tableau montre aussi la valeur dans tous les formats et tous les ordres ; la case verte correspond à la valeur attendue.",
                "Tools › Hex frame decoder. “Hex → Decimal”: paste a frame (Modbus TCP, RTU with CRC, or plain bytes) or a value, choose the size, type and byte order, and compare with an expected value. “Decimal → Hex”: type a value to see the bytes to look for in the frame. The bits are shown as a grid, clickable for a single value. A grid also shows the value in every format and order; the green cell matches the expected value.",
            ),
        ],
    },
    Sec {
        id: "reading",
        title: ("Lecture et état des lignes", "Reading and row status"),
        blocks: &[
            B::P(
                "« Lire une fois » interroge l'appareil sélectionné. La vue en direct relit toutes les X secondes (réglable). Chaque échange est ajouté au journal.",
                "“Read once” polls the selected device. The live view reads again every X seconds (adjustable). Every exchange is added to the log.",
            ),
            B::Li("Une valeur sans marque : l'appareil a répondu.", "A value without a mark: the device answered."),
            B::Li("Hexagone rouge avec « refusée » ou « sans réponse » : la lecture a échoué ; survole la ligne ou regarde l'état de la liaison pour le détail.", "Red hexagon with “refused” or “no answer”: the read failed; hover the row or look at the link status for details."),
            B::H("Courbes", "Trends"),
            B::P(
                "La colonne « Tendance » dessine les valeurs lues, chaque courbe entre son minimum et son maximum. Clique pour l'agrandir, lire une valeur au survol (heure UTC) et l'exporter en CSV. Les 300 derniers points sont gardés en mémoire, pas dans le projet. La courbe suit la ligne quand tu la déplaces et repart de zéro si tu changes son adresse, son format ou son échelle. Pas de courbe pour un texte, un hexa ou un mot affiché avec tous ses bits.",
                "The “Trend” column draws the values read, each curve between its own minimum and maximum. Click it to enlarge, hover to read a value (UTC time) and export it to CSV. The last 300 points are kept in memory, not in the project. A curve follows its row when you move it and starts again if you change its address, format or scale. No curve for text, hex or a word shown as all its bits.",
            ),
            B::H("Codes d'exception Modbus", "Modbus exception codes"),
            B::Code("01  fonction illégale             02  adresse de donnée illégale\n03  valeur de donnée illégale     04  défaillance de l'esclave\n05  acquittement                  06  esclave occupé (réessayer)"),
            B::P(
                "Une exception prouve que l'appareil répond : ce n'est pas une panne de liaison. L'exception 02 signale le plus souvent une adresse qui n'existe pas dans cette zone.",
                "An exception proves that the device answers: it is not a link failure. Exception 02 most often means an address that does not exist in this zone.",
            ),
        ],
    },
    Sec {
        id: "organise",
        title: ("Groupes, colonnes et modes", "Groups, columns and modes"),
        blocks: &[
            B::H("Groupes", "Groups"),
            B::P(
                "Le menu « Groupes » crée, renomme, recolore ou supprime des groupes (un nom et une couleur). Les lignes d'un groupe portent une barre de sa couleur, à gauche. Supprimer un groupe ne supprime pas ses lignes.",
                "The “Groups” menu creates, renames, recolours or deletes groups (a name and a colour). Rows of a group carry a bar of its colour, on the left. Deleting a group does not delete its rows.",
            ),
            B::H("Déplacer les lignes", "Moving rows"),
            B::Li(
                "Attrape la poignée ⠿ à gauche d'une ligne et dépose-la sur une autre ligne : elle s'insère à cette place et prend le groupe de cette ligne.",
                "Grab the ⠿ handle on the left of a row and drop it on another row: it is inserted at that place and takes that row's group.",
            ),
            B::H("Colonnes", "Columns"),
            B::Li("Tire sur la barre à droite d'un titre de colonne pour l'élargir ou la rétrécir. Affichage › Réinitialiser la largeur des colonnes remet tout à zéro.", "Drag the bar on the right of a column title to widen or narrow it. View › Reset column widths puts everything back."),
            B::Li("Une colonne sans aucune information (par exemple Unité) est masquée automatiquement ; Affichage › Masquer les colonnes vides la rétablit.", "A column with no information at all (for example Unit) is hidden automatically; View › Hide empty columns brings it back."),
            B::Li(
                "Sélectionner des lignes : coche leur case (Maj pour une plage), ou clique sur la ligne hors des champs (Maj : plage, Cmd / Ctrl : ajouter). Le bouton « Sélectionner » trie par zone, adresses, nom, groupe, valeur à 0 ou erreur.",
                "Selecting rows: tick their box (Shift for a range), or click the row outside its fields (Shift: range, Cmd / Ctrl: add). The “Select” button picks by zone, addresses, name, group, value 0 or error.",
            ),
            B::Li(
                "Supprimer : « Supprimer la sélection » ou la touche Suppr. Au-delà de 10 lignes, une confirmation est demandée. « Annuler la suppression » (Cmd / Ctrl+Z) les remet à leur place, tant que Regbee reste ouvert.",
                "Deleting: “Delete selection” or the Delete key. Above 10 rows, a confirmation is asked. “Undo deletion” (Cmd / Ctrl+Z) puts them back, as long as Regbee stays open.",
            ),
            B::Li(
                "Trier : clique sur le titre d'une colonne (Nom, Zone, Adresse, Type, Groupe, Valeur lue). Seul l'affichage change : la table enregistrée garde son ordre. Trois clics y reviennent.",
                "Sorting: click a column title (Name, Zone, Address, Type, Group, Value). Only the display changes: the saved table keeps its order. A third click goes back to it.",
            ),
            B::Li("« Grouper » range les lignes sous un bandeau par groupe, qu'un clic plie ou déplie.", "“Group” puts the rows under one band per group; a click folds or unfolds it."),
            B::Li(
                "Écriture activée : un clic sur un bit (ou sur la valeur d'une bobine) demande confirmation, puis l'écrit.",
                "With writing enabled, a click on a bit (or on a coil's value) asks for confirmation, then writes it.",
            ),
            B::H("Trois modes d'affichage", "Three display modes"),
            B::Li("Simple (par défaut) : nom, valeur, tendance, adresse et format résumé. Les autres réglages d'une ligne sont dans son volet.", "Simple (default): name, value, trend, address and a short format. The other settings of a row are in its panel."),
            B::Li("Expert : toutes les colonnes (zone, coefficient, brut…).", "Expert: every column (zone, scale, raw…)."),
            B::Li("Perso : tu coches les colonnes que tu veux, dans Affichage › Colonnes du mode Perso.", "Custom: you tick the columns you want, in View › Columns of the Custom mode."),
            B::Li("Les trois boutons sont au-dessus de la table, à droite. Regbee garde ton dernier choix au démarrage suivant. Pour les masquer : Affichage › Boutons de mode au-dessus de la table.", "The three buttons are above the table, on the right. Regbee keeps your last choice for the next start. To hide them: View › Mode buttons above the table."),
            B::H("Projets", "Projects"),
            B::P(
                "Fichier › Enregistrer le projet sous… écrit la liste d'appareils et leurs tables dans un fichier JSON ; Ouvrir un projet le recharge. Une sauvegarde automatique est aussi faite à chaque changement et rechargée au démarrage.",
                "File › Save project as… writes the device list and their tables to a JSON file; Open a project reloads it. An autosave is also made at every change and reloaded at start-up.",
            ),
        ],
    },
    Sec {
        id: "compare",
        title: ("Comparer avant / après", "Comparing before / after"),
        blocks: &[
            B::P("Utile pour voir ce qui change quand on agit sur une machine.", "Useful to see what changes when you act on a machine."),
            B::Li("Sélectionne des lignes dans la table (cases à cocher), puis « Comparer avant / après ». Tu peux ajouter des lignes de plusieurs appareils.", "Select rows in the table (check boxes), then “Compare before / after”. Rows of several devices can be added."),
            B::Li("Ouvre « Comparer » : « + Ajouter des lignes » permet de choisir des lignes dans une liste, par appareil.", "Open “Compare”: “+ Add rows” lets you pick rows from a list, per device."),
            B::Li("« Figer les valeurs » mémorise les valeurs actuelles. Agis sur la machine, puis « Lire maintenant les appareils concernés ».", "“Freeze the values” memorises the current values. Act on the machine, then “Read the devices involved now”."),
            B::Li("Les lignes qui ont changé sont surlignées en orange dans le tableau, avec « avant : X », et la fenêtre donne l'écart.", "Rows that changed are highlighted in orange in the table, with “before: X”, and the window gives the difference."),
            B::Li("« Effacer le point figé » oublie les valeurs mémorisées ; « Vider la sélection » retire toutes les lignes de la comparaison.", "“Clear the frozen point” forgets the memorised values; “Clear selection” removes every row from the comparison."),
            B::Tip("Les lignes à comparer et le point figé ne sont gardés que pendant la session : ils ne sont pas enregistrés dans le projet.", "The rows compared and the frozen point are kept for the session only: they are not saved in the project."),
        ],
    },
    Sec {
        id: "write",
        title: ("Écrire dans un appareil", "Writing to a device"),
        blocks: &[
            B::Warn(
                "Écrire peut modifier le fonctionnement d'un équipement. N'écris jamais sur un équipement en production. Teste d'abord sur un appareil de test.",
                "Writing can change how equipment behaves. Never write on production equipment. Test on a test device first.",
            ),
            B::P(
                "L'écriture est désactivée par défaut, appareil par appareil. Seuls les Holding Registers (FC06 / FC16) et les Coils (FC05) peuvent être écrits ; les Input Registers et Discrete Inputs sont en lecture seule, et les formats texte / hexadécimal ne s'écrivent pas.",
                "Writing is off by default, device by device. Only Holding Registers (FC06 / FC16) and Coils (FC05) can be written; Input Registers and Discrete Inputs are read-only, and text / hexadecimal formats cannot be written.",
            ),
            B::Li("Clique sur « Lecture seule » en haut de l'appareil pour l'activer. Les valeurs qui peuvent s'écrire sont alors soulignées en rouge : clique dessus.", "Click “Read-only” at the top of the device to enable it. The values that can be written are then underlined in red: click one."),
            B::Li(
                "Si l'écriture n'est pas activée : tape le mot Regbee puis « Activer l'écriture pour cet appareil ». Un bandeau rouge rappelle qu'elle est active, avec un bouton pour la désactiver (aussi dans le menu Appareil).",
                "If writing is not enabled: type the word Regbee then “Enable writing for this device”. A red banner reminds you it is on, with a button to turn it off (also in the Device menu).",
            ),
            B::Li(
                "Saisis la valeur telle qu'elle est affichée : Regbee applique le coefficient et le décalage à l'envers pour obtenir le brut, et prévient s'il doit arrondir. Pour une bobine : 0 / 1, on / off, vrai / faux.",
                "Enter the value as displayed: Regbee applies the coefficient and offset in reverse to get the raw value, and warns if it has to round. For a coil: 0 / 1, on / off, true / false.",
            ),
            B::Li("La trame qui sera envoyée est affichée avant l'envoi, avec la valeur affichée après écriture. Le bouton « Écrire X dans … » sert de confirmation.", "The frame that will be sent is shown before sending, with the value displayed after writing. The “Write X in …” button is the confirmation."),
            B::Li(
                "Options : « Relire pour vérifier » et « Test réversible » (lit l'ancienne valeur, écrit, vérifie, puis remet l'ancienne valeur).",
                "Options: “Read back to check” and “Reversible test” (reads the old value, writes, checks, then restores the old value).",
            ),
            B::Tip("Tout est tracé dans le journal des échanges : les écritures y apparaissent avec le préfixe ✎.", "Everything is traced in the exchange log: writes appear there with the ✎ prefix."),
        ],
    },
    Sec {
        id: "export",
        title: ("Journal et export", "Log and export"),
        blocks: &[
            B::P(
                "Le journal des échanges montre chaque trame échangée en hexadécimal, avec l'heure, le sens (→ envoyé, ← reçu), l'appareil, la durée, et les erreurs. Il garde les 1000 derniers échanges ; « Enregistrer… » l'écrit dans un fichier texte.",
                "The exchange log shows every frame exchanged in hexadecimal, with time, direction (→ sent, ← received), device, duration, and errors. It keeps the last 1000 exchanges; “Save…” writes it to a text file.",
            ),
            B::Li(
                "« Exporter un rapport » : choisis le format CSV (pour Excel), JSON (pour un programme) ou Texte lisible. Le rapport contient les valeurs lues, l'unité, le brut hexadécimal et l'état de chaque ligne.",
                "“Export a report”: choose CSV (for Excel), JSON (for a program) or readable Text. The report contains the values read, unit, raw hexadecimal and status of each row.",
            ),
            B::Li("« Exporter la table de l'appareil (CSV) » (menu Fichier) écrit la définition de la table, que « Importer un fichier CSV » peut relire.", "“Export the device table (CSV)” (File menu) writes the table definition, which “Import a CSV file” can read back."),
        ],
    },
    Sec {
        id: "keys",
        title: ("Raccourcis clavier", "Keyboard shortcuts"),
        blocks: &[
            B::P(
                "Les raccourcis suivent les habitudes du système : ⌘ (Commande) sur macOS, Ctrl sous Windows et Linux.",
                "Shortcuts follow system habits: ⌘ (Command) on macOS, Ctrl on Windows and Linux.",
            ),
            B::Keys,
            B::Tip("Les raccourcis sont aussi rappelés à droite de chaque entrée des menus.", "Shortcuts are also shown on the right of each menu entry."),
        ],
    },
    Sec {
        id: "trouble",
        title: ("Dépannage", "Troubleshooting"),
        blocks: &[
            B::H("Pas de réponse (✘, délai dépassé)", "No answer (✘, timeout)"),
            B::Li(
                "Liaison série : vérifie l'adresse esclave, la vitesse et la parité (8N1 ou 8E1), et inverse A et B : ce défaut de câblage est très fréquent en RS-485.",
                "Serial link: check slave address, speed and parity (8N1 or 8E1), and swap A and B: this wiring fault is very common on RS-485.",
            ),
            B::Li(
                "Réseau : vérifie l'IP, le port (502, ou 4001 pour une passerelle), le pare-feu, et l'adresse esclave (certains appareils exigent 1, d'autres 255).",
                "Network: check the IP, the port (502, or 4001 for a gateway), the firewall, and the slave address (some devices require 1, others 255).",
            ),
            B::H("Exception 02 « adresse de donnée illégale »", "Exception 02 “illegal data address”"),
            B::Li("Cette adresse n'existe pas dans l'appareil : vérifie la zone (Holding ou Input) et la numérotation 0 / 1.", "This address does not exist in the device: check the zone (Holding or Input) and the 0 / 1 numbering."),
            B::H("Valeurs absurdes ou décalées", "Absurd or shifted values"),
            B::Li("Valeurs folles sur un Float : change l'ordre des octets (CDAB est très courant).", "Wild values on a Float: change the byte order (CDAB is very common)."),
            B::Li("Tout est décalé d'un registre : change « Adresses » (Commence à 0 / Commence à 1).", "Everything is shifted by one register: change “Addresses” (Starts at 0 / Starts at 1)."),
            B::Li("Toujours 0 : mauvaise zone (Holding à la place d'Input, ou l'inverse).", "Always 0: wrong zone (Holding instead of Input, or the other way round)."),
            B::H("Les compteurs de liaison restent mauvais", "Link counters stay bad"),
            B::Li("Utilise « Remettre à zéro » dans le volet « Liaison » une fois le problème corrigé.", "Use “Reset” in the “Link” panel once the problem is fixed."),
            B::Tip("Le journal des échanges (⌘J / Ctrl+J) montre les trames exactes : compare-les avec la documentation de l'appareil.", "The exchange log (⌘J / Ctrl+J) shows the exact frames: compare them with the device documentation."),
        ],
    },
    Sec {
        id: "glossary",
        title: ("Glossaire", "Glossary"),
        blocks: &[
            B::Kv("Holding Registers", "Registres 16 bits lisibles et écrivables (FC03 lecture, FC06 / FC16 écriture).", "16-bit registers, readable and writable (FC03 read, FC06 / FC16 write)."),
            B::Kv("Input Registers", "Registres 16 bits en lecture seule (FC04).", "16-bit read-only registers (FC04)."),
            B::Kv("Coils", "Bits lisibles et écrivables (FC01 lecture, FC05 écriture).", "Readable and writable bits (FC01 read, FC05 write)."),
            B::Kv("Discrete Inputs", "Bits en lecture seule (FC02).", "Read-only bits (FC02)."),
            B::Kv("FC", "Code fonction : le type de requête (FC03 = lire des Holding Registers).", "Function code: the kind of request (FC03 = read Holding Registers)."),
            B::Kv("Adresse esclave / Slave address", "Numéro de l'appareil sur le bus (« unit id » en TCP).", "Number of the device on the bus (“unit id” on TCP)."),
            B::Kv("RTU", "Modbus binaire sur liaison série, protégé par un CRC16.", "Binary Modbus over a serial link, protected by a CRC16."),
            B::Kv("MBAP", "En-tête de Modbus TCP (identifiant, longueur, unit id).", "Modbus TCP header (identifier, length, unit id)."),
            B::Kv("Modicon", "Notation 40001, 30001… qui encode zone et adresse en un nombre.", "Notation 40001, 30001… that encodes zone and address in one number."),
            B::Kv("Big-endian / Little-endian", "Ordre des octets d'un nombre : poids fort d'abord, ou poids faible d'abord.", "Order of the bytes of a number: most significant first, or least significant first."),
            B::Kv("Broadcast", "Message adressé à tous (esclave 0) : personne ne répond.", "Message for everyone (slave 0): nobody answers."),
        ],
    },
    Sec {
        id: "about",
        title: ("À propos", "About"),
        blocks: &[
            B::P(
                "Regbee : explorateur de registres Modbus, multiplateforme (macOS, Windows, Linux), avec une interface graphique (regbee-gui) et une ligne de commande (regbee).",
                "Regbee: a Modbus register explorer, cross-platform (macOS, Windows, Linux), with a graphical interface (regbee-gui) and a command line (regbee).",
            ),
            B::P(
                "Licence GPL-3.0-or-later. Logiciel libre : tu peux l'utiliser, l'étudier, le modifier et le partager selon les termes de la licence.",
                "GPL-3.0-or-later licence. Free software: you may use, study, modify and share it under the licence terms.",
            ),
        ],
    },
];

fn block_text(b: &B, out: &mut String) {
    match b {
        B::P(a, e) | B::H(a, e) | B::Li(a, e) | B::Tip(a, e) | B::Warn(a, e) => {
            out.push_str(a);
            out.push(' ');
            out.push_str(e);
            out.push(' ');
        }
        B::Code(c) => {
            out.push_str(c);
            out.push(' ');
        }
        B::Kv(k, a, e) => {
            out.push_str(k);
            out.push(' ');
            out.push_str(a);
            out.push(' ');
            out.push_str(e);
            out.push(' ');
        }
        B::Keys => {}
    }
}

/// Lowercase without accents, so that "ecrire" finds "écrire".
fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            _ => c,
        })
        .collect()
}

/// Full text of a topic (both languages), lowercase, for the search.
fn haystack(s: &Sec) -> String {
    let mut t = format!("{} {} ", s.title.0, s.title.1);
    for b in s.blocks {
        block_text(b, &mut t);
    }
    fold(&t)
}

/// Window content. `keys`: (shortcut, label) pairs provided by the app.
pub fn show(ui: &mut egui::Ui, lang: Lang, st: &mut HelpState, keys: &[(String, String)]) {
    let q = fold(st.query.trim());
    let visible: Vec<usize> = (0..SECTIONS.len()).filter(|&i| q.is_empty() || haystack(&SECTIONS[i]).contains(&q)).collect();
    if !visible.contains(&st.sel) {
        if let Some(&first) = visible.first() {
            st.sel = first;
        }
    }
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(egui::vec2(200.0, 480.0), egui::Layout::top_down(egui::Align::Min), |ui| {
            ui.set_width(200.0);
            let r = ui.add(egui::TextEdit::singleline(&mut st.query).align(egui::Align2::LEFT_CENTER).hint_text(pick(lang, ("🔍 Rechercher…", "🔍 Search…"))).desired_width(200.0));
            if st.focus_search {
                r.request_focus();
                st.focus_search = false;
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().id_salt("help_toc").max_height(440.0).show(ui, |ui| {
                if visible.is_empty() {
                    ui.label(RichText::new(pick(lang, ("Aucune rubrique ne correspond.", "No topic matches."))).color(grey()));
                }
                for &i in &visible {
                    let title = pick(lang, SECTIONS[i].title);
                    if crate::aqua::list_item(ui, st.sel == i, title).clicked() {
                        st.sel = i;
                    }
                }
            });
        });
        ui.separator();
        ui.vertical(|ui| {
            ui.set_min_width(520.0);
            let Some(sec) = SECTIONS.get(st.sel).filter(|_| !visible.is_empty()) else { return };
            egui::ScrollArea::vertical().id_salt(("help_body", sec.id)).max_height(480.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.heading(pick(lang, sec.title));
                ui.add_space(6.0);
                for b in sec.blocks {
                    render(ui, lang, b, keys);
                }
            });
        });
    });
}

fn render(ui: &mut egui::Ui, lang: Lang, b: &B, keys: &[(String, String)]) {
    match b {
        B::P(a, e) => {
            ui.label(pick(lang, (a, e)));
            ui.add_space(4.0);
        }
        B::H(a, e) => {
            ui.add_space(6.0);
            ui.label(RichText::new(pick(lang, (a, e))).strong().size(16.0));
            ui.add_space(2.0);
        }
        B::Li(a, e) => {
            ui.horizontal_top(|ui| {
                ui.label("•");
                ui.add(egui::Label::new(pick(lang, (a, e))).wrap());
            });
        }
        B::Code(c) => {
            ui.add_space(2.0);
            egui::Frame::new().fill(ui.visuals().extreme_bg_color).corner_radius(4.0).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.label(RichText::new(*c).monospace());
            });
            ui.add_space(4.0);
        }
        B::Tip(a, e) => {
            ui.add_space(4.0);
            egui::Frame::new().fill(ui.visuals().faint_bg_color).corner_radius(4.0).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.label(RichText::new(format!("💡 {}", pick(lang, (a, e)))).color(ui.visuals().text_color()));
            });
            ui.add_space(4.0);
        }
        B::Warn(a, e) => {
            ui.add_space(4.0);
            egui::Frame::new().fill(Color32::from_rgba_unmultiplied(210, 55, 55, 40)).stroke(egui::Stroke::new(1.0, red())).corner_radius(4.0).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
                ui.label(RichText::new(format!("⚠ {}", pick(lang, (a, e)))).color(orange()).strong());
            });
            ui.add_space(4.0);
        }
        B::Kv(k, a, e) => {
            ui.horizontal_top(|ui| {
                ui.add_sized([170.0, 0.0], egui::Label::new(RichText::new(*k).strong()));
                ui.add(egui::Label::new(pick(lang, (a, e))).wrap());
            });
            ui.add_space(2.0);
        }
        B::Keys => {
            egui::Grid::new("help_keys").num_columns(2).spacing([16.0, 5.0]).show(ui, |ui| {
                for (k, v) in keys {
                    ui.label(RichText::new(k).monospace().strong());
                    ui.label(v);
                    ui.end_row();
                }
            });
        }
    }
}
