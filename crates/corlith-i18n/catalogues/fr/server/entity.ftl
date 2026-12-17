### Status: unreviewed machine translation.
### Problèmes trouvés dans les champs, types de contenu et traductions, affichés près du champ.

entity-required = est obligatoire
entity-too-long = doit comporter au plus { NUMBER($max, useGrouping: "false") } caractères
entity-must-be-list = doit être une liste de valeurs
entity-must-not-be-empty = ne doit pas être vide
entity-allows-at-most = accepte au plus { $count } valeurs
entity-item-problem = élément { $number } : { $problem }
entity-field-shared = est partagé par toutes les langues : il se modifie sur l’original, jamais sur une traduction
entity-unknown-field = n’est pas un champ de ce type de contenu
entity-field-type-unavailable = le type de champ `{ $field_type }` n’est pas disponible
entity-language-invalid = doit être un code de langue comme `en` ou `pt-br`
entity-changed-twice = un élément est modifié deux fois
entity-pending-base-moved = la version publiée a changé après l’écriture de cette version : enregistrez à nouveau cette version pour la fonder sur la version publiée, puis faites-la passer (entité { $id })
entity-referenced-by-pending = l’entité { $target } est référencée par la version de l’entité { $source } en attente de révision (champ `{ $field }`) ; publiez ou modifiez d’abord cette version
entity-hook-introduced-value = a été modifié par un point d’extension avec une valeur ni soumise ni enregistrée ; un tel champ ne peut conserver qu’une valeur soumise ou enregistrée
entity-reference-must-exist = doit référencer une entité `{ $entity_type }` existante
entity-reference-must-exist-subtypes = doit référencer une entité `{ $entity_type }` existante parmi ces types de contenu : { $subtypes }
entity-unknown-subtype = type de contenu inconnu `{ $entity_type }.{ $subtype }`
entity-unknown-field-type = type de champ inconnu `{ $name }`
entity-unknown-entity-type = type d’entité inconnu `{ $name }`
entity-unknown-target-type = type d’entité cible inconnu `{ $name }`
entity-closed-type = Les entités `{ $entity_type }` ne sont écrites que par leur propre module.

### Traductions.

entity-translation-original-fixed = l’original d’une traduction ne peut pas changer
entity-translation-original-missing = doit désigner un élément original existant du même type de contenu
entity-translation-language-fixed = la langue d’une traduction ne peut pas changer
entity-translation-language-of-original = est la langue de l’original
entity-translation-language-taken = l’élément a déjà une traduction dans cette langue
entity-translation-language-in-use = l’élément a une traduction dans cette langue ; supprimez-la d’abord

### Définitions de types de contenu.

entity-subtype-rename-same = le nouveau nom est le nom actuel
entity-subtype-single = les éléments `{ $entity_type }` n’ont qu’un type qui leur est propre ; un autre ne peut pas être créé
entity-subtype-fixed = le type des éléments `{ $entity_type }` ne peut être ni supprimé ni renommé
entity-subtype-field-reserved = `{ $name }` est un nom réservé pour ce genre d’élément
entity-subtype-order-invalid = le nouvel ordre doit nommer chaque champ exactement une fois
entity-subtype-field-duplicate = nom de champ en double
entity-subtype-field-type-fixed = le type d’un champ existant ne peut pas changer ; supprimez-le et ajoutez-le de nouveau
entity-subtype-malformed = n’est pas un type de contenu : { $error }
entity-subtype-stored-name = un type de contenu nommé `{ $subtype }` doit être enregistré sous `{ $key }`
entity-subtype-has-entities = le type de contenu a encore des éléments et ne peut pas être supprimé

### Vérifications des types de champ.

entity-field-must-be-string = doit être une chaîne
entity-field-settings-invalid = réglages invalides : { $error }
entity-field-range-order = min ({ $min }) ne doit pas dépasser max ({ $max })
entity-field-at-least = doit être au moins { $min }
entity-field-at-most = doit être au plus { $max }
entity-field-max-length-min = max_length doit être au moins 1
entity-field-too-long = doit comporter au plus { NUMBER($max, useGrouping: "false") } caractères
entity-field-must-be-integer = doit être un entier
entity-field-must-be-number = doit être un nombre
entity-field-must-be-boolean = doit être vrai ou faux
entity-field-must-be-datetime = doit être une date et heure RFC 3339
entity-field-must-be-email = doit être une adresse e-mail valide
entity-field-must-be-url = doit être une URL http(s) absolue
entity-field-allowed-values-empty = allowed_values ne doit pas être vide
entity-field-allowed-value-twice = la valeur autorisée `{ $value }` est listée deux fois
entity-field-not-allowed = `{ $value }` n’est pas une valeur autorisée
entity-field-target-type-required = target_type est obligatoire
entity-field-target-type-closed = les entités `{ $name }` ne peuvent pas être référencées : seul leur propre module les lit et les écrit
entity-field-must-be-entity-id = doit être un identifiant d’entité (UUID)
entity-field-format-twice = le format autorisé `{ $format }` est listé deux fois
entity-field-formatted-shape = doit être un objet avec le texte dans `value` et le nom d’un format de texte dans `format`
entity-field-format-not-offered = le format de texte `{ $format }` n’est pas proposé pour ce champ
entity-config-kept = le document `{ $name }` n’est jamais supprimé
