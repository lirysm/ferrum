# Ferrum : concepts de logo « vitesse »

Trois pistes, chacune en trois fichiers :

- `-color.svg` : icône d'application (viewBox 64×64, tuile graphite #1d1d1d, bordure #3a3a3a, comme l'icône actuelle) ;
- `-mono.svg` : pictogramme seul, sans tuile, en `currentColor` (il prend la couleur `color` du parent, utilisable dans l'UI) ;
- `-16.svg` : version redessinée sur une grille de 16×16 pour la barre des tâches et le favicon.

Palette reprise de l'UI : gris clair #e4e4e4, accent bleu #7ea6e0. Le concept 3 ajoute une couleur rouille (#c0673f). Pas de dégradé, pas d'effet lumineux, pas de texte.

`preview.html` affiche chaque SVG à 16, 32, 64 et 256 px sur fond sombre (#141414) et sur fond clair (#f2f2f2). Le cadre en pointillés montre un rendu réel à 16 px, agrandi ×6. `preview.png` est la capture de cette page. Les SVG sont copiés dans `preview.html` : il faut regénérer la page après chaque modification d'un fichier.

## Concept 1 : Nez (`concept-1-nez-*`)

Une rame à grande vitesse vue de profil : un long nez effilé et un pare-brise en lame, avec un filet bleu qui court sur toute la longueur. Sur l'icône, la caisse sort du bord gauche de la tuile, ce qui laisse supposer une rame bien plus longue et en mouvement. La version mono coupe l'arrière en biais pour garder cette impression d'élan. À 16 px, la silhouette (une masse claire avec une pente descendante à droite) et le filet bleu, calé sur une ligne de pixels, se lisent tout de suite. La variante `-16` agrandit la caisse et simplifie le pare-brise.

## Concept 2 : Sillage (`concept-2-sillage-*`)

Le « F » de l'icône actuelle, devenu italique et coupé en biais comme un profil aérodynamique. Trois traits bleus le prolongent vers l'arrière comme un sillage. C'est la piste la plus proche de l'identité existante : on garde la lettre et on lui ajoute la vitesse. À 16 px, le F reste une forme connue et très lisible, et les traits deviennent des lignes d'un pixel. La variante `-16` n'en garde que deux, calés sur la grille de pixels.

## Concept 3 : Goutte de fer (`concept-3-goutte-*`)

Une goutte de fer en fusion, couleur rouille (l'oxyde de fer, clin d'œil à Rust), lancée en diagonale vers le haut. La goutte est la forme aérodynamique la plus simple : une tête ronde qui fend l'air et une traîne qui s'affine. Deux traits parallèles indiquent l'air déplacé. À 16 px, la diagonale remplit mieux le carré qu'une forme horizontale, et la tache rouille se reconnaît par sa couleur. La variante `-16` retire les traits d'air, trop fins à cette taille.
