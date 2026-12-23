### Status: unreviewed machine translation.
### Problems found rendering formatted text, and in a text format's configuration.

text-input-too-large = le texte fait { NUMBER($size, useGrouping: "false") } octets ; au plus { NUMBER($limit, useGrouping: "false") } sont acceptés
text-output-too-large = le texte produit dépasserait { NUMBER($limit, useGrouping: "false") } octets
text-too-deep = le balisage imbrique plus de { NUMBER($limit, useGrouping: "false") } niveaux d’éléments
text-too-many-elements = le balisage comporte plus de { NUMBER($limit, useGrouping: "false") } éléments
text-too-many-nodes = le balisage comporte plus de { NUMBER($limit, useGrouping: "false") } éléments, commentaires et morceaux de texte entre eux
text-too-many-attributes = les balises du balisage comportent trop d’attributs ; un guillemet manque peut-être ou est en trop dans l’une d’elles, ou un élément avec des attributs n’est jamais fermé
text-too-complex = le balisage est trop complexe à lire ; du gras, des polices ou des liens restent peut-être ouverts à de nombreux endroits, ou un très grand nombre de balises sont profondément imbriquées
text-unstable = le balisage n’a pas pu être ramené à une forme stable
text-unknown-filter = filtre de texte inconnu `{ $name }`
text-filter-failed = le filtre de texte `{ $filter }` a échoué : { $message }
text-invalid-format = format de texte non valide : { $detail }
text-format-label = format de texte non valide : le libellé doit comporter de 1 à 128 caractères
text-format-version = format de texte non valide : la version doit être au moins 1
text-format-filters-count = format de texte non valide : au plus { $max } filtres
text-format-heading-ids = format de texte non valide : le filtre heading_ids demande policy.heading_ids
text-limits-range = format de texte non valide : limits.{ $name } doit être compris entre 1 et { NUMBER($ceiling, useGrouping: "false") }
text-limits-output = format de texte non valide : limits.max_output_bytes doit être au moins égal à limits.max_input_bytes
text-filter-registered = format de texte non valide : un filtre nommé `{ $name }` est déjà enregistré
text-policy-element = format de texte non valide : l’élément `{ $element }` ne peut pas être autorisé
text-policy-attribute-on = format de texte non valide : l’attribut `{ $attr }` ne peut pas être autorisé sur `{ $element }`
text-policy-attribute-global = format de texte non valide : l’attribut `{ $attr }` ne peut pas être autorisé partout
text-policy-scheme = format de texte non valide : le schéma d’URL `{ $scheme }` ne peut pas être autorisé
text-policy-classes-element = format de texte non valide : des classes sont listées pour `{ $element }`, qui n’est pas autorisé
text-policy-class-name = format de texte non valide : `{ $class }` n’est pas un nom de classe acceptable
text-policy-id-prefix = format de texte non valide : id_prefix doit être une lettre minuscule, jusqu’à 15 lettres ou chiffres, puis `-`
text-policy-image-dimension = format de texte non valide : images.max_dimension doit être compris entre 1 et { NUMBER($max, useGrouping: "false") }
text-policy-image-host = format de texte non valide : images.hosts : `{ $host }` n’est pas un nom d’hôte (en minuscules, avec éventuellement :port)
text-policy-implied = format de texte non valide : autoriser `{ $element }` demande aussi `{ $need }`
