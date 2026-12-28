### Status: unreviewed machine translation.
### Affichage : les présentations et les formulaires de saisie.

admin-display-moved = { $label } déplacé en position { $position } sur { $count }.
admin-display-locked = { $label } est obligatoire et ne peut pas être masqué.
admin-display-hidden-announce = { $label } masqué.
admin-display-hidden = Masqués
admin-display-show = Afficher { $label }
admin-display-shown = { $label } affiché, à la fin.
admin-display-no-sections = Aucune section : chaque champ est affiché seul.
admin-display-section-name = Section { $name }
admin-display-remove-section = Retirer la section { $label }
admin-display-new-section = Nouvelle section
admin-display-add-section = Ajouter une section

## Liste des documents d'un sous-type.
admin-display-add-label = Ajouter une présentation ou un formulaire de saisie
admin-display-kind = Sorte
admin-display-kind-presentation = Présentation (comment les éléments sont affichés)
admin-display-kind-entry-form = Formulaire de saisie (comment les éléments sont modifiés)
admin-display-name-shown = Nom affiché
admin-display-key = Clé
admin-display-key-help = Lettres minuscules, chiffres et tirets bas ; déduite du nom si vide.
admin-display-presentations = Présentations
admin-display-entry-forms = Formulaires de saisie
admin-display-none-empty = Aucun.
admin-display-name = Nom
admin-display-state = État
admin-display-built-in-changed = Intégré, modifié
admin-display-built-in-default = Intégré, par défaut
admin-display-custom = Personnalisé
admin-display-reset = Réinitialiser
admin-display-reset-aria = { $kind ->
    [presentation] Réinitialiser la présentation { $name }
   *[other] Réinitialiser le formulaire de saisie { $name }
}
admin-display-delete-aria = { $kind ->
    [presentation] Supprimer la présentation { $name }
   *[other] Supprimer le formulaire de saisie { $name }
}
admin-display-reset-title = { $kind ->
    [presentation] Réinitialiser la présentation { $name } ?
   *[other] Réinitialiser le formulaire de saisie { $name } ?
}
admin-display-delete-title = { $kind ->
    [presentation] Supprimer la présentation { $name } ?
   *[other] Supprimer le formulaire de saisie { $name } ?
}
admin-display-reset-message = Elle affiche de nouveau chaque champ avec sa valeur par défaut.
admin-display-delete-message = Elle est supprimée définitivement.
admin-display-title = Affichage de { $label }
admin-display-description = Comment les éléments de ce type de contenu sont affichés et modifiés (jusqu'à { NUMBER($max, useGrouping: "false") } de chaque).
admin-display-fields = Champs
admin-display-add-one = En ajouter un

## Éditeurs de formulaire de saisie et de présentation.
admin-display-all = Toutes les présentations et tous les formulaires
admin-display-fields-offered = Champs proposés
admin-display-byline = Afficher le type, l'auteur et la date
admin-display-byline-help = Sous le titre, sur la page de l'élément.
admin-display-fields-shown = Champs affichés
admin-display-sections = Sections
admin-display-edited-with = Modifié avec
admin-display-shown-as = Affiché comme
admin-display-label = Libellé
admin-display-required-in-form = Obligatoire dans ce formulaire
admin-display-required-by-field = Le champ lui-même est obligatoire.
admin-display-help-text = Texte d'aide
admin-display-help-text-help = Remplace la description du champ dans ce formulaire.
admin-display-section-label = Section
admin-display-none-option = - Aucune -
admin-display-settings-of = Réglages de { $field }
admin-display-settings-json-of = Réglages de { $field } (JSON)
admin-display-original = L’image d’origine
admin-display-entry-title = Formulaire de saisie : { $label }
admin-display-entry-description = Comment les éléments { $label } sont modifiés. Clé { $name }.
admin-display-entry-description-built-in = Comment les éléments { $label } sont modifiés tant qu'un autre formulaire n'est pas choisi. Clé { $name }.
admin-display-presentation-title = Présentation : { $label }
admin-display-presentation-description = Comment les éléments { $label } sont affichés. Clé { $name }.
admin-display-presentation-description-full = Comment les éléments { $label } sont affichés sur leur propre page. Clé { $name }.
admin-display-presentation-description-listings = Comment les éléments { $label } sont affichés dans les listes. Clé { $name }.
admin-display-label-top = Au-dessus de la valeur
admin-display-label-beside = À côté de la valeur
admin-display-label-screen-reader = Pour les lecteurs d'écran uniquement
admin-display-label-none = Non affiché
