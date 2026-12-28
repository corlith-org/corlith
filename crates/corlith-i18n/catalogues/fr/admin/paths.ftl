### Status: unreviewed machine translation.
### Adresses : alias, motifs, réglages et redirections.

admin-paths-nav = Adresses
admin-paths-nav-aliases = Alias
admin-paths-nav-patterns = Motifs
admin-paths-nav-redirects = Redirections

## Alias.
admin-paths-state-queued = En attente de démarrage
admin-paths-state-running = En cours
admin-paths-state-done = Terminée
admin-paths-state-failed = Échouée
admin-paths-all-types = tous les types de contenu et ensembles de termes
admin-paths-regeneration = Régénération de { $scope }
admin-paths-progress = { $state } : { NUMBER($done, useGrouping: "false") } sur { NUMBER($total, useGrouping: "false") } éléments vérifiés, { NUMBER($changed, useGrouping: "false") } modifiés.
admin-paths-progress-label = Progression de la régénération
admin-paths-regenerate = Régénérer les alias
admin-paths-regenerate-of = Régénérer les alias de
admin-paths-regenerate-help = Réécrit les alias générés à partir des motifs. Les alias définis à la main sont conservés ; les anciennes adresses redirigent.
admin-paths-all-types-option = Tous les types de contenu et ensembles de termes
admin-paths-edit-address = Modifier l'adresse { $path }
admin-paths-address = Adresse
admin-paths-title = Adresses
admin-paths-description = Les adresses (alias) auxquelles on accède au contenu, comment elles sont générées et ce qu'il advient des anciennes.
admin-paths-search = Rechercher dans les adresses
admin-paths-search-label = Rechercher dans les adresses et les titres
admin-paths-reset = Réinitialiser
admin-paths-empty = Aucun contenu n'a encore d'adresse.
admin-paths-empty-search = Aucune adresse ne correspond à cette recherche.
admin-paths-content = Contenu
admin-paths-unseen-item = (supprimé, ou qui ne vous est pas montré)
admin-paths-collisions = Adresses désignant plusieurs éléments
admin-paths-collisions-help = Elles ont été enregistrées avant que le site ne les refuse, et une seule de chaque peut répondre. Donnez une nouvelle adresse aux autres.
admin-paths-collision-redirect = Une redirection créée à la main
admin-paths-set = Définition
admin-paths-manual = Manuelle
admin-paths-generated = Générée
admin-paths-changed = Modifiée
admin-paths-delete = Supprimer l'adresse { $path }
admin-paths-delete-title = Supprimer l'adresse { $path } ?
admin-paths-delete-message = L'adresse redirige alors vers le contenu, afin que les liens qui y mènent continuent de fonctionner.

## Motifs.
admin-paths-patterns-for = Motifs pour { $label }
admin-paths-pattern-alias = Motif d'adresse
admin-paths-pattern-title = Motif du titre de page
admin-paths-pattern-description = Motif de description
admin-paths-tokens-help = Jetons : { $tokens }
admin-paths-patterns-title = Motifs d'adresse
admin-paths-patterns-description = Un motif est un texte avec des jetons entre accolades. Laissez un motif vide pour n'en avoir aucun. Les adresses générées suivent le motif à l'enregistrement d'un contenu ou d'un terme ; les enfants d'un terme suivent quand il est déplacé.
admin-paths-tokens = Jetons
admin-paths-no-tokens = Aucun jeton n'est disponible.
admin-paths-no-types = Il n'y a pas de types de contenu.
admin-paths-no-term-sets = Il n'y a pas d'ensembles de termes.
admin-paths-content-types = Types de contenu
admin-paths-term-sets = Ensembles de termes
admin-paths-term-set-option = Ensemble de termes : { $label }

## Réglages.
admin-paths-case-redirect = Rediriger vers l'orthographe enregistrée
admin-paths-case-not-found = Répondre introuvable
admin-paths-settings-title = Réglages des adresses
admin-paths-settings-description = Comment les adresses sont écrites, et ce qui est indiqué aux moteurs de recherche.
admin-paths-transliterate = Transformer les lettres accentuées et non latines en lettres simples dans les adresses générées
admin-paths-case = Une adresse avec la mauvaise casse
admin-paths-case-help = Ce que reçoit un visiteur qui saisit une adresse avec des majuscules et minuscules différentes de celles enregistrées.
admin-paths-sitemap = Publier un plan du site
admin-paths-sitemap-help = Liste la page d'accueil et chaque élément qu'un visiteur non connecté peut consulter, sauf ceux masqués aux moteurs de recherche.
admin-paths-robots = robots.txt
admin-paths-robots-restore = Rétablir le robots.txt par défaut
admin-paths-redirects-per-item = Anciennes adresses conservées par page
admin-paths-redirects-per-item-help = Quand l’adresse d’une page change, l’ancienne redirige vers elle. Chaque page conserve ce nombre de ses anciennes adresses les plus récentes (1 à 1000) ; les plus anciennes cessent de rediriger.
admin-paths-view = Voir
admin-paths-the-sitemap = le plan du site
admin-paths-and = et
admin-paths-as-seen = tels que les voient les visiteurs et les moteurs de recherche.

## Redirections.
admin-redirects-old = Ancienne adresse
admin-redirects-old-help = Un chemin de ce site, comme /old-page.
admin-redirects-goes-to = Mène à
admin-redirects-goes-to-external = Un chemin de ce site, ou une adresse http(s) ailleurs.
admin-redirects-goes-to-local = Un chemin de ce site. Une adresse ailleurs demande la permission restreinte de créer des redirections vers d'autres sites.
admin-redirects-prune = Supprimer les redirections automatiques inutilisées
admin-redirects-unused = Inutilisée depuis au moins (jours)
admin-redirects-unused-help = Seules les redirections créées automatiquement et inutilisées depuis aussi longtemps sont supprimées.
admin-redirects-prune-button = Supprimer les inutilisées…
admin-redirects-prune-title = Supprimer les redirections automatiques inutilisées ?
admin-redirects-prune-message = Chaque redirection automatique non utilisée depuis { NUMBER($days, useGrouping: "false") } jours est supprimée définitivement.
admin-redirects-title = Redirections
admin-redirects-description = Envoyez les visiteurs d'une ancienne adresse vers une nouvelle. Changer une adresse crée aussi une redirection d'elle-même.
admin-redirects-add = Ajouter une redirection
admin-redirects-add-button = Ajouter la redirection
admin-redirects-search = Rechercher dans les redirections
admin-redirects-search-label = Rechercher dans les adresses
admin-redirects-reset = Réinitialiser
admin-redirects-empty = Aucune redirection pour l'instant.
admin-redirects-empty-search = Aucune redirection ne correspond à cette recherche.
admin-redirects-edit = Modifier la redirection depuis { $source }
admin-redirects-kind = Sorte
admin-redirects-made = Créée
admin-redirects-automatic = Automatique
admin-redirects-by-hand = À la main
admin-redirects-hits = Accès
admin-redirects-last-used = Dernière utilisation
admin-redirects-never = Jamais
admin-redirects-delete = Supprimer la redirection depuis { $source }
admin-redirects-delete-title = Supprimer la redirection depuis { $source } ?
admin-redirects-delete-message = Les visiteurs qui utilisent l'ancienne adresse obtiendront une page introuvable.
admin-redirects-clean-up = Nettoyage

## The pages of plugins.
admin-paths-nav-plugins = Pages des extensions
admin-paths-plugins-title = Adresses des pages d’extensions
admin-paths-plugins-description = L’endroit du site où répondent les pages publiques des extensions. Les liens et les moteurs de recherche suivent un changement aussitôt.
admin-paths-plugins-empty = Aucune extension active n’a de pages publiques.
admin-paths-plugins-page = Adresse de { $address }
admin-paths-plugins-proposed = L’extension propose { $address }. Gardez les parties entre accolades. Vide : seulement à sa propre adresse.
admin-paths-plugins-taken = Inutilisée : une autre page a cette adresse
admin-paths-plugins-saved = Les adresses ont été enregistrées.
