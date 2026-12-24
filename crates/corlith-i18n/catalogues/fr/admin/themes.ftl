### Status: unreviewed machine translation.
### L'administration des thèmes : la liste et les réglages d'un thème.

admin-themes-title = Thèmes
admin-themes-description = L'apparence des pages publiques. Un thème est un paquet signé de feuilles de style, d'images et de polices que Corlith vérifie et sert lui-même : il ne peut ni exécuter de code, ni accéder aux données, ni modifier l'apparence de l'administration ou du formulaire de connexion.
admin-themes-install-heading = Installer un thème
admin-themes-package-label = Paquet du thème
admin-themes-package-help = Un paquet .tar.gz contenant plugin.toml (kind = "theme"), son dossier assets/ et sa signature, d'au plus { $limit }.
admin-themes-none = Aucun thème n'est installé. Le site utilise l'apparence intégrée.
admin-themes-built-in = Le site utilise l'apparence intégrée.
admin-themes-use-built-in = Utiliser l'apparence intégrée
admin-themes-used = Utilisé par le site
admin-themes-previewing = Aperçu en cours
admin-themes-previewing-title = Aperçu en cours : { $name }
admin-themes-end-preview = Terminer l'aperçu
admin-themes-use = Utiliser sur le site
admin-themes-preview = Aperçu
admin-themes-enable-theme = Activer le thème
admin-themes-uninstall-message = Le paquet du thème est supprimé. Si le site l'utilise, l'apparence intégrée prend sa place.
admin-themes-cannot-use = Ce thème ne peut pas être utilisé
admin-themes-meta = Zones : { $zones } · Pages d'élément : { $item }
admin-themes-author = · par { $author }
admin-themes-no-packages = Installer, activer et supprimer des paquets de thème demande la permission d'administrer les extensions.
admin-themes-unsigned-body = Ce site accepte les paquets non signés et non fiables. À n'utiliser que pour le développement.

## Réglages d'un thème.
admin-themes-settings-title = Réglages de { $id }
admin-themes-settings-description = Les couleurs et les polices sont vérifiées à l'enregistrement : un texte difficile à lire (contraste inférieur à WCAG AA) est refusé.
admin-themes-settings-back = Retour aux thèmes
admin-themes-colours = Couleurs
admin-themes-fonts = Polices
admin-themes-options = Options
admin-themes-logo = Logo
admin-themes-no-logo = Aucun logo
admin-themes-logo-help = Une image publique de la médiathèque, affichée à côté du nom du site.
admin-themes-contrast = Contraste
admin-themes-pair = { $foreground } sur { $background }
admin-themes-ratio-none = pas une couleur
admin-themes-too-low = trop faible
admin-themes-enough = suffisant
admin-themes-default = Par défaut : { $value }
admin-themes-token-text = Texte
admin-themes-token-muted = Texte secondaire
admin-themes-token-background = Arrière-plan
admin-themes-token-surface = Surfaces
admin-themes-token-accent = Accent
admin-themes-token-accent-text = Texte sur l'accent
admin-themes-token-link = Liens
admin-themes-token-body-font = Texte courant
admin-themes-token-heading-font = Titres
admin-themes-dark = Couleurs du mode sombre
admin-themes-dark-own = Définir des couleurs pour les visiteurs en mode sombre
admin-themes-dark-own-help = Leur système demande un thème de couleurs sombre. Sinon, tout le monde voit les couleurs ci-dessus.
admin-themes-dark-declared = Le thème a ses propres couleurs pour les visiteurs dont le système demande un thème sombre. Modifiez-les ici.
admin-themes-dark-label = { $token } (mode sombre)
admin-themes-dark-contrast = Contraste en mode sombre
