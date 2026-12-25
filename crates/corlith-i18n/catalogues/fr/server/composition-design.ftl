### Status: unreviewed machine translation.
### Problems found in a designed composition, and what is lost when a design is given up.

## Which part, or the page as a whole.
composition-design-where = { $place ->
    [page] la page
   *[part] partie { $index } ({ $kind })
}

composition-design-bad-part = partie { $at } : n’est pas une partie valide (un type ou un attribut inconnu, ou une valeur du mauvais type)
composition-part-designed-only = partie { $index } ({ $kind }) : utilise une possibilité réservée aux champs qui ont une mise en page

## The contents of a part. $at names the attribute.
composition-kind-text-needed = partie { $index } ({ $kind }) : `{ $at }` a besoin d’un texte de 1 à { $max } caractères sans caractères de contrôle
composition-kind-text-long = partie { $index } ({ $kind }) : `{ $at }` dépasse { $max } caractères ou contient des caractères de contrôle
composition-kind-number = partie { $index } ({ $kind }) : `{ $at }` doit être un nombre de { NUMBER($min, useGrouping: "false") } à { NUMBER($max, useGrouping: "false") }
composition-kind-count = partie { $index } ({ $kind }) : `{ $at }` doit avoir de { $min } à { $max } entrées
composition-kind-name = partie { $index } ({ $kind }) : `{ $at }` contient un nom qui n’est pas valide
composition-kind-twice = partie { $index } ({ $kind }) : `{ $at }` contient deux fois la même chose
composition-kind-time = partie { $index } ({ $kind }) : `{ $at }` n’est pas une date avec une heure
composition-kind-order = partie { $index } ({ $kind }) : `{ $at }` doit venir après le début
composition-kind-colour = partie { $index } ({ $kind }) : `{ $at }` n’est pas une couleur
composition-kind-plays-itself = partie { $index } ({ $kind }) : seule une vidéo de ce site peut démarrer d’elle-même
composition-kind-corner = partie { $index } ({ $kind }) : seule une vidéo de ce site lue dans la page peut continuer dans un coin
composition-kind-ring = partie { $index } ({ $kind }) : des titres en cercle ne sont pas aussi sur le côté et ne se replient pas
composition-kind-settings-large = partie { $index } ({ $kind }) : `{ $at }` dépasse { NUMBER($max, useGrouping: "false") } octets

## The design.
composition-design-bad = `{ $at }` n’est pas un élément valide d’une mise en page (une clé inconnue, ou une valeur du mauvais type)
composition-design-newer = a une mise en page faite par une version plus récente de Corlith, que cette version ne peut ni modifier ni remplacer
composition-design-no-part = la mise en page a une entrée `{ $id }` pour une partie qui n’existe pas
composition-design-area = { composition-design-where } : `{ $at }` désigne une zone que ce type de partie n’a pas
composition-design-property = { composition-design-where } : `{ $at }` règle une propriété qui n’existe pas
composition-design-not-taken = { composition-design-where } : `{ $at }` ne peut pas être réglé sur cette zone
composition-design-state = { composition-design-where } : `{ $at }` ne peut pas varier selon l’état
composition-design-focus = { composition-design-where } : `{ $at }` pourrait cacher la marque du focus clavier
composition-design-value = { composition-design-where } : `{ $at }` n’a pas une valeur que cette propriété accepte
composition-design-moving-place = { composition-design-where } : `{ $at }` a une vidéo ou un diaporama, qui ne peut être que derrière toute une boîte, un groupe ou des colonnes, et le même sur tous les écrans
composition-design-moving-one = { composition-design-where } : `{ $at }` a plus d’une vidéo ou d’un diaporama
composition-design-device = { composition-design-where } : `{ $at }` ne concerne pas un appareil valide
composition-design-devices = { composition-design-where } : `{ $at }` varie sur plus de { $max } appareils
composition-design-values-part = { composition-design-where } : règle plus de { $max } valeurs
composition-design-values-page = la mise en page règle plus de { NUMBER($max, useGrouping: "false") } valeurs
composition-design-sheet = la mise en page produit une feuille de style de plus de { $max } Kio
composition-design-anchor = partie { $index } ({ $kind }) : a un nom d’ancre qui n’est pas une lettre minuscule suivie de lettres minuscules, de chiffres, de `-` ou de `_` (au plus { $max } caractères)
composition-design-anchor-reserved = partie { $index } ({ $kind }) : a un nom d’ancre réservé
composition-design-anchor-twice = partie { $index } ({ $kind }) : a le même nom d’ancre qu’une autre partie
composition-design-condition-empty = partie { $index } ({ $kind }) : a des conditions qui ne disent rien

## Conversion.
composition-convert-has-design = a déjà une mise en page
composition-convert-no-design = n’a pas de mise en page
composition-convert-follows = suit la mise en page de l’original, où elle se règle
composition-convert-not-empty = a une mise en page ou des parties qui seraient perdues
composition-convert-original-needed = suit la mise en page de l’original, qui n’a pas pu être lue

## What "Simplify" loses.
composition-simplify-condition = partie { $index } ({ $kind }) : a des conditions ; retirez d’abord la partie ou ses conditions
composition-simplify-page = l’apparence et le cadre propres à la page sont perdus
composition-simplify-follow = la page ne suit plus la mise en page de l’original
composition-simplify-look = partie { $index } ({ $kind }) : perd son apparence
composition-simplify-anchor = partie { $index } ({ $kind }) : perd son nom d’ancre ; les liens vers elle ne mènent plus nulle part
composition-simplify-hide = partie { $index } ({ $kind }) : est affichée sur tous les appareils
composition-simplify-motion = partie { $index } ({ $kind }) : n’est plus animée
composition-simplify-names = partie { $index } ({ $kind }) : perd son nom, son libellé ou son élément
composition-simplify-removed = partie { $index } ({ $kind }) : est supprimée
composition-simplify-contents = partie { $index } ({ $kind }) : est remplacée par son contenu
composition-simplify-headings = partie { $index } ({ $kind }) : devient des titres, chacun suivi de ce qu’il contenait
composition-simplify-paragraph = partie { $index } ({ $kind }) : devient un paragraphe
composition-simplify-words = partie { $index } ({ $kind }) : montre tous ses mots à la fois
composition-simplify-file = partie { $index } ({ $kind }) : devient un lien vers son fichier
composition-simplify-date = partie { $index } ({ $kind }) : devient sa date
composition-simplify-afterwards = partie { $index } ({ $kind }) : perd ce qu’elle montre après sa date
composition-simplify-table = partie { $index } ({ $kind }) : devient un tableau
composition-simplify-pictures = partie { $index } ({ $kind }) : devient des images séparées
composition-simplify-list = partie { $index } ({ $kind }) : devient une liste
composition-simplify-large = partie { $index } ({ $kind }) : ne s’ouvre plus en grand
composition-simplify-lost = partie { $index } ({ $kind }) : perd son réglage `{ $at }`
composition-simplify-words-after = partie { $index } ({ $kind }) : ses mots deviennent un paragraphe après elle
composition-simplify-name-before = partie { $index } ({ $kind }) : son nom de fichier devient un paragraphe avant elle
composition-simplify-marks = partie { $index } ({ $kind }) : perd le texte souligné, barré, en exposant ou en indice
composition-simplify-colours = partie { $index } ({ $kind }) : perd les couleurs de ses mots
composition-simplify-text-links = partie { $index } ({ $kind }) : perd des liens téléphoniques ou des liens internes à la page
composition-simplify-link-words = partie { $index } ({ $kind }) : son lien passe sur ses mots
composition-simplify-link-after = partie { $index } ({ $kind }) : son lien devient une partie à part, après elle
composition-simplify-link-lost = partie { $index } ({ $kind }) : perd son lien
composition-simplify-flat = partie { $index } ({ $kind }) : est imbriquée sur plus de { $max } niveaux et est remplacée par son contenu

## Changing content only.
composition-content-design = modifie la mise en page, ce qui demande la permission de mettre en page
composition-content-design-part = partie { $index } ({ $kind }) : modifie la mise en page, ce qui demande la permission de mettre en page
composition-content-structure = partie { $index } ({ $kind }) : est ajoutée, supprimée ou déplacée, ce qui demande la permission de mettre en page
composition-content-setting = partie { $index } ({ $kind }) : change plus que son contenu, ce qui demande la permission de mettre en page
