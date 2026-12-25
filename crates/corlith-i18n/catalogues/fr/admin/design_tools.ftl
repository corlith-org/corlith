### Status: unreviewed machine translation.
### Les outils du concepteur de pages : ajout, structure, presse-papiers, recherche, historique, préférences et problèmes.

## The add list.
admin-design-group-favourites = Favoris
admin-design-group-common = Courants
admin-design-group-layout = Mise en page
admin-design-group-text = Textes
admin-design-group-inside = Avec des éléments à l’intérieur
admin-design-group-values = Nombres et temps
admin-design-group-site = Du site
admin-design-group-packages = Des paquets
admin-design-add-find = Chercher un élément
admin-design-add-found =
    { $count ->
        [0] Aucun élément ne porte ce nom
        [one] { $count } élément trouvé
       *[other] { $count } éléments trouvés
    }
admin-design-add-results = Éléments trouvés
admin-design-favourite = Favori : { $name }
admin-design-words-heading = titre intertitre
admin-design-words-paragraph = texte mots
admin-design-words-image = image photo
admin-design-words-button = lien appel à l’action
admin-design-words-box = conteneur section cadre
admin-design-words-columns = grille côte à côte
admin-design-words-spacer = écart distance
admin-design-words-separator = séparateur trait
admin-design-words-list = puces numéros points
admin-design-words-icon-list = puces coches icônes avantages
admin-design-words-quote = témoignage
admin-design-words-notice = alerte message avertissement
admin-design-words-accordion = questions réponses replier
admin-design-words-slides = carrousel diaporama
admin-design-words-hint = infobulle
admin-design-words-side-panel = tiroir fenêtre
admin-design-words-rating = étoiles avis
admin-design-words-chart = graphique camembert barres
admin-design-words-trail = fil d’Ariane
admin-design-words-site = logo nom slogan
admin-design-new-before = Nous faisons
admin-design-new-word = mot { $number }

## A new picture.
admin-design-picture-title = Ajouter une image
admin-design-picture-file = Fichier de l’image
admin-design-picture-alt = Ce que montre l’image
admin-design-picture-alt-help = Lu aux personnes qui ne la voient pas, et affiché si elle ne se charge pas.
admin-design-picture-choose = Choisissez d’abord un fichier d’image.
admin-design-picture-alt-needed = Dites en quelques mots ce que montre l’image.
admin-design-picture-add = Ajouter l’image

## The structure.
admin-design-structure-find = Chercher dans la structure
admin-design-structure-found =
    { $count ->
        [0] Rien sur la page ne contient ces mots
        [one] { $count } élément trouvé
       *[other] { $count } éléments trouvés
    }
admin-design-open-all = Tout ouvrir
admin-design-close-all = Tout fermer
admin-design-said-all-open = Tous les éléments sont ouverts
admin-design-said-all-closed = Tous les éléments sont fermés
admin-design-name-of = Nom de { $name }
admin-design-said-renamed = L’élément s’appelle maintenant { $name }
admin-design-hide-here = Masquer pendant la modification
admin-design-show-here = Afficher pendant la modification
admin-design-hide-or-show = Masquer ou afficher pendant la modification
admin-design-hidden-here = masqué pendant la modification
admin-design-said-hidden = { $name } masqué pendant que vous modifiez. Les visiteurs le voient toujours.
admin-design-said-shown = { $name } de nouveau affiché
admin-design-hidden-count =
    { $count ->
        [one] { $count } élément est masqué ici ; les visiteurs le voient toujours.
       *[other] { $count } éléments sont masqués ici ; les visiteurs les voient toujours.
    }
admin-design-show-all = Tout afficher
admin-design-sign-motion = S’anime en apparaissant
admin-design-sign-position = Placé librement
admin-design-sign-conditions = Montré à certains visiteurs seulement
admin-design-sign-device = Masqué sur certains écrans

## Copying and pasting.
admin-design-menu-copy = Copier
admin-design-menu-cut = Couper
admin-design-menu-paste = Coller après
admin-design-menu-copy-look = Copier l’apparence
admin-design-menu-reset-look = Réinitialiser l’apparence
admin-design-menu-rename = Renommer
admin-design-copy-page = Copier toute la page
admin-design-empty-page = Vider la page
admin-design-said-emptied = La page est vide. Annuler ramène ses éléments.
admin-design-said-copied = { $name } copié
admin-design-said-copied-page = Toute la page est copiée
admin-design-said-cut = { $name } coupé
admin-design-said-copy-keys = Le navigateur n’a pas permis de copier d’ici. Appuyez sur Ctrl ou ⌘ et C.
admin-design-said-paste-keys = Le navigateur n’a pas permis de coller d’ici. Appuyez sur Ctrl ou ⌘ et V.
admin-design-said-pasted = { $name } collé { $place }
admin-design-said-pasted-plain = { $name } collé en texte simple { $place }
admin-design-said-paste-empty = Il n’y a rien à coller.
admin-design-said-paste-nothing = Rien de cela ne peut être mis sur la page.
admin-design-said-paste-large = C’est trop pour un seul collage. Collez-le en plusieurs morceaux.
admin-design-said-paste-newer = Ceci a été copié sur un site avec un Corlith plus récent et ne peut pas être lu ici.
admin-design-said-left-out = Laissé de côté : { $what }
admin-design-paste-note = Ce qui a été collé
admin-design-paste-keep = Garder les titres, listes, gras et liens
admin-design-paste-plain = Utiliser le texte simple
admin-design-close-note = Fermer cette note
admin-design-said-look-copied = Apparence de { $name } copiée
admin-design-said-look-where = Sélectionnez l’élément qui doit avoir l’apparence, puis collez.
admin-design-said-look-pasted = { $name } a l’apparence copiée, autant que possible
admin-design-said-look-none = Il n’a pas d’apparence propre.
admin-design-said-look-reset = { $name } a de nouveau l’apparence du thème
admin-design-place-of = Place pour { $kind }
admin-design-place-of-words = Place pour { $kind } : { $words }
admin-design-left-scripts =
    { $count ->
        [one] { $count } script ou style
       *[other] { $count } scripts ou styles
    }
admin-design-left-embeds =
    { $count ->
        [one] { $count } page ou lecteur intégré
       *[other] { $count } pages ou lecteurs intégrés
    }
admin-design-left-fields =
    { $count ->
        [one] { $count } champ ou bouton de formulaire
       *[other] { $count } champs ou boutons de formulaire
    }
admin-design-left-hidden =
    { $count ->
        [one] { $count } texte masqué
       *[other] { $count } textes masqués
    }
admin-design-left-deep =
    { $count ->
        [one] { $count } morceau imbriqué trop profondément
       *[other] { $count } morceaux imbriqués trop profondément
    }
admin-design-left-pictures =
    { $count ->
        [one] { $count } image (ajoutez-la depuis votre ordinateur)
       *[other] { $count } images (ajoutez-les depuis votre ordinateur)
    }
admin-design-left-links =
    { $count ->
        [one] { $count } lien inutilisable ici
       *[other] { $count } liens inutilisables ici
    }
admin-design-left-parts =
    { $count ->
        [one] { $count } élément que cette page ne peut pas avoir
       *[other] { $count } éléments que cette page ne peut pas avoir
    }
admin-design-left-places =
    { $count ->
        [one] { $count } fichier ou liste de l’autre site (une boîte vide garde sa place)
       *[other] { $count } fichiers ou listes de l’autre site (des boîtes vides gardent leur place)
    }
admin-design-left-settings =
    { $count ->
        [one] { $count } réglage qui n’existe pas ici
       *[other] { $count } réglages qui n’existent pas ici
    }
admin-design-left-columns =
    { $count ->
        [one] { $count } colonne de tableau, au-delà des 8 possibles
       *[other] { $count } colonnes de tableaux, au-delà des 8 possibles
    }
admin-design-left-cut =
    { $count ->
        [one] { $count } texte raccourci, car trop long
       *[other] { $count } textes raccourcis, car trop longs
    }
admin-design-left-characters =
    { $count ->
        [one] { $count } caractère invisible
       *[other] { $count } caractères invisibles
    }
admin-design-left-marks =
    { $count ->
        [one] { $count } style de texte que cette page n’autorise pas
       *[other] { $count } styles de texte que cette page n’autorise pas
    }
admin-design-left-levels =
    { $count ->
        [one] { $count } niveau de liste
       *[other] { $count } niveaux de listes
    }
admin-design-left-looks = couleurs, polices et tailles

## The finder.
admin-design-find = Tout chercher
admin-design-find-keys = Tout chercher ({ $keys })
admin-design-find-label = Chercher un élément, une commande ou une page
admin-design-find-results = Ce qui a été trouvé
admin-design-find-count =
    { $count ->
        [0] Rien trouvé
        [one] { $count } résultat
       *[other] { $count } résultats
    }
admin-design-find-parts = Sur cette page
admin-design-find-commands = Commandes
admin-design-find-add = Ajouter
admin-design-find-content = Autres contenus
admin-design-find-admin = Administration
admin-design-find-add-one = Ajouter { $name }
admin-design-find-to-add = Éléments à ajouter
admin-design-find-device = Taille d’écran : { $name }
admin-design-find-content-failed = La recherche dans les autres contenus a échoué.

## History and versions.
admin-design-history = Historique
admin-design-side-close = Fermer { $name }
admin-design-history-session = Cette session
admin-design-history-opened = Ouverture du concepteur
admin-design-history-undone = annulé
admin-design-step-of = { $step } : { $name }
admin-design-said-went = Retour à : { $step }
admin-design-versions = Versions enregistrées
admin-design-versions-help = Choisissez une version pour la voir, la comparer et la rétablir.
admin-design-versions-none = Aucune version n’est encore enregistrée.
admin-design-versions-loading = Chargement…
admin-design-versions-missing = Les versions enregistrées ne peuvent pas encore être montrées ici.
admin-design-versions-signed-out = Vous êtes déconnecté. Reconnectez-vous pour voir les versions enregistrées.
admin-design-versions-unreachable = Les versions enregistrées n’ont pas pu être chargées.
admin-design-versions-newer = Cette version a été faite avec un concepteur plus récent et ne peut pas être montrée ici.
admin-design-versions-unreadable = Cette version ne peut pas être lue.
admin-design-versions-all = Toutes les versions
admin-design-version-of = Version du { $when }
admin-design-version-present = Votre travail actuel
admin-design-version-current = En ligne
admin-design-version-pending = En attente
admin-design-version-nobody = Auteur inconnu
admin-design-compare-with = Comparer avec
admin-design-compare-shown = Affichée sur la page
admin-design-compare-count =
    { $count ->
        [0] Aucune différence
        [one] { $count } différence
       *[other] { $count } différences
    }
admin-design-comparing = { $version } : à regarder, pas à modifier
admin-design-change-added = ajouté
admin-design-change-removed = retiré
admin-design-change-inside =
    { $count ->
        [one] { $how }, avec { $count } élément à l’intérieur
       *[other] { $how }, avec { $count } éléments à l’intérieur
    }
admin-design-change-content = contenu modifié
admin-design-change-look = apparence modifiée
admin-design-change-settings = réglages modifiés
admin-design-change-moved = déplacé
admin-design-change-page = Réglages de la page modifiés
admin-design-restore = Rétablir cette version
admin-design-restore-title = Rétablir cette version ?
admin-design-restore-message = Elle prend la place de votre travail actuel. Annuler le ramène, et les visiteurs ne voient rien tant que vous ne publiez pas.
admin-design-restore-message-follows = Ses éléments prennent la place de votre travail actuel ; l’apparence reste celle de l’original. Annuler ramène votre travail, et les visiteurs ne voient rien tant que vous ne publiez pas.
admin-design-said-restored = { $version } est sur la page. Annuler ramène votre travail.

## More steps of the history.
admin-design-step-cut = couper
admin-design-step-paste = coller
admin-design-step-look = coller l’apparence
admin-design-step-look-reset = réinitialiser l’apparence
admin-design-step-rename = renommer
admin-design-step-restore = rétablir une version

## More keys.
admin-design-keys-clipboard = Copier, couper et coller des éléments ; sans sélection, copier la page
admin-design-keys-hide = Masquer l’élément pendant la modification, ou l’afficher
admin-design-keys-rename = Renommer l’élément, dans la structure
admin-design-keys-find = Chercher un élément, une commande ou une page

## Preferences.
admin-design-prefs = Préférences
admin-design-prefs-scheme = Couleurs de l’éditeur
admin-design-prefs-scheme-system = Comme l’ordinateur
admin-design-prefs-scheme-light = Clair
admin-design-prefs-scheme-dark = Sombre
admin-design-prefs-side = Éléments et structure
admin-design-prefs-side-start = Avant la page
admin-design-prefs-side-end = Après la page
admin-design-prefs-width = Largeur de ce panneau
admin-design-prefs-width-narrow = Étroit
admin-design-prefs-width-usual = Habituel
admin-design-prefs-width-wide = Large
admin-design-prefs-work = Pendant la modification
admin-design-prefs-guides = Montrer les contours des boîtes et des colonnes
admin-design-prefs-faint = Dessiner les éléments masqués en clair plutôt que pas du tout
admin-design-prefs-keep = Garder titres, listes, gras et liens en collant
admin-design-prefs-reset = Réglages habituels
admin-design-prefs-kept = Conservé pour votre compte dans ce navigateur.

## Problems.
admin-design-problems = Problèmes
admin-design-problems-count =
    { $count ->
        [0] Aucun problème
       *[other] Problèmes : { $count }
    }
admin-design-problems-none = Aucun problème trouvé sur cette page.
admin-design-problems-help = Appuyez sur un problème pour aller à son élément. Le contraste est vérifié pour la taille d’écran affichée.
admin-design-problems-errors = À corriger ({ $count })
admin-design-problems-warnings = À améliorer ({ $count })
admin-design-problems-notes = Bon à savoir ({ $count })
admin-design-problem-picture-words = Cette image n’a pas de texte pour les personnes qui ne la voient pas.
admin-design-fix-picture-words = Écrivez dans ses réglages ce que montre l’image.
admin-design-problem-picture-name = Le texte de cette image est un nom de fichier : « { $words } ».
admin-design-problem-icon-link = Cette icône est un lien, mais rien ne dit où il mène.
admin-design-fix-icon-link = Écrivez dans ses réglages où mène le lien.
admin-design-problem-contrast = Ces mots sont difficiles à lire : leur contraste est de { $ratio } pour 1, il en faut { $needed }.
admin-design-fix-contrast = Foncez les mots ou éclaircissez le fond, ou l’inverse.
admin-design-problem-contrast-unknown = Ces mots sont sur une image ou un effet : leur contraste ne peut pas être mesuré.
admin-design-fix-contrast-unknown = Vérifiez qu’ils sont lisibles partout, aussi sur un téléphone. Une couleur unie derrière aide toujours.
admin-design-problem-heading-skipped = Ce titre est de niveau { $level } après un titre de niveau { $before } : un niveau est sauté.
admin-design-fix-heading-skipped = Donnez-lui le niveau { $wanted }. Sa taille se règle à part.
admin-design-problem-heading-first = Le premier titre de la page est de niveau { $level }.
admin-design-fix-heading-first = Donnez-lui le niveau { $wanted } : le titre de la page est de niveau 1.
admin-design-problem-heading-main = C’est un second titre principal : le titre de la page en est déjà un.
admin-design-fix-heading-main = Donnez-lui le niveau 2.
admin-design-problem-heading-empty = Ce titre n’a pas de mots.
admin-design-fix-heading-empty = Écrivez le titre ou retirez l’élément.
admin-design-problem-link-nowhere = Ce bouton ou ce lien ne mène nulle part.
admin-design-fix-link-nowhere = Choisissez dans ses réglages où il mène.
admin-design-problem-link-wordless = Ce bouton ou ce lien n’a pas de mots.
admin-design-fix-link-wordless = Écrivez ce qui se passe quand on appuie.
admin-design-problem-link-anchor = Ce lien mène à « { $name } », et aucun élément de la page n’a cette ancre.
admin-design-fix-link-anchor = Choisissez une autre cible ou donnez cette ancre à l’élément visé.
admin-design-problem-empty-words = Il n’y a pas de mots ici.
admin-design-fix-empty-words = Écrivez quelque chose ou retirez l’élément.
admin-design-problem-empty-box = Il n’y a rien dans cet élément.
admin-design-fix-empty-box = Ajoutez un élément à l’intérieur ou retirez-le. Pour un simple écart, il y a l’élément « Espace ».
admin-design-problem-empty-panel = « { $name } » est vide.
admin-design-fix-empty-panel = Ajoutez un élément à l’intérieur ou retirez-le.
admin-design-problem-piece-gone = Cet élément est du paquet « { $package } », qui n’est plus sur le site. Les visiteurs ne le voient pas.
admin-design-fix-piece-gone = Réinstallez le paquet ou retirez l’élément.
admin-design-problem-table-head = Ce tableau n’a pas de ligne d’en-tête.
admin-design-fix-table-head = Activez la ligne d’en-tête dans ses réglages, pour que chaque valeur se comprenne à la lecture.
admin-design-problem-captions = Cette vidéo n’a pas de sous-titres.
admin-design-fix-captions = Ajoutez un fichier de sous-titres dans ses réglages. Les personnes qui n’entendent pas en ont besoin.
admin-design-problem-small-gone = La seconde image est pour l’écran « { $name } », que le site n’a plus. Elle n’est jamais affichée.
admin-design-fix-small-gone = Choisissez un autre écran pour elle dans ses réglages.
admin-design-problem-loads-first = Plus de deux images doivent être chargées avant les autres. Aucune n’arrive plus tôt pour autant.
admin-design-fix-loads-first = Gardez ce réglage pour une ou deux images vues en premier.
admin-design-problem-film-picture = Une vidéo est derrière cette partie, mais aucune image pour les personnes qui la voient à l’arrêt.
admin-design-fix-film-picture = Choisissez une image à afficher à sa place. On la voit pendant le chargement, sans scripts, et quand on a demandé moins de mouvement.
admin-design-problem-anchor-twice = Un autre élément a aussi l’ancre « { $name } ».
admin-design-fix-anchor-twice = Donnez un autre nom à l’un des deux.
admin-design-problem-look-refused = Quelque chose dans l’apparence de cet élément est inutilisable : la page ne peut pas être enregistrée.
admin-design-fix-look-refused = Réinitialisez son apparence depuis son menu, puis réglez-la de nouveau.
admin-design-problem-order = Cet élément est affiché ailleurs qu’à l’endroit où il est lu.
admin-design-fix-order = Déplacez plutôt l’élément lui-même, au lieu de changer seulement son affichage.
admin-design-problem-hidden-device = Cet élément est masqué sur certains écrans.
admin-design-fix-hidden-device = Assurez-vous que rien d’utile n’y manque.
admin-design-problem-hidden-everywhere = Cet élément est masqué sur tous les écrans : personne ne le voit.
admin-design-fix-hidden-everywhere = Affichez-le sur un des écrans ou retirez-le.
admin-design-problem-too-many-entries = Toutes les listes d’une page affichent ensemble { $most } entrées au plus. Sur les { $all } d’ici, les visiteurs en voient { $shown }.
admin-design-fix-too-many-entries = Affichez moins d’entrées ici ou dans les listes précédentes, ou renvoyez à la page de la liste.
admin-design-problem-too-many-counts = Une page compte les contenus de { $most } termes au plus. Cette liste est affichée sans ses nombres.
admin-design-fix-too-many-counts = Désactivez les nombres ici ou dans une liste précédente.
admin-design-problem-too-large =
    { $what ->
        [parts] La page a trop d’éléments pour être enregistrée.
        [looks] Les apparences de la page sont trop volumineuses pour être enregistrées.
       *[bytes] La page est trop volumineuse pour être enregistrée.
    }
admin-design-problem-nearly-large =
    { $what ->
        [parts] La page a { $share } % des éléments possibles.
        [looks] Les apparences ont { $share } % de la taille possible.
       *[bytes] La page a { $share } % de la taille possible.
    }
admin-design-fix-too-large = Retirez les éléments inutiles ou faites-en deux pages.

## Sections et pages prêtes à l’emploi.
admin-design-add-what = Quoi ajouter
admin-design-add-parts = Éléments
admin-design-add-sections = Sections
admin-design-sections-find = Chercher une section
admin-design-sections-help = Appuyez sur une section pour la placer sous celle qui est sélectionnée, ou faites-la glisser à sa place.
admin-design-sections-found =
    { $count ->
        [one] { $count } section trouvée
       *[other] { $count } sections trouvées
    }
admin-design-starters-openings = Débuts de page
admin-design-starters-story = Votre histoire
admin-design-starters-offer = Ce que vous proposez
admin-design-starters-trust = Ce que disent les autres
admin-design-starters-act = Réponses et suite
admin-design-section-opening = Texte à côté d’une image
admin-design-section-title-in-the-middle = Titre centré
admin-design-section-offer-first = Carte sur une grande image
admin-design-section-picture-and-words = Image et texte
admin-design-section-wide-picture = Grande image et texte plus long
admin-design-section-believe = Trois choses auxquelles vous tenez
admin-design-section-people = Trois personnes
admin-design-section-reasons = Trois raisons
admin-design-section-offer = Quatre services
admin-design-section-prices = Trois tarifs
admin-design-section-steps = Trois étapes
admin-design-section-others-say = Trois citations
admin-design-section-large-quote = Une grande citation
admin-design-section-numbers = Trois chiffres
admin-design-section-questions = Questions et réponses
admin-design-section-call = Un appel en couleur
admin-design-step-starter = Section ou page prête à l’emploi
admin-design-start-title = Partir d’une page
admin-design-start-help = Chacune est montrée telle qu’elle est sur ce site. Ses textes disent quoi écrire à leur place, et tout peut être changé.
admin-design-start-there = Cette page n’est pas vide
admin-design-start-there-help = Placer « { $name } » sous ce qui est là, ou à sa place ? Dans les deux cas, Annuler remet tout comme avant.
admin-design-start-below = Placer dessous
admin-design-start-replace = Tout remplacer
admin-design-starter-coming = Mise en place…
admin-design-starter-added = { $name } : en place. Ses textes et ses images sont des exemples.
admin-design-starter-no-pictures = Ses images n’ont pas pu être ajoutées : { $why }
admin-design-starter-note = Ce qui a été placé
admin-design-examples = Exemples restants
admin-design-examples-count = Exemples : { $count }
admin-design-examples-show = Montrer les exemples
admin-design-examples-none = Il ne reste ni texte, ni chiffre, ni image d’exemple.
admin-design-examples-help = Ils viennent d’une section ou d’une page prête à l’emploi et n’ont pas été changés. Appuyez sur l’un d’eux pour y aller.
admin-design-examples-title =
    { $count ->
        [one] { $count } exemple est encore sur cette page
       *[other] { $count } exemples sont encore sur cette page
    }
admin-design-examples-claims = Les visiteurs croiraient ceci ({ $count })
admin-design-examples-numbers = Chiffres à compléter ({ $count })
admin-design-examples-pictures = Images d’exemple ({ $count })
admin-design-examples-words = Textes d’exemple ({ $count })
admin-design-examples-drawing = Un dessin derrière cet élément
admin-design-examples-publish = Publier quand même
admin-design-examples-go-on = Continuer
admin-design-examples-links = Boutons qui ne mènent encore nulle part ({ $count })
admin-design-examples-in = { $name } dans « { $section } »
admin-design-examples-in-number = { $name }, section { $number } sur { $count }
admin-design-starters-visit = Où et quand
admin-design-starters-reading = À lire
admin-design-section-one-offer = Une offre et un seul bouton
admin-design-section-event-opening = Début pour un événement
admin-design-section-article-opening = Début d’un article
admin-design-section-opening-soon = Bientôt ouvert
admin-design-section-is-it-for-you = Pour qui, et pour qui non
admin-design-section-selected-work = Quatre travaux
admin-design-section-one-piece-of-work = Un travail vu de près
admin-design-section-ways-to-reach-us = Adresse, téléphone et e-mail
admin-design-section-way-there-and-hours = Horaires à côté d’une image
admin-design-section-when-and-where = Quand, où et pour qui
admin-design-section-programme = Programme avec horaires
admin-design-section-guests = Trois invités
admin-design-section-long-read = Texte d’un article
admin-design-section-who-wrote-it = À propos de l’auteur
admin-design-section-questions-by-topic = Questions par thème
admin-design-starter-contact = Contact
admin-design-starter-article = Article
admin-design-starter-landing = Une seule offre
admin-design-starter-soon = Bientôt ouvert
admin-design-starter-portfolio = Nos travaux
admin-design-starter-event = Événement
admin-design-starter-questions = Questions et réponses

# What the site keeps for its designers

admin-design-own = Conservés ici
admin-design-own-pages = Pages conservées
admin-design-start-ready = Prêtes à l’emploi
admin-design-own-none = Rien n’est encore conservé. « Conserver pour plus tard », dans le menu d’un élément, le garde ici pour toutes les pages.
admin-design-own-again = Réessayer
admin-design-own-styled = Avec l’apparence d’origine
admin-design-own-added = { $name } a été inséré.
admin-design-own-keep = Conserver pour plus tard…
admin-design-own-keep-help = Toutes les personnes qui mettent en forme des pages ici pourront l’insérer. Cette page ne change pas.
admin-design-own-keep-page = Conserver la page comme point de départ…
admin-design-own-keep-page-help = Toute cette page telle qu’elle est, avec son apparence, pour en commencer d’autres.
admin-design-own-keep-do = Conserver
admin-design-own-name = Nom
admin-design-own-category = Catégorie (facultative)
admin-design-own-kept = « { $name } » est conservé.
admin-design-own-rename = Renommer
admin-design-own-rename-one = Renommer « { $name } »
admin-design-own-rename-help = Les pages qui l’utilisent déjà ne changent pas.
admin-design-own-renamed = Le nom est maintenant « { $name } ».
admin-design-own-remove = Retirer
admin-design-own-remove-one = Retirer « { $name } »
admin-design-own-remove-help = Il ne pourra plus être inséré. Les pages qui l’ont le gardent.
admin-design-own-removed = « { $name } » n’est plus conservé.
admin-design-own-take-out = Enregistrer en fichier
admin-design-own-take-out-one = Enregistrer « { $name } » dans un fichier
admin-design-own-take-out-all =
    { $count ->
        [one] L’enregistrer dans un fichier
       *[other] En enregistrer { $count } dans un fichier
    }
admin-design-own-taken-out =
    { $count ->
        [one] Enregistré dans un fichier.
       *[other] { $count } enregistrés dans un fichier.
    }
admin-design-own-take-in = Ajouter depuis un fichier
admin-design-own-taken-in =
    { $count ->
        [one] Il est maintenant conservé ici.
       *[other] { $count } sont maintenant conservés ici.
    }
admin-design-own-file-title = Contenu de ce fichier
admin-design-own-file-keep =
    { $count ->
        [one] Le conserver
       *[other] Conserver les { $count }
    }
admin-design-own-file-none = Ce fichier ne contient ni section ni page de l’éditeur.
admin-design-own-file-large = Ce fichier est trop volumineux.
admin-design-own-file-skipped =
    { $count ->
        [one] Un élément du fichier ne peut pas être utilisé ici.
       *[other] { $count } éléments du fichier ne peuvent pas être utilisés ici.
    }
admin-design-own-is-page = (page entière)
admin-design-own-is-section = (section)
admin-design-own-look-keep = Utiliser cette apparence pour tout nouvel élément : { $kind }
admin-design-own-look-kept = Les nouveaux éléments de ce type auront cette apparence : { $kind }.
admin-design-own-look-forget = Nouveaux éléments selon le thème : { $kind }
admin-design-own-look-gone = Les nouveaux éléments de ce type suivent à nouveau le thème : { $kind }.

# Which parts are offered, and where they are used

admin-design-site-parts = Éléments proposés
admin-design-parts-off-help = Un élément non coché n’est plus proposé dans la liste. Les pages qui l’ont le gardent.
admin-design-parts-count-now = Compter où les éléments sont utilisés
admin-design-parts-counted =
    { $pages ->
        [one] Une page examinée.
       *[other] { $pages } pages examinées.
    }
admin-design-parts-unused = Non utilisé
admin-design-parts-used =
    { $pages ->
        [one] { $parts } sur une page
       *[other] { $parts } sur { $pages } pages
    }
admin-design-parts-more =
    { $count ->
        [one] et une autre page
       *[other] et { $count } autres pages
    }
admin-design-parts-off-unused =
    { $count ->
        [one] Retirer de la liste l’élément inutilisé…
       *[other] Retirer de la liste { $count } éléments inutilisés…
    }
admin-design-parts-off-do = Les retirer
admin-design-broken =
    { $count ->
        [one] Une page a des problèmes
       *[other] { $count } pages ont des problèmes
    }
admin-design-wrong-unreadable = Elle ne peut pas être lue.
admin-design-wrong-newer = Elle a été mise en forme avec une version plus récente de Corlith.
admin-design-wrong-not-compiled = Sa mise en forme ne peut pas être affichée.
admin-design-wrong-file = Un fichier qu’elle montre a disparu.
admin-design-wrong-piece = Une extension dont elle a un élément ne fonctionne pas.
admin-design-wrong-item = Un contenu qu’elle montre ou vers lequel elle mène a disparu.
admin-design-weight = Cette page : { $parts } éléments sur { $most }, { $size } Ko sur { $limit }
admin-design-weight-files =
    { $count ->
        [one] Un fichier, { $size } Ko dans la médiathèque. Les visiteurs reçoivent les images à la taille de leur écran.
       *[other] { $count } fichiers, { $size } Ko au total dans la médiathèque. Les visiteurs reçoivent les images à la taille de leur écran.
    }
