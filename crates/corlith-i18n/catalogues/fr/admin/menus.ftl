### Status: unreviewed machine translation.
### Menus : les menus de navigation et l'éditeur d'arbre partagé.

admin-menus-tree-up = Monter
admin-menus-tree-down = Descendre
admin-menus-tree-indent = Indenter
admin-menus-tree-outdent = Désindenter
admin-menus-tree-where-top = position { $position } sur { $count } au premier niveau
admin-menus-tree-where-below = position { $position } sur { $count } sous { $parent }
admin-menus-tree-moved = { $name } déplacé { $direction ->
    [up] vers le haut
    [down] vers le bas
    [in] vers l'intérieur
   *[other] vers l'extérieur
} : désormais { $where }.
admin-menus-tree-move-label = { $verb } : { $label }

## Un lien.
admin-menus-kind-item = Un élément de contenu
admin-menus-kind-term = Un terme
admin-menus-kind-path = Une page de ce site
admin-menus-kind-url = Une adresse web
admin-menus-link-text = Texte du lien
admin-menus-link-text-help = Laissez vide pour afficher le titre de l'élément ou du terme.
admin-menus-links-to = Pointe vers
admin-menus-content-item = Élément de contenu
admin-menus-term = Terme
admin-menus-path = Chemin
admin-menus-path-help = Un chemin de ce site, comme /about.
admin-menus-web-address = Adresse web
admin-menus-web-address-help = Une adresse http(s), ou un lien mailto: ou tel:.
admin-menus-show-link = Afficher ce lien

## L'éditeur d'arbre d'un menu.
admin-menus-no-item = Aucun élément choisi
admin-menus-no-term = Aucun terme choisi
admin-menus-item = Élément : { $title }
admin-menus-term-link = Terme : { $title }
admin-menus-item-missing = un élément que vous ne pouvez pas voir, ou un élément manquant
admin-menus-key-missing = { $key }, qui ne désigne rien que vous puissiez voir
admin-menus-page = Page : { $path }
admin-menus-address = Adresse : { $url }
admin-menus-untitled = Lien sans titre
admin-menus-link = Lien
admin-menus-added = { $name } ajouté à la fin du premier niveau.
admin-menus-count = { NUMBER($total, useGrouping: "false") } liens sur { NUMBER($max, useGrouping: "false") }, sur { NUMBER($depth, useGrouping: "false") } niveaux de profondeur au plus.
admin-menus-no-links = Ce menu n'a pas encore de liens.
admin-menus-hidden = Masqué
admin-menus-edit-link = Modifier : { $name }
admin-menus-remove-link = Retirer : { $name }
admin-menus-removed = { $name } retiré.
admin-menus-remove-title = Retirer { $name } ?
admin-menus-remove-message = { $count ->
    [one] Le lien situé en dessous est retiré aussi.
   *[other] Les { NUMBER($count, useGrouping: "false") } liens situés en dessous sont retirés aussi.
}
admin-menus-add-link = Ajouter un lien
admin-menus-add-link-button = Ajouter le lien

## Les pages des menus.
admin-menus-form-title = Menu : { $label }
admin-menus-form-description = Clé { $name }. Les liens sont affichés dans cet ordre, les liens imbriqués sous leur parent.
admin-menus-unsaved = Ces modifications ne sont pas encore enregistrées. Cliquez sur Enregistrer pour les conserver.
admin-menus-leave-title = Quitter sans enregistrer ?
admin-menus-leave = Les modifications de ce menu ne sont pas enregistrées. Elles seront perdues si vous quittez cette page.
admin-menus-leave-confirm = Quitter sans enregistrer
admin-menus-name-shown = Nom affiché
admin-menus-back = Retour aux menus
admin-menus-add = Ajouter un menu
admin-menus-key = Clé
admin-menus-key-help = Lettres minuscules, chiffres, tirets bas et tirets. Elle ne pourra pas être modifiée ensuite.
admin-menus-add-button = Ajouter le menu
admin-menus-title = Menus
admin-menus-description = La navigation affichée sur le site public. Le menu principal est dans l'en-tête, le menu de pied de page dans le pied de page.
admin-menus-empty = Il n'y a pas de menus.
admin-menus-menu = Menu
admin-menus-links = Liens
admin-menus-kind = Sorte
admin-menus-built-in = Intégré
admin-menus-custom = Personnalisé
admin-menus-delete = Supprimer le menu { $label }
admin-menus-delete-title = Supprimer le menu { $label } ?
admin-menus-delete-message = Le menu et tous ses liens sont supprimés définitivement.
