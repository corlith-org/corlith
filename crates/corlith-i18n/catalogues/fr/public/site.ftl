### Status: unreviewed machine translation.
### Les pages du site public.

site-by = Par { $owner }
site-entity-description = { $subtype } sur { $site } : { $title }
site-entity-description-owner = { $subtype } par { $owner } sur { $site } : { $title }
site-home-description = Les derniers contenus de { $site }.
site-home-empty = Rien n’a encore été publié.

## Terms.
site-term-description = { $set } : { $term } sur { $site }
site-term-below = Termes sous { $term }
site-term-filed = Classé sous { $term }
site-term-empty = Rien n’est encore classé sous ce terme.

## Listings.
site-listing-filter = Filtrer { $title }
site-listing-order = Ordre
site-listing-default = Par défaut
site-listing-any = Tous
site-listing-several = Séparez plusieurs valeurs par des virgules.

## Search.
site-search-results = Résultats
site-search-none = Aucun résultat. Essayez d’autres mots ou moins de mots.
site-search-prompt = Saisissez un ou plusieurs mots de trois lettres ou plus ; chaque mot doit être trouvé.
site-search-throttled = Vous avez fait de très nombreuses recherches. Veuillez attendre { $seconds ->
    [one] { NUMBER($seconds, useGrouping: "false") } seconde
   *[other] { NUMBER($seconds, useGrouping: "false") } secondes
  }, puis recommencez.

## Error pages.
site-error-403 = Accès refusé
site-error-404 = Page introuvable
site-error-419 = Page expirée
site-error-429 = Trop de requêtes
site-error-500 = Erreur du serveur
site-error-503 = Service indisponible
site-error-other = Une erreur est survenue
site-error-none = Aucune réponse du serveur
site-error-status = Erreur { NUMBER($status, useGrouping: "false") }
site-error-home = Aller à la page d’accueil
site-card-description = { $name } sur { $site }

## L’espace d’une personne connectée.
site-account-title = Votre compte
site-account-description = Vos pages sur { $site }.
site-account-address = Votre adresse e-mail :
site-account-address-manage = Confirmer ou changer votre adresse
site-account-empty = Il n’y a encore rien pour vous ici.

## A page a plugin closed.
site-closed-title = Cette page n’est pas ouverte à tous
site-closed-body = Vous ne pouvez pas voir cette page pour le moment.
site-closed-password = Saisir le mot de passe
site-closed-sign-in = Se connecter
