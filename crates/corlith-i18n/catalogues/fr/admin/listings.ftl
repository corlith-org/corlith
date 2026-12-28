### Status: unreviewed machine translation.
### Listes : requêtes enregistrées sur le contenu.

## Le formulaire d'une liste.
admin-listings-form-new-title = Nouvelle liste
admin-listings-form-description = Ce que la liste sélectionne, comment elle ordonne et pagine, ce que les visiteurs peuvent changer et où elle est affichée.
admin-listings-form-back = Toutes les listes
admin-listings-form-basics = La liste
admin-listings-form-name = Clé
admin-listings-form-name-help = Lettres minuscules, chiffres et tirets bas. Il ne pourra pas être modifié ensuite.
admin-listings-form-label = Nom affiché
admin-listings-form-about = Description (pour les concepteurs du site)
admin-listings-form-entity-type = Éléments de type
admin-listings-form-subtypes = Types de contenu
admin-listings-form-criteria = Critères
admin-listings-form-order = Ordre et pages
admin-listings-form-page-size = Résultats par page
admin-listings-form-paging = Pages
admin-listings-form-paging-pages = Pages numérotées
admin-listings-form-paging-none = Une seule page
admin-listings-form-visitors = Ce que les visiteurs peuvent changer
admin-listings-form-visitor-filters = Filtres des visiteurs
admin-listings-form-visitor-sorts = Ordres de tri des visiteurs
admin-listings-form-parameter = Valeur tirée de l'adresse de la page
admin-listings-form-parameter-none = Aucune
admin-listings-form-parameter-term = Un terme (son identifiant après le chemin de la page)
admin-listings-form-parameter-author = Un auteur (un identifiant de compte après le chemin de la page)
admin-listings-form-parameter-field = Champ de termes
admin-listings-form-required = Obligatoire (la page sans valeur est introuvable)
admin-listings-form-show = Comment les résultats sont affichés
admin-listings-form-style = Chaque résultat
admin-listings-form-style-presentation = Par une présentation
admin-listings-form-style-fields = Sous forme de champs choisis
admin-listings-form-presentation = Présentation
admin-listings-form-fields = Champs
admin-listings-form-fields-of = Champs des éléments de « { $reference } »
admin-listings-form-groups = Groupes
admin-listings-form-layout = Disposition
admin-listings-form-table = Tableau
admin-listings-form-list = Liste
admin-listings-form-empty-text = Texte quand rien ne correspond
admin-listings-form-page = Page publique
admin-listings-form-has-page = La liste a une page
admin-listings-form-path = Chemin
admin-listings-form-page-title = Titre de la page
admin-listings-form-page-description = Description de la page
admin-listings-form-noindex = Demander aux moteurs de recherche de ne pas l'indexer
admin-listings-form-breadcrumbs = Citer cette page dans le fil d’Ariane des éléments listés
admin-listings-form-feed = Flux
admin-listings-form-feed-none = Aucun
admin-listings-form-api = Lisible par l'API web
admin-listings-form-save = Enregistrer la liste
admin-listings-form-problems = Problèmes
admin-listings-form-choose = Choisir…
admin-listings-form-edit-title = Liste : { $label }

## La liste des listes.
admin-listings-title = Listes
admin-listings-description = Des requêtes enregistrées sur le contenu, chacune avec sa page, son flux, ses blocs et ses lectures par l'API web. Chaque visiteur ne voit que les éléments qu'il peut consulter.
admin-listings-add = Nouvelle liste
admin-listings-full = Un site a au plus { NUMBER($max, useGrouping: "false") } listes.
admin-listings-empty = Il n'y a pas encore de listes.
admin-listings-no-page = Aucune page
admin-listings-listing = Liste
admin-listings-key = Clé
admin-listings-content-types = Types de contenu
admin-listings-page = Page
admin-listings-api = API web
admin-listings-delete = Supprimer la liste { $label }
admin-listings-delete-title = Supprimer la liste { $label } ?
admin-listings-delete-message = Sa page, son flux et ses blocs n'affichent plus rien. Les emplacements qui la nomment l'omettent.

## Les éditeurs de critères et de tri.
admin-listings-editor-match = Ce qui doit être vrai
admin-listings-editor-all = Toutes
admin-listings-editor-any = N'importe laquelle
admin-listings-editor-add-condition = Ajouter une condition
admin-listings-editor-add-condition-to = Ajouter une condition au groupe { $group }
admin-listings-editor-add-group = Ajouter un groupe
admin-listings-editor-add-group-to = Ajouter un groupe au groupe { $group }
admin-listings-editor-remove = Retirer
admin-listings-editor-remove-condition = Retirer la condition { $number }
admin-listings-editor-remove-group = Retirer le groupe { $number }
admin-listings-editor-on = Portant sur
admin-listings-editor-field = Champ
admin-listings-editor-op = Comparaison
admin-listings-editor-value = Valeur
admin-listings-editor-value-list = Valeurs (séparées par des virgules)
admin-listings-editor-days = Jours
admin-listings-editor-choose = Choisir…
admin-listings-editor-page-language = La langue de la page
admin-listings-editor-condition = Condition { $number }
admin-listings-editor-group = Groupe { $number }
admin-listings-editor-full = Au plus { NUMBER($max, useGrouping: "false") } critères.
admin-listings-editor-sort-by = Trier par
admin-listings-editor-descending = Décroissant
admin-listings-editor-add-sort = Ajouter une clé de tri
admin-listings-editor-remove-sort = Retirer la clé de tri { $number }
admin-listings-editor-sort-key = Clé de tri { $number }
admin-listings-editor-filter-key = Clé d'adresse
admin-listings-editor-filter-label = Libellé
admin-listings-editor-default-filter-label = Recherche
admin-listings-editor-default-sort-label = Plus récents
admin-listings-editor-choices = Choix (un par ligne : valeur, ou valeur: libellé)
admin-listings-editor-add-filter = Ajouter un filtre de visiteur
admin-listings-editor-remove-filter = Retirer le filtre { $key }
admin-listings-editor-add-visitor-sort = Ajouter un tri de visiteur
admin-listings-editor-remove-visitor-sort = Retirer le tri { $key }
admin-listings-editor-whose = De quoi
admin-listings-editor-itself = L’élément listé
admin-listings-editor-sort-through = { $reference } – { $field }

## Groups of the items.
admin-listings-groups-has = Afficher d’abord des groupes d’éléments
admin-listings-groups-help = La page et son bloc affichent les groupes avec leurs chiffres. Un groupe mène à ses éléments si les visiteurs peuvent filtrer sur le même champ, ou si l’adresse de la page le reçoit. Seuls les éléments qu’un visiteur peut voir sont comptés.
admin-listings-groups-field = Grouper par
admin-listings-groups-no-field = Ces types de contenu n’ont aucun champ par lequel grouper : il faut une référence, ou un champ de texte court, de nombre ou oui-non à une seule valeur.
admin-listings-groups-totals = Chiffres de chaque groupe
admin-listings-groups-total = Chiffre { $number }
admin-listings-groups-of = Du champ
admin-listings-groups-add-total = Ajouter un chiffre
admin-listings-groups-remove-total = Retirer le chiffre { $number }
admin-listings-groups-order = Ordre des groupes
admin-listings-groups-by-name = Par nom
admin-listings-groups-by-count = Par nombre d’éléments
admin-listings-groups-limit = Nombre maximal de groupes affichés
admin-listings-groups-figure-count = Nombre d’éléments
admin-listings-groups-figure-sum = Somme
admin-listings-groups-figure-average = Moyenne
admin-listings-groups-figure-minimum = Le plus petit ou le plus ancien
admin-listings-groups-figure-maximum = Le plus grand ou le plus récent

## Libellés des propriétés et des comparaisons.
admin-listings-on-title = Titre
admin-listings-on-published = Publié
admin-listings-on-author = Auteur
admin-listings-on-created = Créé
admin-listings-on-updated = Modifié
admin-listings-on-language = Langue
admin-listings-on-field = Un champ
admin-listings-op-eq = est
admin-listings-op-ne = n'est pas
admin-listings-op-in = est l'un de
admin-listings-op-contains = contient
admin-listings-op-gt = après / plus que
admin-listings-op-gte = à partir de / au moins
admin-listings-op-lt = avant / moins que
admin-listings-op-lte = jusqu'à / au plus
admin-listings-op-is-null = est vide
admin-listings-op-is-not-null = n'est pas vide
admin-listings-op-within-days = dans les derniers jours
admin-listings-op-upcoming = est encore à venir

## L'aperçu.
admin-listings-preview-heading = Aperçu
admin-listings-preview-intro = La première page telle que vous la verriez.
admin-listings-preview-loading = Chargement de l'aperçu…
admin-listings-preview-problems = Corrigez ceci pour voir les résultats :
admin-listings-preview-unavailable = Cette liste n'affiche rien : { $why }.
admin-listings-preview-failed = L'aperçu n'a pas pu être chargé.
admin-listings-preview-none = Rien ne correspond.
admin-listings-preview-more = D'autres résultats suivent sur les pages suivantes.
admin-listings-preview-partial = Les éléments auxquels mènent les références n’ont pas tous été examinés, car les règles d’accès décident de chacun séparément : les autres comptent comme non référencés.
admin-listings-preview-groups = Quand un visiteur choisit un groupe, ses éléments sont affichés :
admin-listings-preview-checked = Aucun total n'est affiché : les règles d'accès décident élément par élément.
admin-listings-preview-count = { $total ->
    [one] 1 résultat
   *[other] { NUMBER($total, useGrouping: "false") } résultats
}

admin-listings-feed-atom = Atom
admin-listings-feed-rss = RSS
