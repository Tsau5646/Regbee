# Règles de travail sur Regbee

## Qui fait quoi
1. Claude **modifie** le code et la documentation, et vérifie ce qu'il peut (compilation, tests).
2. Claude pousse **uniquement sur sa branche de travail** (`claude/...`), pour que le mainteneur
   puisse tester. Jamais sur la branche principale.
3. Le mainteneur **teste** et **publie** (fusion, tag, version).
4. Claude ne fusionne pas, ne crée pas de tag et ne publie pas de lui-même.

## Exception : correction urgente
Claude peut publier une **correction urgente**, seulement avec l'**accord explicite** du mainteneur,
demandé à chaque fois. Un accord passé ne vaut pas pour la publication suivante.
