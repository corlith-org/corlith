### Status: unreviewed machine translation.
### L'administration des extensions : la liste, ses boîtes de dialogue, les clés d'éditeur, les réglages
### et les documents fournis par les extensions (le texte d'une extension est affiché tel quel).

admin-plugins-title = Extensions
admin-plugins-description = Les extensions ajoutent à votre site ce qu'il ne sait pas faire seul, et chacune ne peut faire que ce que vous lui permettez.
admin-plugins-empty = Aucune extension n'est installée.
admin-plugins-all = Toutes les extensions
admin-plugins-version = Version { $version }
admin-plugins-open-short = Ouvrir
admin-plugins-details = Détails
admin-plugins-details-aria = Détails de { $name }
admin-plugins-search = Chercher une extension
admin-plugins-found = { $count ->
    [0] Aucune extension ne correspond
    [one] { $count } extension
   *[other] { $count } extensions
}
admin-plugins-waiting = En attente de votre décision
admin-plugins-installed-list = Installées
admin-plugins-need-held = Suspendue : { $why }
admin-plugins-need-review = Elle a changé ce qu'elle demande et reste arrêtée jusqu'à votre examen.
admin-plugins-need-update = La mise à jour { $version } attend votre examen.
admin-plugins-need-setting = Il lui faut « { $title } » dans ses réglages.
admin-plugins-need-suspended = Elle a échoué plusieurs fois et fait une pause.
admin-plugins-need-not-running = Elle est activée mais n'a pas pu démarrer. Le journal du site en donne la raison.
admin-plugins-failed = Cela n'a pas fonctionné

## Le formulaire de téléversement.
admin-plugins-install-heading = Installer une extension depuis un fichier
admin-plugins-package-label = Paquet de l'extension
admin-plugins-package-help = Un paquet .tar.gz contenant plugin.toml, plugin.wasm et sa signature, d'au plus { $limit }.
admin-plugins-upload = Téléverser

## Avis au-dessus de la liste.
admin-plugins-ledger-pending-title = La clé du registre des éditeurs attend votre décision
admin-plugins-ledger-pending-1 = Le registre contient des entrées au-delà de la dernière tête exportée hors de la base de données, donc la nouvelle clé
admin-plugins-ledger-pending-2 = n'a pas été adoptée et les extensions qui dépendent du registre sont suspendues. Un opérateur examine ces entrées et se prononce sur chacune avec
admin-plugins-ledger-problem-title = Le registre des éditeurs de confiance n'est plus fiable
admin-plugins-ledger-problem-body = Quelqu'un l'a peut-être modifié dans la base de données ; les extensions qui en dépendent sont donc suspendues. Cherchez qui pouvait écrire dans la base de données et, si possible, restaurez la base et la clé depuis une sauvegarde.
admin-plugins-ledger-open-title = Protéger le registre des éditeurs de confiance
admin-plugins-ledger-open-why = Le site retient à quel éditeur il fait confiance pour chaque extension ; aujourd'hui, quiconque peut écrire dans sa base de données pourrait le modifier sans que cela se voie.
admin-plugins-ledger-open-do = Pour l'éviter, exécutez « { $command } » sur le serveur et placez le résultat dans les réglages sous « { $setting } ».
admin-plugins-unsigned-title = Les paquets non signés sont autorisés
admin-plugins-unsigned-body = Ce site accepte les paquets d'extension non signés et non fiables. À n'utiliser que pour le développement.

## Prérequis d'une extension.
admin-plugins-requirement-met = satisfait
admin-plugins-requirement-missing = non installée
admin-plugins-requirement-out-of-range = { $version } installée, hors de la plage
admin-plugins-requirement-not-enabled = { $version } installée, non activée

## Versions installées.
admin-plugins-versions = Versions installées
admin-plugins-active = Active
admin-plugins-rollback = Revenir en arrière
admin-plugins-activate = Activer
admin-plugins-rollback-aria = Revenir de { $name } à { $version }
admin-plugins-activate-aria = Activer { $name } { $version }
admin-plugins-rollback-title = Revenir de { $name } à { $version } ?
admin-plugins-activate-title = Activer { $name } { $version } ?
admin-plugins-removes-list = Ce changement supprime ces restrictions : { $items }.
admin-plugins-removes-confirm = Ce changement supprime ces restrictions : { $items }. { $name } cesse de les appliquer.
admin-plugins-versions-help = Une version qui récupérerait des capacités que vous n'accordez plus, ou qui ajoute des points d'ancrage, des routes ou des permissions, doit être de nouveau examinée avant de s'exécuter.

## Une mise à jour en attente.
admin-plugins-update-aria = Mise à jour { $version } de { $name }
admin-plugins-update-waits = La mise à jour { $version } attend un examen
admin-plugins-update-keeps-running = { $name } { $version } continue de s'exécuter jusqu'à ce que vous approuviez ou rejetiez cette mise à jour.
admin-plugins-update-other-key = Elle est signée par une autre clé que la version en cours.
admin-plugins-soak-title = En période de maturation
admin-plugins-soak-1 = En maturation jusqu'au
admin-plugins-soak-2 = : le site n'active une version de lui-même qu'une fois qu'elle est assez ancienne, et seulement si rien d'autre ne requiert votre examen. Vous pouvez l'approuver plus tôt.
admin-plugins-rolled-back-title = Retour en arrière automatique
admin-plugins-rolled-back = Retour en arrière automatique : { $reason }
admin-plugins-review-update = Examiner la mise à jour
admin-plugins-discard-update = Rejeter la mise à jour
admin-plugins-discard-aria = Rejeter la mise à jour { $version } de { $name }
admin-plugins-discard-title = Rejeter { $name } { $version } ?
admin-plugins-discard-message = La mise à jour est supprimée ; { $name } { $version } continue de s'exécuter.
admin-plugins-approve-update = Approuver la mise à jour
admin-plugins-update-title = Mettre à jour { $name } vers { $version } ?

## La fiche d'une extension.
admin-plugins-uninstall-message = L'extension et les données qu'elle a stockées sont supprimées. Cette action est irréversible.
admin-plugins-meta = · par { $author } · interface { $version }
admin-plugins-disable-first = Désactivez d'abord ces extensions activées :
admin-plugins-suspended-title = Suspendue
admin-plugins-suspended-body = Cette extension a échoué à plusieurs reprises et a été mise en pause ; elle est relancée après un délai. Le journal du site en donne la raison.
admin-plugins-review-required-title = Examen requis
admin-plugins-review-required-body = Cette extension a changé ce qu'elle demande depuis sa dernière activation. Elle reste désactivée jusqu'à ce que vous examiniez et accordiez de nouveau ses capacités.
admin-plugins-held-title = Retenue — refuse toujours
admin-plugins-held-body = Elle ne s'exécute pas, mais ses restrictions continuent de refuser à sa place jusqu'à ce qu'un administrateur l'active, la désactive ou la désinstalle.
admin-plugins-recover-open = Récupérer une version antérieure
admin-plugins-not-running-title = Ne s'exécute pas
admin-plugins-not-running-body = Cette extension est activée mais n'a pas pu démarrer sur ce serveur. Le journal du site en donne la raison.
admin-plugins-deprecated = Obsolète
admin-plugins-capabilities = Capacités
admin-plugins-capabilities-fold = { $count ->
    [one] Peut faire { $count } chose{ $sensitive ->
        [0] {""}
       *[other] , qui est sensible
    }
   *[other] Peut faire { $count } choses, dont { $sensitive ->
        [0] aucune
       *[other] { $sensitive }
    } sensibles
}
admin-plugins-granted = (accordée)
admin-plugins-not-granted = (non accordée)
admin-plugins-requires = Nécessite
admin-plugins-storage = Données stockées : { NUMBER($keys, useGrouping: "false") } clés sur { NUMBER($maxKeys, useGrouping: "false") }, { $bytes } sur { $maxBytes }
admin-plugins-required-by = Requise par les extensions activées :
admin-plugins-pages-aria = Pages de { $name }
admin-plugins-locked = Seuls les administrateurs peuvent désactiver, désinstaller ou modifier les réglages d'une extension qui restreint l'accès.
admin-plugins-open = Ouvrir { $label }
admin-plugins-started-title = { $name } fonctionne
admin-plugins-started-page = Continuez avec « Ouvrir { $label } » : c'est là que vous la configurez et l'utilisez.
admin-plugins-started-settings = Elle n'a pas de page à elle. Ce que vous pouvez régler se trouve ci-dessous.
admin-plugins-started-nothing = Elle n'a pas de page à elle ni rien à régler : elle travaille dès maintenant.
admin-plugins-disable = Désactiver
admin-plugins-enable-aria = Activer { $name }
admin-plugins-enable = Activer
admin-plugins-review-enable = Examiner et activer
admin-plugins-uninstall = Désinstaller
admin-plugins-uninstall-aria = Désinstaller { $name }
admin-plugins-uninstall-title = Désinstaller { $name } ?
admin-plugins-disable-title = Désactiver { $name } ?

## Libellés de confiance et d'état.
admin-plugins-trust-trusted = Signée par une clé de confiance
admin-plugins-trust-untrusted-key = Signée par une clé inconnue
admin-plugins-trust-unsigned = Non signée
admin-plugins-trust-modified = Modifiée localement
admin-plugins-trust-modified-title = Les fichiers installés ont été modifiés
admin-plugins-trust-modified-body = Les fichiers de cette extension ont changé sur le serveur après leur installation et leur vérification ; ils ne correspondent donc plus à ce qui a été signé. Ils ne s'exécuteront pas. Installez une copie neuve du paquet.
admin-plugins-trust-unsigned-title = Ce paquet n'est pas signé
admin-plugins-trust-untrusted-title = La clé de signature de ce paquet n'est pas de confiance
admin-plugins-trust-warning-body = Personne en qui ce site a confiance ne se porte garant de son code. Ne l'activez que si vous savez d'où il vient et l'avez examiné.
admin-plugins-status-installed = Installée
admin-plugins-status-enabled = Activée
admin-plugins-status-disabled = Désactivée
admin-plugins-status-needs-review = À examiner
admin-plugins-security-critical = Critique pour la sécurité
admin-plugins-security-critical-title = Extension critique pour la sécurité
admin-plugins-security-critical-body = Elle restreint qui peut accéder aux données du site, les lister, les enregistrer ou les supprimer. Une fois activée, la désactiver ou la désinstaller lève ces restrictions ; il vous est donc demandé de confirmer chacune.

## Boîtes de dialogue de confirmation.
admin-plugins-password-label = Votre mot de passe actuel
admin-plugins-reason-label = Motif
admin-plugins-lifts-title = Cela lève des restrictions de sécurité
admin-plugins-lifts-default = Cette extension est critique pour la sécurité : ses restrictions cessent de s'appliquer.
admin-plugins-lifts-legend = Ces restrictions cessent de s'appliquer :
admin-plugins-removal-version = Il s'agit de la version
admin-plugins-removal-digest = (empreinte de consentement
admin-plugins-removal-bound = : si l'extension change avant que vous confirmiez, la demande est refusée.
admin-plugins-tick-confirm = Cochez chacune pour confirmer. Toutes sont requises.
admin-plugins-removal-password-help = Supprimer une restriction demande la même autorité que d'en ajouter une ; confirmez que c'est bien vous.
admin-plugins-removed-title = Ce changement supprime des restrictions de sécurité
admin-plugins-removed-label = Ce changement supprime ces restrictions :
admin-plugins-removed-note = L'extension qui les appliquait ne les appliquera plus une fois cette opération effectuée.
admin-plugins-review-hooks = Points d'ancrage
admin-plugins-review-read-only = (lecture seule)
admin-plugins-review-refused = Refusé : { $problem }
admin-plugins-review-pages = Pages
admin-plugins-review-holders = pour les titulaires de
admin-plugins-review-anyone = pour tout le monde
admin-plugins-review-webhook = pour d'autres services (un webhook)
admin-plugins-review-declarations = Ce qu'elle conserve, exécute et propose
admin-plugins-review-permissions = Permissions
admin-plugins-review-restricted = (restreinte)
admin-plugins-review-settings = Réglages requis
admin-plugins-review-setting-set = (défini)
admin-plugins-review-setting-unset = (non défini : elle ne démarrera pas)
admin-plugins-review-no-sbom = Le paquet n'est pas accompagné d'une nomenclature logicielle.
admin-plugins-review-sbom = Nomenclature logicielle : { NUMBER($count, useGrouping: "false") } composants.
admin-plugins-review-digest = Empreinte de consentement
admin-plugins-review-digest-package = (le paquet et son signataire ; manifeste
admin-plugins-enable-title = Activer { $name } ?
admin-plugins-enable-plugin = Activer l'extension
admin-plugins-why-review = Pourquoi un examen est nécessaire
admin-plugins-key-changed-title = La clé de signature de l'éditeur a changé
admin-plugins-key-changed-body = Cette version est signée par une autre clé que la version qu'elle remplace ; elle n'a donc rien hérité. Assurez-vous que la nouvelle clé appartient bien au même éditeur.
admin-plugins-key-previous = Clé précédente
admin-plugins-key-new = Nouvelle clé
admin-plugins-key-unsigned = non signée
admin-plugins-acknowledge-legend = Restrictions que ce changement supprime :
admin-plugins-acknowledge-help = Cochez chacune pour en prendre acte. Toutes sont requises.
admin-plugins-no-capabilities = Cette extension ne demande aucune capacité : elle ne peut répondre qu'aux points d'ancrage et aux routes qu'elle déclare.
admin-plugins-asks-legend = Cette extension demande à :
admin-plugins-asks-help = Cochez chaque case pour l'autoriser. Toutes sont nécessaires pour activer l'extension.
admin-plugins-consent-subject = Version { $version } · par { $author } ·
admin-plugins-weight-data = Le contenu du site et les personnes
admin-plugins-weight-reach = Hors du site, et en son nom
admin-plugins-weight-own = Son propre travail
admin-plugins-own-work = { $count ->
    [one] Autoriser ceci, qui ne concerne que ce qui appartient à l'extension
   *[other] Autoriser ces { $count } points, qui ne concernent que ce qui appartient à l'extension
}
admin-plugins-missing = Pour continuer, { $what }.
admin-plugins-missing-and = et
admin-plugins-missing-ticks = { $count ->
    [one] cochez la case restante
   *[other] cochez les { $count } cases restantes
}
admin-plugins-missing-password = saisissez votre mot de passe
admin-plugins-review-notable = À savoir aussi
admin-plugins-review-needs-setting = Elle ne démarre pas tant que « { $title } » n'est pas rempli dans ses réglages.
admin-plugins-review-all = Tout ce qu'elle déclare
admin-plugins-review-all-help = Replié, car les cases et les notes ci-dessus disent déjà ce qu'elle peut atteindre. Votre accord porte sur l'ensemble, et une version ultérieure qui déclare davantage attend votre examen.
admin-plugins-review-pages-open = { $open ->
    [one] { $open } adresse ouverte à tous, sous { $places } ; { $inside } de plus, réservées aux titulaires d'une permission
   *[other] { $open } adresses ouvertes à tous, sous { $places } ; { $inside } de plus, réservées aux titulaires d'une permission
}
admin-plugins-review-pages-inside = { $inside ->
    [one] { $inside } adresse, réservée aux titulaires d'une permission ; aucune n'est ouverte à tous
   *[other] { $inside } adresses, réservées aux titulaires d'une permission ; aucune n'est ouverte à tous
}
admin-plugins-review-keeps = { $kinds ->
    [one] Conserve { $kinds } type d'enregistrements, dont { $personal } peut concerner des personnes ; et ce qu'elle exécute et propose
   *[other] Conserve { $kinds } types d'enregistrements, dont { $personal } peuvent concerner des personnes ; et ce qu'elle exécute et propose
}
admin-plugins-review-keeps-nothing = { $count ->
    [one] Ne conserve aucun enregistrement ; { $count } note sur ce qu'elle exécute et propose
   *[other] Ne conserve aucun enregistrement ; { $count } notes sur ce qu'elle exécute et propose
}
admin-plugins-review-hooks-sum = { $count ->
    [one] Est informée de { $count } type d'événement ; si elle peut ainsi modifier le site, c'est dit ci-dessus
   *[other] Est informée de { $count } types d'événements ; là où elle peut ainsi modifier le site, c'est dit ci-dessus
}
admin-plugins-review-permissions-sum = { $count ->
    [one] Apporte { $count } permission, réservée aux administrateurs tant que vous ne la donnez pas à un rôle
   *[other] Apporte { $count } permissions, réservées aux administrateurs tant que vous ne les donnez pas à un rôle
}
admin-plugins-review-settings-sum = { $count ->
    [one] Nécessite { $count } réglage ; s'il est encore vide, il est nommé ci-dessus
   *[other] Nécessite { $count } réglages ; ceux encore vides sont nommés ci-dessus
}
admin-plugins-sensitive = Sensible
admin-plugins-consent-password-help = Accorder des capacités donne à cette extension de l'autorité sur le site ; confirmez que c'est bien vous.

## Récupération d'une version retenue pour une clé révoquée.
admin-plugins-recover-title = Récupérer { $name }
admin-plugins-recover-confirm = Récupérer cette version
admin-plugins-recover-warning-title = Ceci exécute une version signée par une clé révoquée
admin-plugins-recover-warning-body = Sa clé a été révoquée, donc ce site la refuse. La récupérer est votre décision pour exactement cette version, désignée par l'empreinte du contenu ci-dessous ; rien d'autre signé par cette clé ne s'exécute. La décision est consignée dans le journal d'audit.
admin-plugins-recover-choose = Choisissez la version à exécuter de nouveau :
admin-plugins-recover-current = (la version retenue actuellement)
admin-plugins-recover-digest = · empreinte du contenu
admin-plugins-recover-restrictions-none = Restrictions : aucune
admin-plugins-recover-restrictions = Restrictions : { $list }
admin-plugins-recover-accept-legend = Restrictions que l'exécution de { $version } supprime :
admin-plugins-recover-accept-help = Cochez chacune pour l'accepter. Toutes sont requises.
admin-plugins-recover-reason-help = Consigné dans le journal d'audit.
admin-plugins-recover-password-help = Récupérer une version change ce qui s'exécute sur le site ; confirmez que c'est bien vous.

## Clés d'éditeur.
admin-plugins-keys-heading = Clés d'éditeur
admin-plugins-keys-description = Les paquets signés par une clé de confiance s'installent comme étant de confiance. Une clé révoquée est refusée définitivement : rien de ce qu'elle a signé ne s'installe ni ne s'exécute.
admin-plugins-keys-fold = { $count ->
    [0] Aucune clé pour l'instant. Pour le cas rare où une clé doit être révoquée
    [one] { $count } clé. Pour le cas rare où une clé doit être révoquée
   *[other] { $count } clés. Pour le cas rare où une clé doit être révoquée
}
admin-plugins-keys-empty = Aucune clé d'éditeur n'est de confiance ou révoquée.
admin-plugins-key-revoked = Révoquée
admin-plugins-key-trusted = De confiance
admin-plugins-key-not-trusted = Non fiable
admin-plugins-key-revoke = Révoquer
admin-plugins-key-revoke-aria = Révoquer la clé { $fingerprint }
admin-plugins-key-scope-any = De confiance pour toute extension.
admin-plugins-key-scope = De confiance pour les extensions : { $scope }.
admin-plugins-key-revoked-reason = Révoquée : { $reason }
admin-plugins-key-revoke-any = Révoquer une clé
admin-plugins-key-hex-label = Clé à révoquer
admin-plugins-key-hex-help = La clé publique de l'éditeur : 64 chiffres hexadécimaux. Elle n'a pas besoin d'être listée ci-dessus.
admin-plugins-key-hex-invalid = Saisissez 64 chiffres hexadécimaux.
admin-plugins-key-revoke-this = Révoquer cette clé
admin-plugins-revoke-title = Révoquer cette clé d'éditeur ?
admin-plugins-revoke-confirm = Révoquer définitivement
admin-plugins-revoke-warning-title = Cette action est irréversible
admin-plugins-revoke-1 = Rien de ce que cette clé a signé ne s'installe ni ne s'exécute plus sur ce site.
admin-plugins-revoke-2 = Chaque extension qu'elle a signée s'arrête maintenant.
admin-plugins-revoke-3 = Les extensions critiques pour la sécurité qu'elle a signées sont retenues : leurs restrictions continuent de refuser jusqu'à ce que vous les désactiviez ou les désinstalliez.
admin-plugins-revoke-key-label = Clé d'éditeur
admin-plugins-revoke-reason-help = Consigné dans le journal d'audit et affiché à côté de la clé.
admin-plugins-revoke-password-help = Révoquer une clé arrête des extensions sur tout le site ; confirmez que c'est bien vous.

## Réglages d'une extension.
admin-plugins-settings-aria = Réglages de { $name }
admin-plugins-settings-locked = Seuls les administrateurs peuvent modifier les réglages d'une extension qui restreint l'accès.
admin-plugins-settings-password-help = Cette extension restreint l'accès ; ses réglages peuvent lever cette restriction, donc les enregistrer demande votre mot de passe.
admin-plugins-settings-save = Enregistrer les réglages
admin-plugins-settings-fold = Réglages ({ $count }) : ils peuvent attendre l'activation
admin-plugins-settings-more = { $count ->
    [one] { $count } autre réglage
   *[other] { $count } autres réglages
}

## Une page fournie par une extension.
admin-plugins-page-description = Fournie par l'extension { $name }.
admin-plugins-page-origin-title = Contenu tiers
admin-plugins-page-origin-body = Tout ce qui suit provient de l'extension { $name }, et non de ce site. Ne saisissez jamais ici de mot de passe ni d'autre secret.
admin-plugins-page-aria = Contenu de l'extension { $name }

## Documents fournis par les extensions.
admin-plugins-ui-table = Tableau
admin-plugins-ui-no-rows = Aucune ligne.
admin-plugins-ui-form-blocked-notice = Un formulaire a été bloqué car il ne soumet pas à cette extension.
admin-plugins-ui-form-blocked-title = Formulaire bloqué
admin-plugins-ui-form-blocked-body = Ce formulaire d'extension demande un mot de passe ou un autre secret. Les pages d'extension ne peuvent pas demander d'identifiants ; il n'a donc pas été affiché.
admin-plugins-ui-select = - Choisir -
admin-plugins-ui-submit = Envoyer
admin-plugins-ui-unsupported = Cette page d'extension utilise un format de document que ce site ne peut pas afficher.

## What plugins do to the whole site.
admin-plugin-site-title = Ce que les extensions font au site
admin-plugin-site-help = Ce que les extensions ferment, et leurs liens courts. Vous voyez toujours tout le site ; aucune extension ne peut fermer l’administration ni la connexion.
admin-plugin-site-plugin = Extension
admin-plugin-site-closed = Parties fermées
admin-plugin-site-none-closed = Rien n’est fermé.
admin-plugin-site-held = { $plugin } ne fonctionne pas, et ce qu’elle a fermé reste fermé
admin-plugin-site-held-help = Les visiteurs ne le revoient que lorsque vous en décidez : sur la page de l’extension, lancez une autre version, désactivez l’extension ou supprimez-la.
admin-plugin-site-what = Fermé
admin-plugin-site-when = De – à
admin-plugin-site-who = Qui passe
admin-plugin-site-links = Liens privés
admin-plugin-site-everything = Tout le site
admin-plugin-site-path = { $path } et au-dessous
admin-plugin-site-subtype = contenu de type { $subtype }
admin-plugin-site-item = élément { $item }
admin-plugin-site-administrators = qui peut ouvrir l’administration
admin-plugin-site-role = rôle { $role }
admin-plugin-site-password = qui connaît le mot de passe
admin-plugin-site-link = qui a un lien privé
admin-plugin-site-except = sauf { $what }
admin-plugin-site-start = la page d’accueil
admin-plugin-site-not-found = les visiteurs apprennent qu’il n’y a rien
admin-plugin-site-stay = qui garde alors l’accès { $days ->
    [one] { $days } jour
   *[other] { $days } jours
}
admin-plugin-site-stay-browser = qui garde alors l’accès jusqu’à la fermeture du navigateur, un jour au plus
admin-plugin-site-kept-out = jamais le rôle { $role }
admin-plugin-site-unknown-roles = { $plugin }, règle { $rule } : ce site n’a pas de rôle { $roles }
admin-plugin-site-unknown-roles-help = Le nom du rôle est peut-être mal écrit, ou le rôle a été renommé ou supprimé. Il n’écarte personne et ne laisse entrer personne. Corrigez-le là où l’extension fait ses règles.
admin-plugin-site-links-of = Liens privés pour { $rule }
admin-plugin-site-days = Valable (jours)
admin-plugin-site-make = Créer un lien
admin-plugin-site-end = Révoquer tous les liens
admin-plugin-site-end-ask = Tous les liens privés créés jusqu’ici pour cette règle cessent aussitôt de fonctionner, même pour qui en a déjà utilisé un.
admin-plugin-site-made = Lien privé
admin-plugin-site-once = Qui ouvre cette adresse peut voir ce qui est fermé. Elle n’est montrée qu’une fois.
admin-plugin-site-short = Liens courts
admin-plugin-site-none = Aucun.
admin-plugin-site-from = De
admin-plugin-site-to = Vers
admin-plugin-site-status = Code
