### Status: unreviewed machine translation.
### Le concepteur de pages : la barre, le canevas, les déplacements, les touches, l’enregistrement et les noms des éléments.

admin-design-title = Concevoir { $title }
admin-design-the-page = Page
admin-design-canvas = Canevas de la page
admin-design-canvas-empty-selection =
    { $count ->
        [one] La page, { $count } élément. La flèche vers le bas le choisit.
       *[other] La page, { $count } éléments. La flèche vers le bas choisit le premier.
    }
admin-design-count =
    { $count ->
        [one] { $count } élément
       *[other] { $count } éléments
    }
admin-design-parts-count =
    { $count ->
        [one] { $count } élément
       *[other] { $count } éléments
    }

## La barre.
admin-design-close = Fermer le concepteur
admin-design-parts-panel = Éléments et structure
admin-design-settings = Réglages de l’élément sélectionné
admin-design-devices = Taille d’écran
admin-design-device-wide = Grand écran
admin-design-device-tablet = Tablette
admin-design-device-phone = Téléphone
admin-design-undo = Annuler
admin-design-redo = Rétablir
admin-design-undo-step = Annuler : { $step }
admin-design-redo-step = Rétablir : { $step }
admin-design-publish = Publier
admin-design-publish-more = Autres façons d’enregistrer
admin-design-save-unpublished = Enregistrer sans publier
admin-design-discard = Abandonner mon brouillon
admin-design-discard-message = Vos modifications depuis le dernier enregistrement de la page pour tous seront perdues. Cette action est irréversible.
admin-design-discard-confirm = L’abandonner
admin-design-trail = Élément sélectionné

## Panneaux.
admin-design-add = Ajouter
admin-design-structure = Structure
admin-design-structure-empty = Il n’y a encore rien sur la page.
admin-design-parts-to-add = Éléments à ajouter
admin-design-add-help = Faites glisser un élément sur la page, ou appuyez dessus pour l’ajouter après celui qui est sélectionné, ou dans le cadre sélectionné s’il est vide.
admin-design-add-at = Prochain élément : { $place }.
admin-design-add-elsewhere = Choisir un autre endroit
admin-design-content-only = Vous pouvez modifier les textes, les images et les liens de cette page, mais ni sa structure ni son apparence.
admin-design-page-help = Sélectionnez un élément de la page pour le modifier.
admin-design-several-help = Plusieurs éléments sont sélectionnés. Ils peuvent être déplacés, dupliqués et supprimés ensemble.
admin-design-order = Ordre
admin-design-column = Colonne { $number }
admin-design-item-up = Monter { $name }
admin-design-item-down = Descendre { $name }
admin-design-looks-of = Apparence de { $name }
admin-design-size-space = Taille et espace
admin-design-width = Largeur
admin-design-inner-space = Espace intérieur
admin-design-background = Arrière-plan
admin-design-add-gradient = Ajouter un dégradé
admin-design-remove-gradient = Supprimer le dégradé
admin-design-stops = Couleurs du dégradé
admin-design-stop = Position de la couleur { $number }
admin-design-picture = Image
admin-design-picture-point = Point qui reste visible
admin-design-point-value = { $x } % en largeur, { $y } % en hauteur
admin-design-across = En largeur
admin-design-down = En hauteur
admin-design-number-of = { $name }, nombre
admin-design-percent = { $value } %

## L’élément sur le canevas.
admin-design-add-here = Ajouter ici
admin-design-add-after = Ajouter après { $name }
admin-design-move-part = Déplacer { $name }
admin-design-menu-of = Menu de { $name }
admin-design-width-of = Largeur de { $name }
admin-design-text-of = Texte de { $name }

## Le menu.
admin-design-menu-edit = Modifier le texte
admin-design-menu-move = Déplacer avec les flèches
admin-design-menu-move-to = Déplacer vers…
admin-design-menu-up = Monter
admin-design-menu-down = Descendre
admin-design-menu-add-after = Ajouter un élément après
admin-design-menu-add-inside = Ajouter un élément à l’intérieur
admin-design-menu-duplicate = Dupliquer
admin-design-menu-width = Modifier la largeur
admin-design-menu-around = Sélectionner { $name } autour
admin-design-menu-remove = Supprimer
admin-design-key-enter = Entrée
admin-design-key-delete = Suppr

## « Déplacer vers… ».
admin-design-move-to-title = Déplacer { $name } vers…
admin-design-move-by = À côté ou à l’intérieur de quel élément ?
admin-design-move-where = Où ?
admin-design-move-which = Laquelle de ses parties
admin-design-before = Avant
admin-design-after = Après
admin-design-inside = À l’intérieur
admin-design-move-here = Déplacer ici

## Touches.
admin-design-keys-title = Raccourcis clavier
admin-design-close-dialog = Fermer
admin-design-keys-arrows = Élément précédent ou suivant de la page
admin-design-keys-in-out = Autour d’un élément, ou à l’intérieur
admin-design-keys-several = Sélectionner plusieurs éléments voisins ; dans la structure, Espace aussi
admin-design-keys-edit = Modifier le texte, ou aller aux réglages
admin-design-keys-up = Quitter le texte, puis sélectionner ce qui entoure l’élément
admin-design-keys-move = Commencer un déplacement : les flèches choisissent un endroit, Entrée pose l’élément, Échap le remet
admin-design-keys-nudge = Monter, descendre, sortir d’une boîte ou y entrer
admin-design-keys-width = Modifier la largeur avec les flèches ; avec Maj, par plus grands pas
admin-design-keys-menu = Menu de l’élément
admin-design-keys-duplicate = Dupliquer
admin-design-keys-delete = Supprimer
admin-design-keys-undo = Annuler et rétablir
admin-design-keys-panels = Panneau suivant ou précédent
admin-design-keys-letters = Les lettres seules (M, W, H) sont des commandes sur la page et dans la structure
admin-design-moving-help = Les flèches choisissent un endroit, Entrée pose l’élément, Échap le remet.

## Où se trouve un élément, tel qu’on le dit.
admin-design-name-with-words = { $name } « { $words } »
admin-design-slot-column = { $name }, colonne { $number }
admin-design-slot-item = { $name }, { $item }
admin-design-place-first = premier dans { $holder }, { $number } sur { $count }
admin-design-place-after = après { $before }, dans { $holder }, { $number } sur { $count }
admin-design-where = { $number } sur { $count } dans { $holder }

## Ce qui est dit quand quelque chose est fait.
admin-design-said-added = { $name } : ajout { $place }
admin-design-said-add-here = Choisissez un élément à ajouter { $place }
admin-design-said-moved = { $name } : déplacement { $place }
admin-design-said-stays = { $name } reste à sa place
admin-design-said-no-place = Il n’y a pas d’endroit dans cette direction
admin-design-said-removed = { $name } : suppression faite
admin-design-said-removed-now = { $name } : suppression faite. Maintenant sur { $next }
admin-design-said-duplicated = { $name } : copie faite
admin-design-said-item-moved = { $name } est maintenant { $number } sur { $count }
admin-design-said-undone = Annulé : { $step }
admin-design-said-redone = Rétabli : { $step }
admin-design-said-nothing-to-undo = Rien à annuler
admin-design-said-nothing-to-redo = Rien à rétablir
admin-design-said-selected = { $name }, { $where }
admin-design-said-count =
    { $count ->
        [0] Rien n’est sélectionné
        [one] { $count } élément sélectionné
       *[other] { $count } éléments sélectionnés
    }
admin-design-said-page = La page
admin-design-said-moving = Déplacement de { $name }, { $place }. Les flèches choisissent un endroit, Entrée pose l’élément, Échap le remet.
admin-design-said-place = { $place }
admin-design-said-place-passed = { $place }. Endroits passés : { $why }
admin-design-said-no-further = Plus d’endroit dans cette direction. { $why }
admin-design-said-put-back = { $name } est de retour à sa place
admin-design-said-published = Page publiée
admin-design-said-saved = Enregistré sans publier

## Pourquoi quelque chose n’est pas possible.
admin-design-reason-missing = Cet élément ou cet endroit n’existe plus.
admin-design-reason-inside-itself = Un élément ne peut pas aller à l’intérieur de lui-même.
admin-design-reason-holds-nothing = Cet élément ne peut pas en contenir d’autres.
admin-design-reason-too-deep = Les éléments peuvent être imbriqués sur 8 niveaux au plus.
admin-design-reason-too-many = Une page peut avoir 1 000 éléments au plus.
admin-design-reason-id-taken = Un élément avec cet identifiant est déjà sur la page.
admin-design-reason-other-part = C’est le contenu d’un autre élément.
admin-design-reason-holds-parts = Il contient encore des éléments : déplacez-les ou supprimez-les d’abord.
admin-design-reason-follows = Cette traduction montre la conception de l’original : son apparence se modifie là-bas.
admin-design-reason-content-only = Vous pouvez modifier le contenu de cette page, mais ni sa structure ni son apparence.

## Les étapes de l’historique.
admin-design-step-insert = ajout
admin-design-step-remove = suppression
admin-design-step-move = déplacement
admin-design-step-content = modification du contenu
admin-design-step-style = modification de l’apparence
admin-design-step-part = modification des réglages
admin-design-step-page = modification des réglages de la page
admin-design-step-duplicate = copie
admin-design-step-width = modification de la largeur
admin-design-step-reorder = changement d’ordre
admin-design-step-other = plusieurs modifications

## Enregistrement.
admin-design-save-changed = Pas encore enregistré
admin-design-save-saving = Enregistrement…
admin-design-save-publishing = Publication…
admin-design-save-saved = Brouillon enregistré
admin-design-save-kept = Enregistré
admin-design-save-not = Non enregistré
admin-design-save-failed = Vos modifications ne sont pas enregistrées.
admin-design-save-unreachable = Le serveur n’a pas pu être joint.
admin-design-save-unreadable = La réponse du serveur n’a pas pu être lue.
admin-design-unreachable-help = Elles sont toujours ici et seront renvoyées automatiquement.
admin-design-refused-help = Elles sont toujours ici. Corrigez ce qui est indiqué : elles seront alors renvoyées.
admin-design-try-again = Réessayer
admin-design-signed-out = Vous êtes déconnecté.
admin-design-signed-out-help = Vos modifications sont toujours ici. Connectez-vous dans la nouvelle fenêtre, puis revenez : elles seront alors enregistrées.
admin-design-sign-in = Se connecter
admin-design-elsewhere = Une autre fenêtre a enregistré entre-temps un brouillon de cette page.
admin-design-elsewhere-help = Les deux existent encore : l’autre brouillon sur le serveur, le vôtre ici. Si vous chargez l’autre brouillon, « Annuler » vous rend le vôtre. Si vous gardez le vôtre, l’autre brouillon est définitivement remplacé.
admin-design-elsewhere-unlike = L’autre brouillon ne peut pas être chargé à la place du vôtre, car un seul des deux suit la mise en page de l’original. Ouvrez la page dans une nouvelle fenêtre pour le consulter.
admin-design-elsewhere-load = Charger l’autre brouillon
admin-design-elsewhere-keep = Garder le mien
admin-design-step-other-draft = Charger le brouillon d’une autre fenêtre
admin-design-said-loaded-other = L’autre brouillon est chargé. « Annuler » vous rend le vôtre.
admin-design-said-kept-mine = Votre brouillon est gardé à la place de l’autre.
admin-design-changed = Quelqu’un d’autre a modifié cette page.
admin-design-changed-help = Votre brouillon est conservé, mais il ne peut pas être publié par-dessus cette version. Ouvrez la nouvelle version : vous pourrez choisir entre elle et votre brouillon.
admin-design-changed-open = Ouvrir la nouvelle version
admin-design-leave-title = Quitter sans enregistrer ?
admin-design-leave-message = Vos dernières modifications n’ont pas pu être enregistrées. Si vous quittez maintenant, elles seront perdues.
admin-design-leave = Quitter sans enregistrer

## Un brouillon antérieur.
admin-design-copy-title = Reprendre votre brouillon ?
admin-design-copy-from = Vous avez des modifications non publiées de cette page, datant de
admin-design-copy-conflict = Quelqu’un d’autre a modifié la page depuis. Publier votre brouillon remplacera ses modifications.
admin-design-copy-continue = Reprendre mon brouillon
admin-design-copy-discard = L’abandonner

## Nouveaux éléments.
admin-design-new-heading = Nouveau titre
admin-design-new-text = Écrivez quelque chose ici.
admin-design-new-button = Bouton
admin-design-new-label = Nom
admin-design-new-item = Titre { $number }

## Sortes d’éléments.
admin-design-kind-paragraph = Paragraphe
admin-design-kind-heading = Titre
admin-design-kind-list = Liste
admin-design-kind-quote = Citation
admin-design-kind-code = Code
admin-design-kind-table = Tableau
admin-design-kind-image = Image
admin-design-kind-file = Fichier
admin-design-kind-embed = Contenu intégré
admin-design-kind-separator = Ligne
admin-design-kind-group = Groupe
admin-design-kind-columns = Colonnes
admin-design-kind-box = Boîte
admin-design-kind-spacer = Espace
admin-design-kind-button = Bouton
admin-design-kind-icon = Icône
admin-design-kind-icon-list = Liste à icônes
admin-design-kind-video = Vidéo
admin-design-kind-audio = Son
admin-design-kind-shape-text = Texte sur une ligne
admin-design-kind-notice = Avis
admin-design-kind-tabs = Onglets
admin-design-kind-accordion = Accordéon
admin-design-kind-slides = Diapositives
admin-design-kind-flip = Boîte à deux faces
admin-design-kind-side-panel = Panneau latéral
admin-design-kind-hint = Info-bulle
admin-design-kind-counter = Compteur
admin-design-kind-progress = Progression
admin-design-kind-rating = Note
admin-design-kind-countdown = Compte à rebours
admin-design-kind-chart = Graphique
admin-design-kind-gallery = Galerie
admin-design-kind-compare = Comparaison d’images
admin-design-kind-map = Carte
admin-design-kind-listing = Liste de contenus
admin-design-kind-menu = Menu
admin-design-kind-terms = Termes
admin-design-kind-search = Recherche
admin-design-kind-trail = Fil d’Ariane
admin-design-kind-site = Identité du site
admin-design-kind-item = Champ du contenu
admin-design-kind-piece = Pièce
admin-design-kind-changing-text = Texte changeant

admin-design-live-looking = Recherche en cours…
admin-design-live-nothing = Les visiteurs ne voient rien ici pour l’instant.
