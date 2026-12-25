### Status: unreviewed machine translation.
### Formats de texte : ce que chacun conserve, et qui peut l'utiliser.

admin-formats-title = Formats de texte
admin-formats-description = Un format de texte décide de ce que devient le texte d'un auteur : quel balisage est conservé, lequel est supprimé. Tout le reste est supprimé par l'assainisseur, quel que soit le format.
admin-formats-empty = Aucun format de texte.
admin-formats-format = Format
admin-formats-key = Clé
admin-formats-keeps = Conserve
admin-formats-elements = { $count ->
    [one] { NUMBER($count, useGrouping: "false") } élément
   *[other] { NUMBER($count, useGrouping: "false") } éléments
}
admin-formats-more-than-basic = Plus que le HTML de base
admin-formats-filters = Filtres
admin-formats-who = Qui peut l'utiliser
admin-formats-admins-only = Administrateurs uniquement
admin-formats-version = Version

## Le formulaire d'un format.
admin-formats-filter-escape-text = Échapper tout le balisage (texte brut)
admin-formats-filter-line-breaks = Paragraphes et sauts de ligne à partir des lignes vides et des retours à la ligne
admin-formats-filter-markdown = Markdown
admin-formats-filter-auto-link = Liens pour les adresses web et e-mail nues
admin-formats-filter-heading-ids = Ancres sur les titres
admin-formats-limit-input = Plus grand texte (octets)
admin-formats-limit-output = Plus grande sortie rendue (octets)
admin-formats-limit-depth = Imbrication maximale des éléments
admin-formats-limit-elements = Maximum d'éléments
admin-formats-form-description = Format de texte { $name }, version { $version }. Les modifications sont consignées dans le journal d'audit.
admin-formats-all = Tous les formats de texte
admin-formats-restricted-title = Ce format conserve plus que le HTML de base
admin-formats-restricted-text = Seuls les administrateurs peuvent autoriser son utilisation, jamais aux visiteurs non connectés.
admin-formats-stricter-title = Vous pouvez rendre ce format plus strict
admin-formats-stricter-text = Lui faire conserver davantage (éléments, attributs, sortes de liens, hôtes d'images, limites plus grandes) demande un administrateur.
admin-formats-form-label = Format de texte
admin-formats-name-shown = Nom affiché aux auteurs
admin-formats-trusted-only = Destiné aux rôles de confiance uniquement
admin-formats-trusted-only-help = Un repère pour les administrateurs ; qui peut utiliser le format se décide plus bas.
admin-formats-filters-help = Appliqués dans cet ordre, avant l'assainisseur (qui s'exécute toujours en dernier).
admin-formats-raw-html = HTML écrit dans le Markdown
admin-formats-raw-html-escape = Affiché comme texte
admin-formats-raw-html-sanitise = Conservé là où ce format le permet
admin-formats-elements-kept = Éléments conservés
admin-formats-elements-kept-help = Tout le reste est supprimé ; son texte est conservé.
admin-formats-attribute-on = { $attribute } sur { $element }
admin-formats-global-attributes = Attributs conservés sur chaque élément
admin-formats-links = Liens et images
admin-formats-scheme = Adresses { $scheme } :
admin-formats-relative = Adresses de ce site (adresses relatives)
admin-formats-nofollow = Demander aux moteurs de recherche de ne pas suivre les liens vers d’autres sites
admin-formats-blank = Les liens peuvent s'ouvrir dans une nouvelle fenêtre
admin-formats-keep-heading-ids = Conserver les ancres sur les titres
admin-formats-no-image-hosts = Les images viennent uniquement de ce site (les réglages du site n'autorisent aucun autre hôte d'images).
admin-formats-image-host = Images depuis https://{ $host }
admin-formats-max-dimension = Plus grande largeur ou hauteur d'image (pixels)
admin-formats-max-dimension-help = Les tailles supérieures sont supprimées. Les images sont toujours chargées paresseusement et sans référent.
admin-formats-limits = Limites
admin-formats-save = Enregistrer le format
admin-formats-who-form = Qui peut utiliser ce format
admin-formats-who-help = Les rôles d'administrateur peuvent toujours l'utiliser.
admin-formats-admin-badge = Les rôles d'administrateur détiennent toutes les permissions
admin-formats-confirm = Je comprends que tout utilisateur connecté pourra utiliser ce format
admin-formats-save-who = Enregistrer qui peut l'utiliser
