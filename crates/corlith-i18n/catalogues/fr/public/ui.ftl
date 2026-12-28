### Status: unreviewed machine translation.
### Composants partagés des pages publiques (aussi utilisés par l'administration).

## Navigation landmarks.
ui-breadcrumb = Fil d’Ariane
ui-languages = Langues
ui-pagination = Pagination

## Pages of results.
ui-pagination-showing = Affichage de { NUMBER($first, useGrouping: "false") } à { NUMBER($last, useGrouping: "false") } sur { NUMBER($total, useGrouping: "false") }
ui-pagination-page = Page { NUMBER($page, useGrouping: "false") } sur { NUMBER($pages, useGrouping: "false") }
ui-pagination-page-only = Page { NUMBER($page, useGrouping: "false") }

## Messages that arrive with a page.
ui-flash-success = Succès
ui-flash-info = Information
ui-flash-warning = Avertissement
ui-flash-error = Erreur
ui-flash-dismiss = Fermer le message

## Search.
ui-search-site = Rechercher dans le site
ui-search-again = Rechercher à nouveau
ui-search-field = Rechercher

## Listings.
ui-listing-empty = Rien à afficher pour le moment.
ui-listing-first = Première page
ui-listing-count = { $count ->
    [one] { NUMBER($count, useGrouping: "false") } résultat
   *[other] { NUMBER($count, useGrouping: "false") } résultats
  }
ui-listing-more = Plus
ui-listing-feed = Flux
ui-listing-group-none = Sans
ui-listing-group-count = Nombre
ui-listing-group-sum = { $field }, total
ui-listing-group-average = { $field }, moyenne
ui-listing-group-minimum = { $field }, à partir de
ui-listing-group-maximum = { $field }, jusqu’à
ui-listing-groups-more = Il y a plus de groupes qu’il n’en est affiché ici.
ui-listing-groups-withheld = Aucun nombre n’est affiché : il y a plus d’éléments qu’il n’est possible d’en compter pour vous.

## The frame of every public page.
ui-shell-skip = Aller au contenu principal
ui-shell-to-top = Retour en haut
ui-shell-sections = Sur cette page
ui-shell-main-menu = Principal
ui-shell-footer-menu = Pied de page
ui-shell-account = Compte
ui-shell-administration = Administration
ui-shell-log-in = Se connecter
ui-shell-log-out = Se déconnecter
ui-shell-previewing = Vous prévisualisez le thème { $theme }. Vous seul le voyez, dans cette session.
ui-shell-end-preview = Terminer l’aperçu
ui-shell-shared-preview = Aperçu d’un contenu non publié
ui-shell-shared-preview-body = Il montre la dernière version enregistrée et peut encore changer. Ce lien fonctionne jusqu’au
ui-shell-shared-preview-end = , ou jusqu’à la publication de cette version.
ui-shell-zone-announcement = Annonce
ui-shell-zone-feature = À la une
ui-shell-zone-before-content = Avant le contenu
ui-shell-zone-after-content = Après le contenu
ui-shell-zone-sidebar-start = Barre latérale de début
ui-shell-zone-sidebar-end = Barre latérale de fin

## Authenticator codes.
ui-qr-code = Code QR pour votre application d’authentification
ui-recovery-title = Vos codes de récupération
ui-recovery-intro = Conservez-les en lieu sûr, par exemple dans un gestionnaire de mots de passe. Ils ne sont affichés qu’une seule fois. Chacun ne fonctionne qu’une fois, à la place d’un code d’authentification, si vous perdez votre appareil.
ui-recovery-list = Codes de récupération
ui-recovery-copied = Copié
ui-recovery-copy = Tout copier

## Links in formatted text, checked in the browser (the editor and the page).
ui-link-invalid = Saisissez une adresse valide.
ui-link-scheme = Les liens vers des adresses { $scheme }: ne sont pas autorisés ici.
ui-link-invalid-email = Saisissez une adresse e-mail valide.
ui-link-invalid-web = Saisissez une adresse web valide.
ui-link-relative = Les liens vers des pages de ce site ne sont pas autorisés ici.
ui-link-unknown = Utilisez une adresse web (https://…), une adresse e-mail (mailto:…) ou un chemin de ce site (/…).

## JSON typed into a text area.
ui-json-object = Doit être un objet JSON.
ui-json-invalid = JSON invalide : { $reason }

## A time less than a minute ago.
ui-time-just-now = à l’instant
