### Status: unreviewed machine translation.

### Text the kernel shows to people: refusals of the authority gate, permission titles, API messages, configuration imports and account notices.

# Browsing for plugins.
kernel-browse-daily-off = Les réglages de ce site ne lui permettent pas de chercher lui-même les mises à jour (plugins.catalogue.daily_look).
kernel-browse-no-catalogue = Ce site n’a pas de liste d’extensions à installer. Relancez la recherche sur la page Parcourir.
kernel-browse-not-offered = Cette version n’est plus proposée pour votre site. Rouvrez l’extension pour voir ce qui l’est.
kernel-browse-not-opened = Un administrateur doit d’abord ouvrir la page Parcourir, qui indique à qui votre serveur s’adressera.
kernel-browse-off = Le parcours des extensions est désactivé dans les réglages de ce site (plugins.catalogue.enabled).
kernel-browse-package-differs = Le fichier n’est pas celui que la liste décrit : il n’a pas été ouvert et rien n’a été installé. Réessayez plus tard ; si cela persiste, prévenez la personne qui gère la liste.
kernel-browse-package-unreachable = Le fichier de l’extension n’a pas pu être récupéré. Rien n’a été installé. Réessayez plus tard.

kernel-access-subtype-create = { $subtype } : créer
kernel-access-subtype-delete-any = { $subtype } : supprimer tous
kernel-access-subtype-delete-own = { $subtype } : supprimer les siens
kernel-access-subtype-edit-any = { $subtype } : modifier tous
kernel-access-subtype-edit-own = { $subtype } : modifier les siens
kernel-access-subtype-translate-any = { $subtype } : traduire tous
kernel-access-subtype-translate-own = { $subtype } : traduire les siens
kernel-access-delete-also = supprimer ceci supprimerait aussi « { $title } », que vous n’avez pas le droit de supprimer
kernel-access-no-stages = ce type de contenu n’a pas d’étapes
kernel-access-publish-translation = seule une personne autorisée à modifier l’original peut publier la traduction d’un élément non publié
kernel-revert-unreviewed-version = Cette version a été enregistrée pour relecture et jamais publiée : elle ne peut pas être restaurée.
kernel-access-refused-create = vous n’avez pas le droit de créer ce contenu ({ $subtype })
kernel-access-refused-delete = vous n’avez pas le droit de supprimer ce contenu ({ $subtype })
kernel-access-refused-edit = vous n’avez pas le droit de modifier ce contenu ({ $subtype })
kernel-access-refused-translate = vous n’avez pas le droit de traduire ce contenu ({ $subtype }) en `{ $language }`
kernel-access-view-published = { $label } : voir le contenu publié
kernel-access-view-unpublished = { $label } : voir le contenu non publié
kernel-access-view-unpublished-description = Voir les éléments non publiés de tous les sous-types, quel qu’en soit le propriétaire.
kernel-api-fields-hidden = ce type de contenu masque des champs à certains appelants : ses champs ne peuvent être ni filtrés ni triés
kernel-api-field-not-offered = ne vous est pas proposé par le formulaire de saisie de ce type de contenu
kernel-items-field-too-large = est trop grand : au plus { $bytes } octets et au plus { $values } valeurs
kernel-items-stale-revision = L’élément a été modifié depuis la révision indiquée : relisez-le et faites votre modification sur sa dernière révision.
kernel-paths-menu-changed = Le menu a été modifié depuis sa lecture : relisez-le et faites votre modification sur le menu tel qu’il est maintenant.
kernel-items-revert-publishes = restaurer cette révision publierait l’élément ou le retirerait : publiez-le ou dépubliez-le d’abord, puis restaurez-la
kernel-keys-form = une clé est faite de lettres minuscules, de chiffres et de `_`, et commence par une lettre
kernel-keys-taken-by = « { $title } » a déjà cette clé : chaque élément d’un type a la sienne
kernel-keys-not-free = cette clé n’est pas libre : un élément de ce type l’a ou l’a eue, et une clé n’est jamais donnée à un autre élément
kernel-keys-of-the-original = une traduction a la clé de l’élément qu’elle traduit : définissez-la sur celui-ci
kernel-keys-retired = un élément de ce type a eu cette clé : une clé n’est jamais donnée à un autre élément
kernel-keys-permission = donner sa clé à un élément demande la permission `content.set_keys`
kernel-keys-replace-needs-rekey = cet élément a déjà une clé : la changer retire l’ancienne pour toujours, ce que fait `content.rekey` (ou `term.rekey`), avec confirmation
kernel-keys-not-retired = un élément a cette clé maintenant : seule une clé retirée est libérée
kernel-system-permission-set-keys = Donner leurs clés aux éléments de contenu et aux termes
kernel-system-permission-set-keys-description = Définir ou changer la clé stable par laquelle les outils et les fichiers de contenu nomment un élément ou un terme. Qui la détient décide de ce qu’une clé désigne.
kernel-system-permission-set-dates = Fixer les dates de création à l’import
kernel-system-permission-set-dates-description = Indiquer quand un élément créé par un import a été fait, comme son fichier de contenu le dit.
kernel-system-permission-content-files = Charger et écrire des fichiers de contenu
kernel-system-permission-content-files-description = Exporter le contenu à clé du site vers un répertoire de fichiers, et charger un tel répertoire dans le site (`corlith content export`, `import`, `prune`) : les outils lisent chaque élément, y compris ceux non publiés ou masqués, sans appliquer les règles d’accès de chacun, et écrivent n’importe lequel. Ils ne s’exécutent que pour l’opérateur de la ligne de commande, quiconque d’autre détienne cette permission (un administrateur les détient toutes).
kernel-system-permission-imports = Importer un site et voir ce que les imports ont fait
kernel-system-permission-imports-description = Lire les exécutions de `corlith import` et leurs messages, qui nomment des éléments de l’ancien site, y compris non publiés. Et annuler un import depuis sa page, une fois le mot de passe confirmé, ce qui supprime ce qu’il a créé et que personne n’a modifié depuis. Un import ne s’exécute que depuis la ligne de commande, par l’opérateur du site, quiconque d’autre détienne cette permission.
kernel-api-field-shared = est commun à toutes les langues : modifiez-le sur l’élément lui-même, pas dans une traduction
kernel-api-language-unknown = `language` ne désigne aucune des langues activées de ce site
kernel-api-page-with-cursor = parcourez les résultats avec `cursor`
kernel-api-source-when-added = se choisit quand la traduction est ajoutée
kernel-api-title-needed = est requis pour ajouter une traduction
kernel-api-translation-forbidden = Vous n’avez pas le droit de modifier cette traduction.
kernel-api-translation-move-later = ajoutez d’abord la traduction, puis faites un déplacement en la modifiant
kernel-api-given-once = `{ $key }` ne peut être donné qu’une fois
kernel-api-idempotency-key = de 1 à 64 lettres, chiffres, `-`, `_`, `.` ou `:`
kernel-api-no-body = Cette opération n’accepte pas de corps.
kernel-api-param-is-id = `param` est un identifiant
kernel-api-param-required = `param` est requis par cette liste
kernel-api-param-unused = cette liste n’accepte pas de `param`
kernel-api-path-once = `path` ne peut être donné qu’une fois
kernel-api-path-required = `path` est requis
kernel-api-path-shape = `path` est un chemin de ce site, commençant par `/`
kernel-api-permission-administer = Administrer les jetons d’API
kernel-api-permission-administer-description = Voir et révoquer les jetons d’API de tous les comptes. Créer des jetons pour un autre compte exige l’autorité complète (administrateurs, ligne de commande).
kernel-api-permission-own = Utiliser des jetons d’API
kernel-api-permission-own-description = Créer et révoquer ses propres jetons pour l’API web. Un jeton agit comme son propriétaire (restreint à sa portée, s’il en a une) jusqu’à son expiration ou sa révocation.
kernel-api-q-required = `q` est requis
kernel-api-q-too-long = `q` est trop long
kernel-api-query-invalid = la requête n’est pas valide
kernel-api-query-problem = `{ $key }` { $problem }
kernel-api-query-string-invalid = la chaîne de requête n’est pas valide
kernel-api-referenced = Quelque chose référence cet élément : il ne peut pas être supprimé tant que c’est le cas.
kernel-api-revoke-needs-token = Seule une requête faite avec un jeton d’API peut le révoquer.
kernel-api-search-accounts-permission = Rechercher des comptes exige la permission d’administrer les utilisateurs.
kernel-api-tokens-active-only = Les jetons d’API ne sont créés que pour des comptes actifs
kernel-api-tokens-needs-permission = Créer des jetons d’API exige la permission `{ $permission }`.
kernel-api-tokens-narrowed-needs-scopes = Un jeton limité à une portée ne peut créer que des jetons à portée, chacune comprise dans la sienne.
kernel-api-tokens-others-only-by-admins = Seuls les administrateurs peuvent créer des jetons d’API pour un autre compte.
kernel-api-tokens-too-many = un compte ne peut détenir que { $max } jetons d’API actifs au plus ; révoquez-en un d’abord
kernel-api-type-values = `type` vaut `content` ou `term`
kernel-api-unknown-parameter = paramètre de requête inconnu `{ $key }`
kernel-api-version-values = vaut `latest` ou `live`
kernel-api-write-permission = Modifier le contenu exige la permission d’utiliser l’interface d’administration.
kernel-body-too-large = La requête dépasse ce que ce site accepte ({ $limit }). Choisissez un fichier plus petit.
kernel-form-too-large = Le formulaire a envoyé plus que les { $limit } permis. Rien n’a été enregistré. Raccourcissez votre saisie et renvoyez-le.
kernel-subtype-rename-same = le nouveau nom est le nom actuel
kernel-subtype-rename-taken = un sous-type nommé `{ $name }` existe déjà
kernel-config-choose-archive = choisissez une archive de configuration à téléverser
kernel-config-document-problem = { $name } : { $problem }
kernel-config-import-needs = importer `{ $name }` exige la permission `{ $permission }`
kernel-config-invalid-yaml = { $name } : YAML invalide : { $error }
kernel-config-not-a-plugin-setting = { $name } : n’est pas un réglage de plugin (`{ $form }`)
kernel-config-not-imported = { $name } : n’est pas une configuration importée par ce site (aucun schéma enregistré)
kernel-config-too-many = un site a au plus { $max } documents nommés `{ $prefix }…` : cette importation en laisserait davantage
kernel-config-plugin-not-installed = { $name } : le plugin `{ $id }` n’est pas installé ici
kernel-config-plugin-secret = { $name } : un secret ne s’importe pas ; saisissez-le sur la page de réglages du plugin (`{ $redacted }` garde celui enregistré ici)
kernel-config-secret-redacted = { $name } : le secret a été masqué et n’est pas défini ici
kernel-config-only-missing = absents des documents fournis : { $names }
kernel-config-site-local = { $name } : décrit l’installation d’origine et ne peut pas être importé
kernel-events-permission = Voir les événements d’exploitation
kernel-events-permission-description = Voir la page des événements : avertissements et erreurs, tâches et courriels en échec, défauts de plugins et connexions limitées, avec leurs détails. Ils peuvent nommer les réseaux des comptes, les plugins et le fonctionnement interne du site ; c’est pourquoi c’est restreint.
kernel-extract-content-type = Requête attendue avec `Content-Type: application/json`
kernel-governance-account-beyond-actor = Vous ne pouvez modifier que des comptes dont vous pourriez attribuer vous-même les rôles : chaque permission qu’ils confèrent doit être détenue par vous, et aucune ne doit être restreinte.
kernel-governance-admin-account = Seuls les administrateurs peuvent modifier le compte d’un administrateur.
kernel-governance-admin-flag = Seuls les administrateurs peuvent changer si un rôle est un rôle d’administrateur.
kernel-governance-admin-role-delete = Seuls les administrateurs peuvent supprimer un rôle d’administrateur.
kernel-governance-admin-role-grants = Un rôle d’administrateur détient toutes les permissions ; ses attributions ne sont pas conservées et ne peuvent donc pas être modifiées.
kernel-governance-admin-roles-only-by-admins = Seuls les administrateurs peuvent attribuer ou retirer des rôles d’administrateur.
kernel-governance-admin-two-step-mark = Seuls les administrateurs peuvent changer si un rôle détenu par un administrateur (y compris le rôle authentifié) exige la connexion en deux étapes.
kernel-governance-anonymous-restricted = Les permissions restreintes ne peuvent pas être accordées aux visiteurs qui ne sont pas connectés.
kernel-governance-authenticated-restricted = Accorder une permission restreinte à tous les utilisateurs connectés demande une confirmation.
kernel-governance-cannot-assign = `{ $name }` ne peut pas être attribué
kernel-governance-code-required = Saisissez un code de votre application d’authentification, ou l’un de vos codes de récupération.
kernel-governance-last-admin = Le site doit conserver au moins un administrateur actif.
kernel-governance-last-admin-delete = le dernier administrateur actif ne peut pas être supprimé
kernel-governance-last-role-administrator = Le site doit conserver au moins un compte actif capable d’administrer les rôles.
kernel-governance-named-reason = `{ $name }` : { $reason }
kernel-governance-needs-permission = Ce changement exige la permission `{ $permission }`.
kernel-governance-no-authority = Cet acteur ne peut pas modifier les comptes, les rôles ou les permissions.
kernel-governance-not-an-authority-tool = Cet outil ne déclare pas qu’il modifie qui peut faire quoi ; il ne le peut donc pas.
kernel-governance-read-only-tool = Cet outil ne fait que lire ; il ne peut donc rien modifier.
kernel-governance-not-a-role = n’est pas un rôle
kernel-governance-not-declared = `{ $id }` n’est pas une permission déclarée
kernel-governance-not-held = Vous ne pouvez accorder que les permissions que vous détenez vous-même.
kernel-governance-only-your-own = Seul le compte lui-même modifie sa propre connexion en deux étapes.
kernel-governance-pending-no-roles = Une inscription en attente ne reçoit de rôles qu’une fois son adresse confirmée (ou si vous la rendez active) : jusque-là, toute personne qui connaît l’adresse peut demander un nouveau lien de confirmation.
kernel-governance-pending-only-by-sign-up = Seule une inscription libre peut être en attente ; choisissez actif ou bloqué.
kernel-governance-reason-list = { $reason } ({ $list })
kernel-governance-required-stays = Votre rôle exige la connexion en deux étapes : remplacez l’application d’authentification au lieu de la retirer.
kernel-governance-restricted-by-admins = Seuls les administrateurs peuvent accorder des permissions restreintes.
kernel-governance-revoke-not-held = Vous ne pouvez révoquer que les permissions que vous détenez vous-même.
kernel-governance-enrolment-credentials = Ce compte doit encore configurer la connexion en deux étapes : modifier son adresse ou son mot de passe nécessite la permission `user.two_step.reset`.
kernel-governance-step-up-needed = Confirmez que c’est bien vous (votre mot de passe, et un code de votre application d’authentification si vous en utilisez une) pour faire cette modification.
kernel-governance-revoke-restricted-by-admins = Seuls les administrateurs peuvent révoquer des permissions restreintes.
kernel-governance-role-beyond-actor = Vous ne pouvez attribuer ou retirer que des rôles dont vous détenez vous-même les permissions et qui ne comportent aucune permission restreinte.
kernel-governance-role-built-in = le rôle `{ $name }` est intégré et ne peut pas être supprimé
kernel-governance-role-change-beyond-actor = Vous ne pouvez modifier ou supprimer que des rôles dont vous détenez vous-même les permissions et qui ne comportent aucune permission restreinte.
kernel-governance-role-not-held = Le compte n’a pas le rôle `{ $name }`.
kernel-address-already-confirmed = Votre adresse est déjà confirmée.
kernel-address-already-yours = est déjà votre adresse
kernel-address-unconfirmed-updates = Confirmez d’abord votre adresse.
kernel-governance-self-block = Vous ne pouvez pas bloquer votre propre compte.
kernel-governance-self-delete = Vous ne pouvez pas supprimer votre propre compte.
kernel-governance-self-demote = Vous ne pouvez pas retirer votre propre accès d’administrateur.
kernel-governance-self-lockout = Vous ne pouvez pas retirer votre propre accès à cette page.
kernel-governance-titled-reason = { $title } : { $reason }
kernel-governance-trusted-roles-only = Le téléversement et la gestion des fichiers ne peuvent être accordés qu’aux rôles qu’un administrateur attribue, jamais à tous les utilisateurs connectés ni aux visiteurs : toute personne peut devenir utilisateur connecté là où l’inscription est ouverte.
kernel-plugin-address-placeholders = doit contenir les parties variables de la page, une fois chacune et rien d’autre entre accolades : { $names }
kernel-plugin-address-reserved = ne doit pas commencer par « { $segment } » : le site l’utilise
kernel-plugin-address-shape = doit être un chemin comme /events : minuscules, chiffres, traits d’union et tirets bas
kernel-plugin-address-used = est déjà l’adresse de la page d’une autre extension : { $address }
kernel-plugin-busy = Cette partie du site a trop à faire en ce moment. Rien n’a été modifié. Réessayez dans quelques secondes.
kernel-plugin-form-entries = Ajoutez ou retirez des entrées : il y en a trop ou pas assez.
kernel-plugin-form-expired = Ce formulaire est resté ouvert longtemps. Vos réponses sont conservées : veuillez l’envoyer à nouveau.
kernel-plugin-form-file-again = Veuillez choisir de nouveau le fichier : une page ne peut pas le garder.
kernel-plugin-form-file-size = Ce fichier est trop volumineux. Il peut faire jusqu’à { $max } Mo.
kernel-plugin-form-file-type = Ce type de fichier n’est pas accepté. Choisissez parmi : { $types }.
kernel-plugin-form-files = Choisissez au plus { $max } fichiers.
kernel-plugin-form-invalid = L’envoi n’a pas pu être lu.
kernel-plugin-form-none-chosen = Rien n’a été choisi. Revenez en arrière et choisissez au moins une ligne.
kernel-plugin-form-refused = L’envoi n’a pas été accepté, car il ne vient pas d’une page que vous avez ouverte ici. Revenez en arrière, rechargez la page et réessayez.
kernel-plugin-form-refused-title = Non envoyé
kernel-plugin-form-required = Veuillez remplir ce champ.
kernel-plugin-form-too-fast = C’était très rapide. Vérifiez vos réponses et envoyez à nouveau le formulaire.
kernel-plugin-form-too-long = C’est trop long.
kernel-plugin-form-trapped = Un champ qui doit rester vide a été rempli, peut-être par votre navigateur. Revenez en arrière, videz-le et réessayez.
kernel-plugin-form-value = Cette réponse ne semble pas correcte. Veuillez la vérifier.
kernel-plugin-page-busy = Trop de requêtes sont venues de votre connexion. Réessayez dans { NUMBER($seconds, useGrouping: "false") } secondes.
kernel-plugin-page-busy-title = Veuillez patienter un instant
kernel-plugin-page-full = Ce site reçoit trop d’envois en ce moment. Réessayez dans { NUMBER($seconds, useGrouping: "false") } secondes.
kernel-plugin-page-slow = La requête est arrivée trop lentement. Réessayez, peut-être avec un fichier plus petit.
kernel-plugin-page-leaving = Vous allez être dirigé vers { $host }.
kernel-plugin-page-leaving-link = Continuer vers { $host }
kernel-plugin-page-leaving-title = Continuer sur { $host }
kernel-plugin-paused = Cette partie du site a échoué plusieurs fois et fait une courte pause. Rien n’a été modifié. Réessayez dans une minute.
kernel-plugin-piece-setting = n’est pas une valeur acceptée par ce réglage
kernel-plugin-piece-unknown = « { $plugin } » n’a pas d’élément « { $name } »
kernel-plugin-unfinished = Cela a pris trop de temps et a été arrêté. Une partie est peut-être faite : vérifiez d’abord, puis réessayez le reste par petites portions.
kernel-plugins-acknowledge-each = Ce changement retire ces restrictions : { $restrictions }. Reconnaissez-les toutes pour continuer.
kernel-plugins-acknowledge-nothing = Ce changement ne retire aucune restriction ; il n’y a rien à reconnaître.
kernel-plugins-capability-admins-only = seuls les administrateurs peuvent l’accorder
kernel-plugins-capability-needs = `{ $capability }` : vous ne pouvez accorder que ce que vous détenez vous-même ; cela exige { $needed }
kernel-plugins-confirm-each = { $id } est critique pour la sécurité : le désactiver ou le désinstaller retire ces restrictions : { $restrictions }. Confirmez-les toutes pour continuer.
kernel-plugins-confirm-nothing = { $id } n’est pas critique pour la sécurité : il n’y a rien à confirmer.
kernel-plugins-key-format = une clé d’éditeur compte 64 chiffres hexadécimaux
kernel-plugins-ledger-adopt-admin-only = Seuls les administrateurs peuvent adopter le registre des éditeurs.
kernel-plugins-not-a-plugin-administrator = Vous ne pouvez pas administrer les plugins.
kernel-plugins-not-a-setting = `{ $key }` n’est pas un réglage du plugin `{ $id }`
kernel-plugins-not-a-version = `{ $version }` n’est pas une version
kernel-plugins-password-required = Saisissez votre mot de passe actuel pour confirmer ce changement.
kernel-plugins-recover-admin-only = Seuls les administrateurs peuvent récupérer une version de plugin.
kernel-plugins-recover-reason-required = Indiquez pourquoi cette version est récupérée.
kernel-plugins-removal-admin-only = Seuls les administrateurs peuvent désactiver, désinstaller ou modifier les réglages d’un plugin qui restreint l’accès : retirer une restriction demande plus d’autorité qu’en ajouter une.
kernel-plugins-removing-restrictions-admin-only = Seuls les administrateurs peuvent exécuter une version qui retire des restrictions : retirer une restriction demande plus d’autorité qu’en ajouter une.
kernel-plugins-revoke-key-admin-only = Seuls les administrateurs peuvent révoquer une clé d’éditeur.
kernel-plugins-revoke-reason-required = Indiquez pourquoi la clé est révoquée.
kernel-plugins-stale-state = Les plugins ont été modifiés ailleurs (par un autre serveur ou en ligne de commande) depuis le chargement de cette page. La liste a été actualisée ; veuillez réessayer.
kernel-plugins-wrong-password = Ce n’est pas votre mot de passe actuel.
kernel-site-front-page-subtype = n’est pas un sous-type de contenu
kernel-site-home-page-form = n’est ni un élément ni une liste
kernel-site-home-page-item = n’est pas un élément de contenu publié
kernel-site-home-page-listing = n’est pas une liste ayant sa propre page, utilisable sans valeur dans son adresse
kernel-site-invalid-settings = n’est pas un réglage de site valide : { $error }
kernel-site-name-length = doit compter de 1 à { $max } caractères
kernel-site-slogan-length = doit compter au plus { $max } caractères, sans saut de ligne
kernel-site-unknown-document = n’est pas un document de configuration connu de ce site
kernel-step-up-throttled = Trop de tentatives. Réessayez dans { NUMBER($seconds, useGrouping: "false") } secondes.
kernel-own-session-gone = Cette session est déjà terminée.
kernel-two-step-change-code-issued = Un administrateur a créé un code d’inscription pour votre compte. Quiconque possède ce code et votre mot de passe peut configurer une application d’authentification pour votre compte.
kernel-two-step-change-session-ended = L’un des endroits où votre compte était connecté a été déconnecté depuis votre page de sécurité de connexion.
kernel-two-step-change-sessions-ended = Votre compte a été déconnecté partout sauf dans un navigateur, depuis votre page de sécurité de connexion, et ses jetons d’API ne fonctionnent plus.
kernel-two-step-change-code-used = L’un des codes de récupération de votre compte a été utilisé ; il en reste { $left }.
kernel-two-step-change-new-codes = De nouveaux codes de récupération ont été créés pour votre compte ; les anciens ne fonctionnent plus.
kernel-two-step-change-replaced = L’application d’authentification de votre compte a été remplacée et de nouveaux codes de récupération ont été créés.
kernel-two-step-change-reset = Un administrateur a réinitialisé la connexion en deux étapes de votre compte : son application d’authentification et ses codes de récupération ont été supprimés.
kernel-two-step-change-key-reset = La clé de la connexion en deux étapes du site a été remplacée : votre application d’authentification et vos codes de récupération ne fonctionnent plus et ont été supprimés. Configurez de nouveau la connexion en deux étapes.
kernel-two-step-change-turned-off = La connexion en deux étapes a été désactivée pour votre compte : son application d’authentification et ses codes de récupération ont été supprimés.
kernel-two-step-change-turned-on = La connexion en deux étapes a été activée pour votre compte : une application d’authentification a été configurée.
kernel-two-step-change-wrong-codes = Votre mot de passe a servi à vous connecter, mais { $failures } codes de connexion en deux étapes erronés ont été saisis ensuite aujourd’hui.
kernel-two-step-change-wrong-codes-locked = Votre mot de passe a servi à vous connecter, mais { $failures } codes de connexion en deux étapes erronés ont été saisis ensuite aujourd’hui : jusqu’à demain, votre compte ne se connecte qu’avec un code de récupération.
kernel-two-step-sign-in-again = Votre connexion a pris trop de temps ou n’a pas été commencée ici. Connectez-vous de nouveau.
kernel-system-permission-status = Voir l’état et les routes du site
kernel-system-permission-status-description = Lire la version du site, l’état de sa base de données et de ses migrations, le stockage, le courriel, les tâches, la recherche et le cache, l’endroit et l’état des sauvegardes planifiées, ainsi que chaque route avec ce qu’elle exige (les outils `site.status` et `routes.list`). Cela décrit le fonctionnement du site ; cette permission est donc restreinte.
kernel-plugin-mail-unsubscribe = Se désabonner
kernel-plugin-mail-unsubscribe-question = Ne plus recevoir ces messages ?
kernel-plugin-mail-unsubscribed = Vous ne recevrez plus ces messages.
kernel-plugin-mail-unsubscribe-failed = Le désabonnement n’a pas abouti. Veuillez réessayer plus tard.
kernel-mail-sender-invalid = Ce n’est pas une adresse électronique.
kernel-mail-sender-own = C’est déjà l’adresse du site.
kernel-mail-sender-known = Elle est déjà confirmée.
kernel-mail-sender-suppressed = Aucun message n’est envoyé à cette adresse : le lien n’arriverait pas. Autorisez-la d’abord de nouveau.
kernel-mail-sender-most = Un site a au plus { $most } expéditeurs.
kernel-mail-sender-subject = { $site } peut-il envoyer des messages depuis cette adresse ?
kernel-mail-sender-text = L’administration de { $site } souhaite que ses messages viennent de { $address }. Si vous êtes d’accord, confirmez-le dans les { $days } jours. Si vous ne savez pas pourquoi vous recevez ce message, ne faites rien.
kernel-mail-sender-button = Confirmer l’adresse
kernel-mail-sender-question = Autoriser le site à envoyer des messages depuis votre adresse ?
kernel-mail-sender-done = Merci. Le site peut désormais envoyer des messages depuis votre adresse.
kernel-mail-sender-over = Ce lien ne fonctionne plus. Demandez-en un nouveau à l’administration du site.
kernel-mail-sender-failed = L’adresse n’a pas pu être confirmée. Veuillez réessayer plus tard.
kernel-plugin-challenge-number = { $n ->
    [1] un
    [2] deux
    [3] trois
    [4] quatre
    [5] cinq
    [6] six
    [7] sept
    [8] huit
    [9] neuf
    [10] dix
    [11] onze
    [12] douze
    [13] treize
    [14] quatorze
    [15] quinze
    [16] seize
    [17] dix-sept
   *[18] dix-huit
}
kernel-plugin-challenge-question = Pour montrer qu’une personne envoie ceci : combien font { $a } plus { $b } ?
kernel-plugin-challenge-continue = Continuer
kernel-plugin-challenge-hint = Un nombre ou un mot. Votre navigateur peut répondre pour vous.
kernel-plugin-challenge-wrong = Ce n’était pas la réponse. Répondez à la nouvelle question et renvoyez le formulaire.
kernel-plugin-challenge-again = Répondez de nouveau à la question : celle-ci a déjà servi ou est trop ancienne.
kernel-plugin-upload-required = Choisissez un fichier.
kernel-plugin-upload-count = { $max } fichiers au plus.
kernel-plugin-upload-json = Ce n’est pas un fichier JSON, ou il est endommagé.
kernel-plugin-upload-type = Types de fichiers acceptés : { $types }.
kernel-plugin-upload-size = Un fichier peut avoir { $max } octets au plus.
kernel-plugin-upload-grown = L’image est réécrite sans ses détails cachés et dépasse alors { $max } octets. Choisissez-en une plus petite.
kernel-plugin-upload-too-many = Vous avez envoyé trop de fichiers aujourd’hui. Réessayez demain.
kernel-plugin-upload-full = Les fichiers ne peuvent pas être reçus pour le moment.
kernel-plugin-connection-settings = Remplissez d’abord le réglage « { $setting } ».
kernel-plugin-connection-attempt = Cette connexion n’a pas été lancée ici, a pris trop de temps ou a déjà servi. Recommencez.

## What a plugin closed.
kernel-plugin-gate-wrong = Ce n’est pas le mot de passe.
kernel-plugin-gate-wait = Trop d’essais. Veuillez attendre { $seconds ->
    [one] { NUMBER($seconds, useGrouping: "false") } seconde
   *[other] { NUMBER($seconds, useGrouping: "false") } secondes
  }.
kernel-plugin-gate-days = doit être compris entre 1 et { $max } jours
kernel-plugin-gate-password = Saisir le mot de passe
kernel-plugin-gate-sign-in = Se connecter

# Maintenance mode and deploys.
kernel-system-permission-maintenance = Activer et désactiver le mode maintenance, et utiliser le site pendant celui-ci
kernel-system-permission-maintenance-description = Pendant la maintenance du site, les visiteurs et toute personne sans cette permission sont invités à revenir plus tard. Qui la détient peut utiliser tout le site pendant ce temps, et activer ou désactiver la maintenance.
kernel-system-permission-deploy = Consigner les déploiements
kernel-system-permission-deploy-description = Marquer une étape unique d’une mise à niveau comme faite, ou comme à refaire (les outils `deploy.mark` et `deploy.run` ; un déploiement lui-même ne se lance que depuis la ligne de commande).
kernel-maintenance-title = Nous revenons bientôt
kernel-maintenance-text =
    { $minutes ->
        [one] Ce site est en cours de maintenance et n’est pas disponible pour le moment. Veuillez réessayer dans environ { $minutes } minute.
       *[other] Ce site est en cours de maintenance et n’est pas disponible pour le moment. Veuillez réessayer dans environ { $minutes } minutes.
    }
kernel-maintenance-sign-in = Se connecter pour gérer le site

## Agents : des identités à côté des personnes, avec un propriétaire, des jetons et des budgets.
kernel-agents-permission = Administrer les agents
kernel-agents-permission-description = Voir tous les agents, suspendre et supprimer n’importe lequel, et créer des agents, des jetons et des budgets pour soi. Pour les agents d’un autre compte, créer et réactiver exigent un administrateur.
kernel-agents-not-by-one = Un agent ne peut ni créer ni modifier des agents, des jetons ou des budgets.
kernel-agents-only-itself = Un agent peut lire ce qui le concerne, et rien sur un autre agent.
kernel-agents-name-form = lettres minuscules, chiffres, `-` et `_`, en commençant par une lettre ou un chiffre ; { $max } caractères au plus
kernel-agents-name-taken = ce nom est pris ; un agent supprimé garde le sien
kernel-agents-active-owner = le propriétaire doit être un compte actif
kernel-agents-too-many = un compte ne peut posséder que { $max } agents au plus ; supprimez-en un d’abord
kernel-agents-budget-range = entre 0 et { $max }
kernel-agents-owner-or-admin = Seul le propriétaire de l’agent ou un administrateur peut faire cela.
kernel-agents-paused-by-another = Quelqu’un d’autre a suspendu cet agent : un administrateur doit le réactiver.
kernel-agents-resume-all-admin = Seuls les administrateurs peuvent réactiver tous les agents.
kernel-agents-paused = Cet agent est suspendu. Les administrateurs du site peuvent le réactiver.
kernel-agents-all-paused = Tous les agents de ce site sont suspendus. Les administrateurs du site peuvent les réactiver.
kernel-agents-calls-used-up = Cet agent a épuisé ses appels pour cette minute.
kernel-agents-changes-used-up = Cet agent a épuisé ses modifications pour aujourd’hui.
kernel-agents-tokens-used-up = Il reste aujourd’hui à cet agent trop peu de jetons de modèle pour cette requête.
kernel-agents-model-unattributed = Ce travail ne dit pas au nom de qui il interroge un modèle : il a été refusé.

# Le premier administrateur d’un nouveau site.
kernel-first-run-taken = Ce site a déjà un compte : il est installé.
kernel-first-run-another = Une autre installation a commencé avec cette base de données. Poursuivez celle-là, ou utilisez une base vide.
kernel-first-run-ended = Ce site a déjà été installé. Créez un compte avec `corlith user create`.

## La file d’approbation : ce qu’un jeton d’API ne peut pas faire, il peut le demander à une personne.
kernel-system-permission-approvals = Décider de ce que demandent les jetons d’API
kernel-system-permission-approvals-description = Voir ce qui attend une personne, l’approuver ou le refuser. Approuver, c’est faire l’appel soi-même : il faut donc aussi les permissions de ce qui est demandé.
kernel-approvals-only-tokens-ask = Seul un jeton d’API demande une approbation : une personne fait l’appel elle-même.
kernel-approvals-only-a-person = Seule une personne peut en décider.
kernel-approvals-enable-admin = Seuls les administrateurs peuvent autoriser les jetons d’API à demander une approbation.
kernel-approvals-off = Ce site ne reçoit pas de demandes d’approbation. Un administrateur peut les activer.
kernel-approvals-too-long = { $max } caractères au plus
kernel-approvals-too-large = { $max } octets au plus
kernel-approvals-too-many = { $max } demandes au plus peuvent attendre à la fois. Attendez que certaines soient décidées.
kernel-approvals-full = Trop de demandes attendent sur ce site. Réessayez plus tard.
kernel-approvals-not-waiting = Cette demande n’attend plus ({ $state }).
kernel-approvals-asker-gone = Le demandeur n’a plus le droit de faire cela : la demande a pris fin.
kernel-approvals-plan-changed = Ce que ferait cette demande a changé depuis son affichage. Rien n’a été exécuté : examinez-la de nouveau.
kernel-approvals-changed-while-running = Quelque chose a changé pendant l’approbation. Rien n’a été exécuté, et la demande a pris fin.
# What the site itself says of a request (`corlith_kernel::told`).
kernel-told-type = Type
kernel-told-title = Titre
kernel-told-published = Publié
kernel-told-published-value = { $published ->
    [yes] oui
   *[no] non
}
kernel-told-review = En relecture
kernel-told-review-value = une version modifiée attend d’être relue
kernel-told-address = Adresse
kernel-told-no-address = il n’a pas de page à lui
kernel-told-languages = Langues
kernel-told-languages-more = { $languages }, et { $count } de plus que vous ne pouvez pas voir
kernel-told-owner = Propriétaire
kernel-told-no-owner = personne
kernel-told-owner-unseen = quelqu’un que vous ne pouvez pas voir
kernel-told-menus = Liens dans les menus
kernel-told-menus-value = { $menus } : ils restent dans le menu et ne sont plus affichés
kernel-told-then = Conséquences
kernel-told-unpublished = Les visiteurs ne voient plus ni l’élément ni ses traductions. Ce qui y renvoie reste tel quel et ne l’affiche plus.
kernel-told-unpublished-review = Les visiteurs ne voient plus ni l’élément ni ses traductions. Ce qui y renvoie reste tel quel et ne l’affiche plus. Seule la version publiée est retirée : la version plus récente en relecture y reste et peut encore être publiée.
kernel-told-move = Passage d’étape
kernel-told-note = Note
kernel-told-deleted = Il est supprimé définitivement, avec ses révisions et ses traductions. Son adresse et les redirections vers lui sont abandonnées. Les contenus qui l’affichent dans leur texte restent tels quels et n’affichent plus rien à sa place.
kernel-told-key = Clé
kernel-told-key-none = aucune pour l’instant
kernel-told-key-retired = { $key }, retirée pour toujours : aucun autre élément ne pourra la prendre
kernel-told-key-new = Nouvelle clé
kernel-told-not-all = Cela supprime plus que l’élément lui-même, et vous n’avez pas le droit de tout supprimer.
kernel-told-removes = Supprimé avec lui : { $title } ({ $kind }, { $language }, { $published ->
    [yes] publié
   *[no] non publié
})
kernel-told-changes = Modifié : { $title } ({ $kind }) perd sa référence à ce qui est supprimé
kernel-told-moves-up = Modifié : { $title } ({ $kind }) passe au premier niveau de son ensemble
kernel-told-unseen-removes = Supprimé avec lui, sans que vous puissiez le voir : { $count } ({ $kind })
kernel-told-unseen-changes = Modifié, sans que vous puissiez le voir : { $count } ({ $kind })
kernel-told-menu = Menu
kernel-told-link-title = Lien
kernel-told-link-untitled = sans titre propre
kernel-told-link-target = Mène à
kernel-told-link-item = { $title } ({ $kind })
kernel-told-link-unseen = un élément que vous ne pouvez pas voir
kernel-told-link-gone = un élément qui n’existe plus
kernel-told-link-key = { $key }, qui ne désigne rien que vous puissiez voir
kernel-told-link-shown = Affiché
kernel-told-link-shown-value = { $shown ->
    [yes] oui
   *[no] non
}
kernel-told-link-above = Sous
kernel-told-link-top = rien : il est au premier niveau du menu
kernel-told-link-below = Liens en dessous
kernel-told-link-nothing-below = aucun
kernel-told-quoted = « { $text } »
kernel-told-another-type = un autre type
kernel-told-unseen-hides = Retiré avec lui, sans que vous puissiez le voir : { $count } de ses traductions
kernel-told-addresses = Adresses
kernel-told-addresses-value = { $count } abandonnées définitivement
kernel-told-redirects = Redirections
kernel-told-redirects-value = { $count } qui mènent à ce qui est supprimé, retirées définitivement
kernel-told-keys = Clés
kernel-told-keys-value = { $count } de ce qui est supprimé avec lui, retirées pour toujours
kernel-told-files = Fichiers
kernel-told-files-value = { $count } que rien d’autre n’utilise, supprimés définitivement après un certain temps
kernel-told-embeds = Affiché dans
kernel-told-embeds-value = { $count } des éléments qui restent : ils n’affichent plus rien à sa place
kernel-approvals-too-much = Cela supprimerait ou modifierait plus de { $max } éléments à la fois : on ne peut pas le demander.
kernel-approvals-unseen = Cela supprime ou modifie aussi ce que vous ne pouvez pas voir. Quelqu’un qui peut tout voir doit décider.

## Annuler depuis le journal d’audit.
kernel-undo-changed-since = Cela a de nouveau été modifié depuis l’enregistrement. Annulez d’abord la modification suivante, ou modifiez à la main.
kernel-undo-only-a-person = Seule une personne peut annuler un changement enregistré.
kernel-undo-hidden = L’enregistrement vous est masqué : vous ne pouvez pas l’annuler.
kernel-undo-deleted = Ce qui a été supprimé n’est pas conservé et ne peut pas être remis en place ici.
kernel-undo-credential = Les mots de passe, jetons, sessions et clés ne sont pas rétablis : créez-en de nouveaux.
kernel-undo-not-kept = L’enregistrement ne contient pas ce qu’il y avait avant.
kernel-undo-own-page = Les changements de ce genre s’annulent là où ils se font.
kernel-undo-event = Ceci consigne un événement : il n’y a aucun changement à annuler.
kernel-undo-structure = Rétablir un type de contenu pourrait effacer ce que contiennent ses éléments. Modifiez-le à la main.
kernel-undo-history = C’est dans l’historique de l’élément qu’un état antérieur est rétabli.
kernel-undo-unknown = Cette version ne connaît pas ce genre d’enregistrement.
kernel-undo-translation-left = La traduction en { $language } n’est pas rétablie : { $why }
kernel-undo-translation-unrecorded = l’enregistrement de la suppression ne la contient pas, car ceux qui peuvent lire cet enregistrement ne peuvent pas tous lire la traduction.

# --- L’assistant du site ------------------------------------------------------------------

kernel-system-permission-previews = Voir les aperçus du site
kernel-system-permission-previews-description = Voir quels aperçus existent, combien de temps ils durent, et les noms de ce qui diffère entre eux et le site, y compris des éléments et des réglages que le compte ne peut pas voir lui-même ; cette permission est donc restreinte.
kernel-system-permission-site-assistant = Utiliser l’assistant du site
kernel-system-permission-site-assistant-description = Décrire en langage courant ce que le site doit avoir, et recevoir un plan à exécuter. Ce qui est écrit, et ce que l’assistant lit du site, est envoyé au modèle de langage configuré pour ce site. Un plan ne fait que ce que la personne peut faire elle-même.
kernel-site-assistant-off = L’assistant du site n’est pas disponible sur ce site.
kernel-site-assistant-only-a-person = Seule une personne connectée peut utiliser l’assistant du site.
kernel-site-assistant-not-offered = `{ $tool }` ne fait pas partie de ce que l’assistant peut mettre dans un plan.
kernel-site-assistant-no-such-field = le type créé par le plan n’a pas de champ « { $field } »
kernel-site-assistant-busy = L’assistant travaille encore pour vous, peut-être dans une autre fenêtre. Attendez qu’il ait fini, ou arrêtez-le.
kernel-site-assistant-cleared = La conversation a été effacée entre-temps : la réponse n’a pas été conservée.
kernel-site-assistant-gone = Il n’y a plus de plan. Les conversations sont supprimées un jour après leur dernière modification.
kernel-site-assistant-plan-changed = Le plan, ou le site, a changé depuis son affichage. Rien n’a été exécuté. Regardez le plan tel qu’il est maintenant.
kernel-site-assistant-step-refused = Une étape du plan ne peut pas être exécutée. Retirez-la d’abord.
kernel-site-assistant-changed-while-running = Le site a changé depuis l’affichage de cette étape : elle n’a pas été exécutée.
kernel-site-assistant-fault = Le site n’a pas pu le faire à cause d’une erreur interne. Le journal du serveur en dit plus.
kernel-site-assistant-account-gone = Le compte ne peut plus faire cela : il a été déconnecté ou bloqué entre-temps.
kernel-site-assistant-message-empty = Dites ce que vous voulez pour votre site.
kernel-site-assistant-message-long = au plus { $max } caractères
kernel-site-assistant-too-many-messages = Une conversation a au plus { $max } messages. Recommencez-en une nouvelle.
kernel-site-assistant-day-used-up = Vous avez utilisé ce que l’assistant peut dépenser pour une personne en un jour. Il sera de nouveau disponible demain (UTC).
kernel-site-assistant-no-answer = Le modèle n’a pas donné de réponse.
kernel-site-assistant-limit-calls = Le modèle a été arrêté : il a fait plus d’allers-retours qu’une réponse ne le permet. Le plan est peut-être incomplet.
kernel-site-assistant-limit-tokens = Le modèle a été arrêté : la réponse a utilisé tout ce qu’elle peut dépenser. Le plan est peut-être incomplet.
kernel-site-assistant-limit-time = Le modèle a été arrêté : la réponse a pris trop de temps. Le plan est peut-être incomplet.
kernel-site-assistant-model-failed = Le modèle de langage n’a pas pu être joint ou n’a pas donné de réponse utilisable. Le plan est resté tel quel. Réessayez plus tard.
kernel-site-assistant-model-changed = Le site utilise désormais un autre modèle de langage que celui de cette conversation : une nouvelle conversation a donc commencé. Ce qui a été dit et prévu auparavant ne lui est pas envoyé.
kernel-site-assistant-step-type-create = Créer le type de contenu « { $label } » ({ $name })
kernel-site-assistant-step-type-add-field = Ajouter le champ « { $label } » ({ $name }) au type de contenu { $type }
kernel-site-assistant-step-type-change-field = Modifier la présentation du champ { $field } du type de contenu { $type }
kernel-site-assistant-step-type-remove-field = Retirer le champ { $field } du type de contenu { $type }, avec tout ce qui y est écrit
kernel-site-assistant-step-term-create-set = Créer l’ensemble de termes « { $label } » ({ $name })
kernel-site-assistant-step-listing-update = Modifier la liste { $name }
kernel-site-assistant-step-listing-delete = Supprimer la liste { $name }
kernel-site-assistant-step-menu-create = Créer le menu « { $label } » ({ $menu })
kernel-site-assistant-step-menu-rename = Nommer le menu { $menu } « { $label } »
kernel-site-assistant-destroys-values = { $items ->
    [0] Cette étape détruit le champ. Aucun élément n’y a de valeur actuellement.
    [one] Cette étape détruit du contenu : un élément perd ce qui est écrit dans ce champ. Elle ne peut pas être annulée ici.
   *[other] Cette étape détruit du contenu : { $items } éléments perdent ce qui est écrit dans ce champ, chaque traduction étant comptée. Elle ne peut pas être annulée ici.
}
kernel-site-assistant-destroys-listing = Cette étape supprime la liste et sa page. Ce qu’elle liste reste.
kernel-site-assistant-destroys = Cette étape détruit quelque chose.
kernel-site-assistant-destroys-later = une étape qui détruit quelque chose ne peut pas venir après une étape qui modifie le même type, ses éléments ou la même liste : placez-la avant cette étape, ou dans un plan à part
kernel-site-assistant-confirm-step = L’étape { $number } détruit quelque chose : confirmez-la séparément. Rien n’a été exécuté.
kernel-site-assistant-no-such-value = Seul un texte, un nombre ou un oui ou non que l’étape contient déjà peut être modifié, en une autre valeur du même genre.
kernel-site-assistant-step-long = les valeurs d’une étape ont ensemble au plus { $max } octets
kernel-site-assistant-step-listing-create = Créer la liste « { $label } »
kernel-site-assistant-step-listing-create-page = Créer la liste « { $label } », avec une page à l’adresse { $path }
kernel-site-assistant-step-content-create = Créer un élément de type { $type } : « { $title } »
kernel-site-assistant-step-content-update = Modifier l’élément { $id } de type { $type }
kernel-site-assistant-step-content-publish = Publier l’élément { $id } de type { $type }
kernel-site-assistant-step-term-create = Créer le terme « { $title } » dans { $type }
kernel-site-assistant-step-term-update = Modifier le terme { $id } dans { $type }
kernel-site-assistant-step-menu-add = Ajouter le lien « { $title } » au menu { $menu }
kernel-site-assistant-step-menu-update = Modifier le lien { $id } du menu { $menu }
kernel-site-assistant-step-other = Exécuter { $tool }
kernel-site-assistant-no-right-on-new-type = seul un administrateur peut ensuite remplir le nouveau type { $type } : personne n’a encore de droit sur ses éléments
kernel-backup-start-admin = Seul un administrateur peut lancer une sauvegarde.
kernel-jobs-never-paused = La file { $queue } ne peut pas être suspendue : elle contient ce qui ne doit pas attendre, comme les réinitialisations de mot de passe et ce que les extensions apprennent des suppressions.
kernel-jobs-no-such-queue = Il n’y a pas de file { $queue }.
kernel-jobs-nothing-waits = Rien dans la file { $queue } ne peut attendre : il n’y a rien à suspendre.
