### Status: unreviewed machine translation.
### Words many screens share (public and admin).

common-actions = Actions
common-cancel = Annuler
common-save = Enregistrer
common-delete = Supprimer
common-edit = Modifier
common-remove = Retirer
common-add = Ajouter
common-close = Fermer
common-filter = Filtrer
common-search = Rechercher
common-show = Afficher
common-view = Voir
common-preview = Aperçu
common-next = Suivant
common-previous = Précédent
common-title = Titre
common-type = Type
common-status = État
common-settings = Paramètres
common-required = Obligatoire
common-owner = Propriétaire
common-yes = Oui
common-no = Non
common-none = Aucun
common-revisions = Révisions
common-translations = Traductions
common-published = Publié
common-unpublished = Non publié

## Sizes of files.
common-size-megabytes = { NUMBER($value, maximumFractionDigits: 1, useGrouping: "false") } Mo
common-size-kilobytes = { NUMBER($value, useGrouping: "false") } Ko
common-size-bytes = { $count ->
    [one] { NUMBER($count, useGrouping: "false") } octet
   *[other] { NUMBER($count, useGrouping: "false") } octets
}
common-file-too-large = Ce fichier fait { $size } ; le site accepte des fichiers jusqu’à { $limit }.
