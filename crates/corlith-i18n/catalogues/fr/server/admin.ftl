### Status: unreviewed machine translation.
### What the admin area tells people: flash messages, problems, menu labels, permissions.

admin-is-required = est obligatoire
admin-must-not-be-empty = ne doit pas être vide
admin-must-be-key = doit être une clé
admin-not-a-revision-id = n’est pas un identifiant de révision
admin-not-a-list-of-subtypes = n’est pas une liste de sous-types
admin-not-a-list-of-ids = n’est pas une liste d’identifiants
admin-account-registration-requested = Si cette adresse peut être utilisée, nous lui avons envoyé un message. Ouvrez le lien qu’il contient pour confirmer l’adresse et choisir votre nom d’utilisateur et votre mot de passe.
admin-account-reset-requested = Si un compte utilise cette adresse, nous lui avons envoyé un message contenant un lien pour choisir un nouveau mot de passe.
admin-account-registration-throttled = Si cette adresse peut être utilisée, nous lui avons envoyé un message. Ouvrez le lien qu’il contient pour confirmer l’adresse et choisir votre nom d’utilisateur et votre mot de passe. Vous avez fait de nombreuses demandes : patientez environ { $minutes ->
    [one] { $minutes } minute
   *[other] { $minutes } minutes
} avant de redemander.
admin-account-reset-throttled = Si un compte utilise cette adresse, nous lui avons envoyé un message contenant un lien pour choisir un nouveau mot de passe. Vous avez fait de nombreuses demandes : patientez environ { $minutes ->
    [one] { $minutes } minute
   *[other] { $minutes } minutes
} avant de redemander.
admin-account-verified = Votre adresse est confirmée et votre mot de passe est défini. Vous pouvez vous connecter.
admin-account-password-reset = Votre mot de passe a été modifié. Connectez-vous avec le nouveau mot de passe.
admin-account-mismatch = ne correspond pas au mot de passe
admin-address-change-requested = Si cette adresse peut être utilisée, nous y avons envoyé un message. Votre adresse change quand vous ouvrez le lien qu’il contient ; d’ici là, l’adresse actuelle reste en usage.
admin-address-link-requested = Nous avons envoyé un message à votre adresse. Ouvrez le lien qu’il contient pour confirmer l’adresse.
admin-address-throttled = Vous avez fait beaucoup de demandes : attendez environ { $minutes ->
    [one] { $minutes } minute
   *[other] { $minutes } minutes
} avant d’en faire une autre.
admin-address-confirmed = Votre adresse est confirmée.
admin-address-changed = Votre adresse est modifiée et confirmée. Vous avez été déconnecté partout ailleurs, et vos jetons d’API ont pris fin.
admin-address-updates-on = Nous vous enverrons les mises à jour du produit et les mises à jour de sécurité.
admin-address-updates-off = Nous ne vous enverrons pas les mises à jour du produit ni les mises à jour de sécurité.
admin-login-failed = Ces identifiants ne correspondent pas à nos enregistrements.
admin-login-throttled-seconds = Trop de tentatives. Réessayez dans { $count ->
    [one] { $count } seconde
   *[other] { $count } secondes
}.
admin-login-throttled-minutes = Trop de tentatives. Réessayez dans { $count ->
    [one] { $count } minute
   *[other] { $count } minutes
}.
admin-wrong-password = Ce n’est pas votre mot de passe actuel.
admin-config-saved = Configuration enregistrée.
admin-config-import-password-needed = Saisissez votre mot de passe actuel pour prévisualiser ou appliquer l’import.
admin-config-import-preview-needed = Prévisualisez l’import avant de l’appliquer.
admin-config-import-not-previewed = Ce n’est pas l’archive qui a été prévisualisée. Prévisualisez-la de nouveau.
admin-config-import-nothing = Rien à importer : la configuration correspond déjà.
admin-config-imported = Configuration importée : { $created } créé(s), { $updated } mis à jour, { $deleted } supprimé(s).
admin-token-password-needed = Saisissez votre mot de passe actuel pour créer un jeton.
admin-token-revoked = Jeton { $name } ({ $prefix }) révoqué.
admin-caches-cleared = Tous les caches ont été vidés.
admin-assistant-not-configured = L’assistant n’est pas configuré (définissez ai.api_key).
admin-search-throttled = trop de recherches ; réessayez dans { $seconds } secondes
admin-content-stale = Ce contenu a été modifié par quelqu’un d’autre après son ouverture. Rechargez la page et appliquez de nouveau vos modifications.
admin-content-created = « { $title } » a été créé.{ $has_address ->
    [1] { " " }Son adresse est { $address }.
   *[other] { "" }
}
admin-content-saved-notice = « { $title } » a été enregistré.{ $has_address ->
    [1] { " " }Son adresse est { $address }.
   *[other] { "" }
}{ $has_notice ->
    [1] { " " }{ $notice }
   *[other] { "" }
}
admin-translation-added = Traduction « { $title } » ajoutée.{ $has_address ->
    [1] { " " }Son adresse est { $address }.
   *[other] { "" }
}
admin-content-referenced = « { $title } » n’a pas été supprimé : quelque chose y fait référence.
admin-content-deleted = « { $title } » a été supprimé.
admin-content-reverted = « { $title } » a été rétabli à une révision antérieure.
admin-menu-dashboard = Tableau de bord
admin-menu-content = Contenu
admin-menu-structure = Structure
admin-menu-people = Personnes
admin-menu-roles = Rôles
admin-menu-cards = Cartes de compte
admin-menu-own-card = Votre carte
admin-cards-saved = Carte de { $name } enregistrée.
admin-cards-translation-removed = Traduction de la carte supprimée.
admin-cards-settings-saved = Réglages des cartes enregistrés.
admin-menu-permissions = Permissions
admin-menu-browse-plugins = Parcourir les extensions
admin-menu-plugins = Extensions
admin-menu-group-content = Contenu
admin-menu-group-structure = Structure
admin-menu-group-appearance = Apparence
admin-menu-group-people = Personnes
admin-menu-group-languages = Langues
admin-menu-group-system = Système
admin-menu-group-own = Votre compte
admin-menu-plugin-pages = De vos extensions
admin-menu-assistant = Assistant
admin-menu-config = Configuration
admin-menu-audit = Journal d’audit
admin-menu-events = Événements
admin-menu-imports = Importations
admin-menu-jobs = Tâches
admin-menu-mail = Courrier
admin-menu-caches = Caches
admin-menu-text-formats = Formats de texte
admin-menu-media = Médias
admin-menu-paths = Alias d’URL
admin-menu-redirects = Redirections
admin-menu-menus = Menus
admin-menu-scheduled = Planifié
admin-menu-review = En attente de relecture
admin-menu-stages = Étapes de relecture
admin-menu-terms = Termes
admin-menu-themes = Thèmes
admin-menu-placements = Éléments
admin-menu-listings = Listes
admin-menu-search = Recherche
admin-menu-languages = Langues
admin-menu-security = Sécurité de connexion
admin-menu-api-tokens = Jetons d’API
admin-menu-agents = Agents
admin-is-too-long = est trop long
admin-not-a-revision = n’est pas une révision
admin-display-name-invalid = doit commencer par une lettre minuscule et ne contenir que des lettres minuscules, des chiffres et des tirets bas
admin-display-presentation-saved = Présentation « { $label } » enregistrée.
admin-display-entry-form-saved = Formulaire de saisie « { $label } » enregistré.
admin-display-presentation-reset = Présentation « { $name } » réinitialisée.
admin-display-entry-form-reset = Formulaire de saisie « { $name } » réinitialisé.
admin-jobs-retried = La tâche sera relancée.
admin-jobs-cancelled = La tâche a été annulée.
admin-jobs-cancel-requested = La tâche est en cours ; son exécutant a reçu l’ordre de l’arrêter.
admin-jobs-already-finished = La tâche était déjà terminée.
admin-jobs-queue-paused = La file { $queue } est suspendue. Les tâches en cours vont à leur terme.
admin-jobs-queue-was-paused = La file { $queue } était déjà suspendue.
admin-jobs-queue-resumed = Les tâches de la file { $queue } s’exécutent de nouveau.
admin-jobs-queue-not-paused = La file { $queue } n’était pas suspendue.
admin-jobs-purge-state = choisissez les tâches réussies, mortes ou annulées à supprimer
admin-jobs-purged = { $count -> 
    [one] { $count } tâche { $state } supprimée.
   *[other] { $count } tâches { $state } supprimées.
}
admin-redirects-pruned = { $count ->
    [one] { $count } redirection automatique inutilisée supprimée.
   *[other] { $count } redirections automatiques inutilisées supprimées.
}
admin-languages-saved = Langues enregistrées.
admin-languages-chosen = Votre langue a été enregistrée.
admin-schedule-unpublish-after-publish = doit être postérieur à l’heure de publication
admin-schedule-saved = Planification enregistrée.
admin-schedule-time-zone-saved = Fuseau horaire du site enregistré : { $zone }.
admin-schedule-time-zone-saved-planned = Fuseau horaire du site enregistré : { $zone }. { $planned ->
    [one] Une modification planifiée garde son moment, qui s'affiche maintenant à une autre heure. Voyez-la sous Contenu, Planifié.
   *[other] { $planned } modifications planifiées gardent leur moment, qui s'affiche maintenant à une autre heure. Voyez-les sous Contenu, Planifié.
}
admin-share-withdrawn = { $links ->
    [0] Il n’y avait aucun lien à retirer.
    [one] Lien retiré : il ne montre plus rien.
   *[other] { $links } liens retirés : ils ne montrent plus rien.
}
admin-share-settings-saved = { $days ->
    [one] Les nouveaux liens qui partagent un aperçu durent un jour au plus.
   *[other] Les nouveaux liens qui partagent un aperçu durent { $days } jours au plus.
}
admin-schedule-zone-changed = a été saisie dans un autre fuseau : le site utilise maintenant { $zone }. Rechargez la page et vérifiez les heures
admin-already-in-use = est déjà utilisé
admin-cannot-be-changed = ne peut pas être modifié
admin-listings-created = Liste { $label } créée.
admin-listings-saved = Liste { $label } enregistrée.
admin-listings-deleted = Liste supprimée.
admin-listings-type-not-covered = n’est pas un type couvert par les listes
admin-mail-suppressed-notice = Plus aucun courrier ne sera envoyé à { $address }.
admin-mail-allowed = Le courrier vers { $address } est de nouveau autorisé.
admin-mail-not-suppressed = { $address } n’était pas supprimée.
admin-mail-sender-asked = Un lien a été envoyé à { $address }. L’adresse pourra servir dès que quelqu’un l’y aura ouvert et aura appuyé sur le bouton.
admin-mail-sender-removed = Les extensions ne peuvent plus envoyer de messages depuis { $address }. Ceux qui attendent déjà sont encore envoyés.
admin-media-choose-file-notice = choisissez un fichier à téléverser
admin-media-visibility-invalid = doit être public ou privé
admin-media-deleted = « { $name } » a été supprimé.
admin-menus-created = Menu « { $label } » créé.
admin-menus-saved = Menu « { $label } » enregistré.
admin-menus-deleted = Le menu a été supprimé.
admin-paths-alias-set = L’alias est maintenant { $path }.
admin-paths-alias-deleted = L’alias a été supprimé ; son adresse redirige désormais vers la page.
admin-paths-regenerating = Régénération des alias en arrière-plan ; la progression est affichée ci-dessous.
admin-paths-patterns-saved = Modèles de « { $subtype } » enregistrés.
admin-paths-settings-saved = Réglages des chemins enregistrés.
admin-people-created = { $name } créé.
admin-people-saved = { $name } enregistré.
admin-people-deleted = { $name } supprimé.
admin-people-permissions-saved = Permissions enregistrées.
admin-people-link-pending-only = seule une inscription en attente a un lien à envoyer
admin-people-link-sign-up-closed = l’inscription publique est fermée (accounts.registration) : aucun lien de vérification n’est envoyé
admin-people-link-throttled = Trop de demandes pour cette adresse ou depuis ici : réessayez plus tard.
admin-people-link-sent = Un nouveau lien de vérification sera envoyé à { $email }.
admin-placements-saved = Emplacements enregistrés.
admin-plugins-choose-package = choisissez un paquet d’extension à téléverser
admin-plugins-needs-review = { $name } { $version } doit être examiné avant de remplacer la version en cours : examinez la mise à jour.
admin-plugins-active-needs-review = { $name } { $version } est actif mais doit être examiné : accordez ses capacités pour l’activer.
admin-plugins-installed = { $name } { $version } installé.
admin-plugins-active-notice = { $name } { $version } est maintenant actif.
admin-plugins-unknown-capability = `{ $capability }` n’est pas une capacité
admin-plugins-update-discarded = Mise à jour de { $id } abandonnée.
admin-plugins-enabled = { $name } activé.
admin-plugins-disabled = { $name } désactivé.
admin-plugins-uninstalled = { $id } désinstallé.
admin-plugins-confirm-version = Confirmez la version affichée avec les restrictions.
admin-plugins-key-revoked-notice = Clé { $fingerprint } révoquée. Rien de ce qu’elle a signé ne s’installera ni ne s’exécutera.
admin-plugins-key-revoked-stopped = Clé { $fingerprint } révoquée. Arrêtées : { $stopped }. Celles qui sont critiques pour la sécurité continuent de refuser jusqu’à ce que vous les désactiviez ou les désinstalliez.
admin-plugins-recovered = { $id } { $version } récupéré : il s’exécute de nouveau avec ses restrictions, bien que { $signer } l’ait signé.
admin-plugins-recovered-unsigned = { $id } { $version } récupéré : il s’exécute de nouveau avec ses restrictions, bien qu’aucune clé ne l’ait signé.
admin-plugins-settings-saved = Réglages de { $id } enregistrés.
admin-plugins-files-forbidden = vous n’êtes pas autorisé à voir les fichiers de cette extension
admin-redirects-created = { $source } redirige maintenant.
admin-redirects-saved = Redirection de { $source } enregistrée.
admin-redirects-deleted = La redirection a été supprimée.
admin-roles-created = Rôle { $label } créé.
admin-roles-saved = Rôle { $label } enregistré.
admin-roles-deleted = Rôle { $label } supprimé.
admin-search-settings-saved = Réglages de recherche enregistrés ; l’index est en cours de reconstruction.
admin-search-rebuilding = L’index de recherche est en cours de reconstruction.
admin-stages-created = Ensemble d’étapes { $label } créé.
admin-stages-saved = Ensemble d’étapes { $label } enregistré.
admin-stages-deleted = Ensemble d’étapes supprimé.
admin-stages-version-invalid = est `latest` ou `live`
admin-stages-moved = « { $title } » déplacé ({ $stage }).
admin-structure-created = { $label } créé.
admin-structure-saved = { $label } enregistré.
admin-structure-deleted = { $label } supprimé.
admin-structure-renamed = { $label } renommé en `{ $name }` ; son contenu, ses permissions et ses attributions de rôle l’ont suivi.
admin-terms-set-created = Ensemble de termes { $label } créé.
admin-terms-tree-conflict = un terme a été modifié entre-temps par quelqu’un d’autre ; rechargez et réorganisez
admin-terms-tree-saved = Organisation de { $label } enregistrée ({ $moved } déplacé(s)).
admin-text-formats-invalid-document = n’est pas un format de texte : { $error }
admin-text-formats-role-unknown = `{ $role }` n’est pas un rôle
admin-text-formats-saved = Format de texte « { $label } » enregistré.
admin-text-formats-saved-widened = Format de texte « { $label } » enregistré ; il { $widening }.
admin-text-formats-access-saved = Droits d’utilisation de « { $label } » enregistrés.
admin-text-formats-unknown = n’est pas un format de texte
admin-themes-unknown = `{ $theme }` n’est pas un thème
admin-themes-used-notice = Le site utilise maintenant le thème { $theme }.
admin-themes-built-in-notice = Le site utilise maintenant l’apparence intégrée.
admin-themes-previewing-notice = Vous prévisualisez le thème { $theme }. Vous seul le voyez, dans cette session.
admin-themes-preview-ended = La prévisualisation est terminée.
admin-themes-settings-saved = Réglages du thème { $theme } enregistrés.
admin-themes-not-running = Il est activé mais ne s’exécute pas sur ce serveur ; le journal du site en donne la raison.
admin-translations-forbidden = vous n’êtes pas autorisé à traduire cet élément en `{ $code }`
admin-two-step-recovery-used = Vous vous êtes connecté avec un code de récupération ; { $count } restant(s). Configurez de nouveaux codes sur la page de sécurité de connexion.
admin-two-step-setup-cancelled = Le nouvel authentificateur n’a pas été configuré.
admin-own-session-ended = Cette session est terminée.
admin-own-sessions-ended = Vous êtes déconnecté partout sauf dans ce navigateur.
admin-two-step-no-code-needed = Ce compte n’a pas besoin de code d’inscription : il a une application d’authentification, aucun de ses rôles n’en exige une, ou il n’est pas actif.
admin-two-step-off = La connexion en deux étapes est désactivée.
admin-two-step-password-needed = Saisissez votre mot de passe actuel pour confirmer ce changement.
admin-two-step-reset = La connexion en deux étapes de { $name } a été réinitialisée.
admin-two-step-none = { $name } n’avait pas de connexion en deux étapes.
admin-two-step-stepped-up = Confirmé. Refaites maintenant la modification ; pendant dix minutes, cela ne vous sera plus demandé.
admin-view-field-name-invalid = doit être une clé (lettres minuscules, chiffres, tirets bas)
admin-view-field-type-unknown = n’est pas un type de champ
admin-view-cardinality-invalid = doit valoir au moins 1, ou être illimité
admin-view-settings-not-object = doit être un objet
admin-permission-structure-administer = Administrer la structure du contenu
admin-permission-structure-administer-description = Créer, modifier, renommer et supprimer des sous-types et leurs champs — ce qui supprime les valeurs des champs retirés et les droits des sous-types supprimés — y compris par l’import et l’export de configuration (`subtype.*`).
admin-permission-config-administer = Administrer la configuration du site
admin-permission-config-administer-description = Modifier le nom du site et la page d’accueil, et utiliser l’export et l’import de configuration (`system.site`). La structure du contenu et les réglages des extensions dans une archive demandent aussi leurs propres permissions.
admin-permission-assistant-use = Utiliser l’assistant de création d’extensions
admin-permission-assistant-use-description = Envoyer des instructions au fournisseur de modèle d’IA configuré (entraîne un coût).
admin-permission-plugin-administer = Administrer les extensions
admin-permission-plugin-administer-description = Installer, activer (en accordant des capacités), désactiver et désinstaller des extensions, et modifier leurs réglages — y compris des secrets comme des jetons d’API — y compris par l’import et l’export de configuration (`plugin.*`).
admin-permission-jobs-administer = Administrer les tâches en arrière-plan
admin-permission-jobs-administer-description = Voir chaque tâche en arrière-plan en attente, en cours ou terminée (son type, sa file, ses tentatives, son erreur et son résumé — jamais sa charge utile), relancer, annuler et supprimer des tâches, et voir les planifications. Les tâches envoient du courrier et effectuent la maintenance : cela donne accès à tout ce qu’elles font.
admin-permission-cache-administer = Administrer le cache
admin-permission-cache-administer-description = Voir ce que contient le cache et vider tous les caches de chaque instance : le site est plus lent jusqu’à ce qu’ils se reconstituent.
admin-permission-mail-administer = Administrer le courrier sortant
admin-permission-mail-administer-description = Voir comment le courrier est envoyé et l’état de la file de courrier, et bloquer ou autoriser le courrier vers une adresse (la liste de suppression). Le courrier contient des liens de compte : cela donne accès à toutes les adresses auxquelles le site écrit.
admin-permission-audit-view = Voir le journal d’audit
admin-permission-audit-view-description = Lire chaque modification enregistrée des comptes, identifiants, rôles, permissions et de la configuration : qui l’a faite, d’où, et ce qui a changé.
admin-menu-personal-data = Données personnelles
admin-personal-erased = Effacé. Enregistrements : { $records }. Messages en attente : { $messages }. Tâches : { $jobs }. Fichiers : { $files }. Autres valeurs : { $values }.

# Browsing for plugins.
admin-browse-daily-off = Ce site ne cherche plus lui-même les mises à jour.
admin-browse-daily-on = Ce site cherche désormais les mises à jour une fois par jour.
admin-browse-installed = { $name } { $version } récupérée. Voyez ce qu’elle demande, puis activez-la.
admin-browse-looked = Cette liste est la plus récente.
admin-browse-to-review = { $name } { $version } récupérée. Elle attend votre examen avant de remplacer la version active.
admin-browse-waits = { $name } { $version } récupérée. Elle s’activera d’elle-même une fois assez ancienne, ou approuvez-la maintenant.
admin-media-films-saved = Les films de services extérieurs ont été enregistrés.
admin-renditions-invalid = ce n’est pas une déclinaison : { $error }
admin-renditions-saved = La déclinaison { $name } a été enregistrée.
admin-renditions-deleted = La déclinaison { $name } a été supprimée.

## What plugins do to the whole site.
admin-plugin-site-links-ended = Les liens privés ne fonctionnent plus.

# Agents.
admin-agent-made = Agent { $name } créé. Donnez-lui maintenant un jeton.
admin-agent-budgets-saved = Budgets de { $name } enregistrés.
admin-agent-paused = { $name } est suspendu : sa prochaine requête sera refusée.
admin-agent-resumed = { $name } peut de nouveau travailler.
admin-agent-deleted = { $name } est supprimé ; ses jetons ont pris fin.
admin-agents-all-paused = Tous les agents sont suspendus.
admin-agents-all-resumed = Les agents peuvent de nouveau travailler, sauf ceux suspendus un par un.

# La file d’approbation, et l’annulation depuis le journal d’audit.
admin-menu-approvals = Approbations
admin-approvals-ran = Approuvé : { $tool } a été exécuté.
admin-approvals-refused = Demande refusée.
admin-approvals-enabled = Les jetons d’API peuvent maintenant demander une approbation.
admin-approvals-disabled = Les jetons d’API ne peuvent plus demander, et toutes les demandes en attente ont pris fin.
admin-audit-undone = Le changement est annulé.
admin-audit-undone-partly = Le changement est annulé. { $left }

## Imports.
admin-imports-rolling-back = L’importation est en cours d’annulation.

# L’assistant du site.
admin-menu-previews = Aperçus
admin-menu-site-assistant = Assistant du site
admin-site-assistant-will-stop = Le plan s’arrête après l’étape en cours.
