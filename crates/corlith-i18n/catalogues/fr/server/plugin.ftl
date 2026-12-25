### Status: unreviewed machine translation.
### What an administrator is told about a package: manifest problems, the consent screen's sentences, grants and settings.

plugin-manifest-too-large = plugin.toml dépasse { NUMBER($max, useGrouping: "false") } octets
plugin-manifest-not-utf8 = plugin.toml n’est pas en UTF-8
plugin-id-too-long = doit comporter au plus { $max } caractères
plugin-id-too-long-for-namespace = les identifiants d’extension comportent au plus { $max } caractères
plugin-theme-only = seul un paquet de `kind = "theme"` déclare `[theme]`
plugin-theme-needs-spec = un paquet de thème déclare `[theme]`
plugin-theme-no-code = un paquet de thème n’exécute aucun code : il ne peut déclarer ni capacités, ni crochets, ni routes, ni permissions, ni réglages, ni dépendances, ni security_critical
plugin-catalogues-count = au plus { $max } catalogues peuvent être déclarés
plugin-catalogue-language = doit être un code de langue en minuscules
plugin-catalogue-path = doit être le chemin d’un fichier `.ftl` parmi les ressources du paquet
plugin-dependency-self = un paquet ne peut pas dépendre de lui-même
plugin-dependencies-count = au plus { $max } dépendances
plugin-capability-twice = `{ $capability }` est listée deux fois
plugin-capabilities-count = au plus { $max } capacités
plugin-hook-name-invalid = `{ $hook }` n’est pas un nom de crochet valide
plugin-hook-twice = `{ $hook }` est listé deux fois
plugin-hook-priority = la priorité de `{ $hook }` doit être comprise entre { $min } et { $max }
plugin-hooks-count = au plus { $max } crochets
plugin-permission-id = `{ $id }` doit être un identifiant de permission valide commençant par `{ $prefix }`
plugin-permission-twice = `{ $id }` est déclarée deux fois
plugin-permissions-count = au plus { $max } permissions
plugin-route-path = chemin `{ $path }` : { $why }
plugin-route-twice = `{ $method } { $path }` est déclarée deux fois
plugin-route-needs-permission = `{ $method } { $path }` doit désigner une permission
plugin-route-permission-invalid = `{ $id }` n’est pas un identifiant de permission valide
plugin-route-permission-foreign = `{ $id }` est une permission d’extension que cette extension ne déclare pas
plugin-route-permission-missing = la permission de route `{ $id }` n’existe pas
plugin-route-title = chemin `{ $path }` : seule une page GET de l’administration sans paramètre peut avoir un titre
plugin-routes-count = au plus { $max } routes
plugin-config-default-type = la valeur par défaut de `{ $key }` ne correspond pas à son type
plugin-config-entries-count = au plus { $max } entrées de configuration
plugin-config-unknown = `{ $key }` n’est pas un réglage de l’extension `{ $plugin }`
plugin-config-type = `{ $key }` doit être de type { $kind }
plugin-config-required = le réglage obligatoire `{ $key }` n’a pas de valeur valide
plugin-text-empty = ne doit pas être vide
plugin-text-too-long = doit comporter au plus { NUMBER($max, useGrouping: "false") } octets
plugin-text-control = ne doit pas contenir de caractères de contrôle ni de changement de sens d’écriture
plugin-fetch-method = méthode HTTP non prise en charge
plugin-key-hex-expected = 64 caractères hexadécimaux attendus
plugin-key-hex-digits = une clé d’éditeur comporte 64 chiffres hexadécimaux
plugin-ledger-key-short = la clé du registre des éditeurs doit comporter au moins { $min } octets
plugin-ledger-key-not-hex = la clé du registre des éditeurs n’est pas en hexadécimal
plugin-grant-unrequested = non demandées par l’extension : { $capabilities }
plugin-grant-missing = l’extension exige ces capacités et ne peut pas démarrer sans elles : { $capabilities }
plugin-interface-mismatch = plugin.toml déclare api_version { $api_version } ({ $declared }), mais le composant a été construit pour { $built }
plugin-capability-invalid = `{ $value }` n’est pas une capacité valide : { $why }
plugin-capability-log = Écrire des messages dans le journal du site.
plugin-capability-kv = Enregistrer et lire ses propres données clé/valeur privées.
plugin-capability-entity-read = Lire chaque entité `{ $entity_type }`, y compris celles non publiées.
plugin-capability-entity-write = Créer, modifier et supprimer des entités `{ $entity_type }`.
plugin-capability-config-read = Lire ses propres réglages de configuration.
plugin-capability-http-fetch = Envoyer des données à https://{ $host } et en recevoir.
plugin-capability-visitor-read = Voir qui est chaque visiteur : son identifiant de compte et ses rôles dans les contrôles d’accès et les listes auxquels elle s’abonne, ce qu’il cherche et filtre dans ces listes, et son menu sur chaque page.
plugin-capability-records = Tenir ses propres enregistrements (commandes, réservations, réponses…) dans les collections qu’elle déclare.
plugin-capability-mail-send = Envoyer des courriels à n’importe qui, depuis l’adresse du site ou un autre expéditeur de ses réglages de messagerie.
plugin-capability-jobs = Travailler en arrière-plan et à heures fixes.
plugin-capability-visits-read = Voir quelles pages sont consultées, depuis quels sites et types d’appareil, sans savoir par qui.
plugin-capability-page-head = Définir le titre, la description et les autres métadonnées de chaque page, que lisent les moteurs de recherche et les réseaux sociaux.
plugin-capability-page-pieces = Proposer des éléments que les rédacteurs peuvent placer dans les pages.
plugin-capability-media-read = Lire chaque fichier de la médiathèque, y compris les fichiers privés.
plugin-capability-media-public = Voir les fichiers publics de la médiathèque, jamais un fichier privé.
plugin-capability-media-write = Ajouter des fichiers à la médiathèque et modifier leurs noms et descriptions.
plugin-capability-content-meta = Modifier les adresses, titres et descriptions de recherche des contenus, les cacher aux moteurs de recherche et ajouter des redirections.
plugin-capability-redirect = Envoyer les visiteurs vers https://{ $host } après l’envoi d’un formulaire.
plugin-capability-accounts-sign-in = Connecter les visiteurs, et leur créer des comptes, par un service extérieur dont Corlith vérifie lui-même la réponse. Jamais pour un compte ayant un rôle d’administration.
plugin-capability-accounts-roles = Donner à des comptes les rôles qu’un administrateur énumère dans ses réglages, jusqu’à une date fixée, et les retirer. Jamais un rôle d’administration.
plugin-capability-package-call = Demander à l’extension « { $package } » ce que celle-ci propose aux autres. Elle reçoit ses réponses, jamais ses droits.
plugin-capability-content-dates = Fixer la date de création du contenu qu’elle écrit, et le moment où un contenu est publié ou retiré de lui-même.
plugin-capability-content-visible = Lire les contenus et termes publiés, seulement tels que le visiteur qui les demande peut les voir, et tels que tout le monde les voit quand personne ne demande. Jamais les brouillons ni ce qui est caché à ce visiteur.
plugin-capability-translations-publish = Publier les traductions qu’elle écrit, sans relecture préalable.
plugin-capability-content-preview = Créer des liens qui montrent la dernière version d’un contenu, même non publiée, à quiconque a le lien, pendant 90 jours au plus.
plugin-capability-page-inspect = Lire les pages publiques terminées telles que les voit un visiteur anonyme, en arrière-plan.
plugin-capability-uploads = Recevoir les fichiers que les visiteurs envoient avec ses formulaires, et les garder pour elle.
plugin-capability-client-signals = Connaître de qui envoie un formulaire une marque qui change chaque jour, son pays et la fréquence de ses envois, mais pas son adresse.
plugin-capability-client-address = Voir l’adresse réseau (IP) des visiteurs qui lui envoient quelque chose, ce qui est une donnée personnelle.
plugin-capability-visitor-contact = Voir le nom et l’adresse e-mail d’une personne connectée pendant qu’elle utilise une de ses pages.
plugin-capability-visitor-guest = Reconnaître pendant 30 jours un navigateur sans compte qui a envoyé quelque chose, comme un panier rempli.
plugin-capability-visitor-returning = Retenir dans le navigateur d’un visiteur qu’il a participé à quelque chose, comme un sondage.
plugin-capability-files-grant = Donner à une personne un lien vers un fichier privé, pour une durée et un nombre de téléchargements.
plugin-capability-consent = Enregistrer ce que les visiteurs acceptent, ce qui décide si des contenus d’autres sites sont chargés et si les visites sont comptées.
plugin-capability-site-gate = Fermer le site ou des parties du site aux visiteurs, en laisser ouvertes, et décider qui passe, qui ne passe jamais et pour combien de temps. Elle peut répondre aux visiteurs qu’une page fermée n’existe pas. La connexion et l’administration restent toujours ouvertes.
plugin-capability-redirects-rules = Décider où mènent les adresses qui n’existent pas, toujours vers des pages de ce site.
plugin-capability-links-short = Créer des adresses de ce site qui mènent à d’autres sites, à la demande d’un administrateur.
plugin-capability-site-files = Écrire les fichiers texte du site destinés aux machines : llms.txt, ads.txt, security.txt, une clé IndexNow et des ajouts à robots.txt.
plugin-capability-sitemap-pages = Inscrire ses propres pages publiques dans le plan du site que lisent les moteurs de recherche.
plugin-capability-cards-visible = Lister des personnes du site pour un visiteur, avec seulement ce que chacune lui montre.
plugin-capability-accounts-observe = Savoir quand un compte est créé ou utilisé pour se connecter, par son seul identifiant.
plugin-capability-accounts-ask = Pour les messages et avis qu’elle envoie : demander en arrière-plan si un compte qu’elle connaît déjà peut voir un contenu qu’elle peut lire elle-même, et voir le nom de ce compte pour les personnes qui peuvent voir les comptes. Si elle est aussi avertie des nouveaux comptes et des connexions, elle peut ainsi découvrir qui peut voir quoi.
plugin-capability-http-fetch-configured = Envoyer et recevoir des données par les hôtes qu’un administrateur saisit dans ses réglages.
plugin-capability-connections = Utiliser les comptes du site auprès d’autres services, après la connexion d’un administrateur, sans voir les clés d’accès.
plugin-capability-links-results = Voir quels liens du contenu publié fonctionnent et où ils sont utilisés.
plugin-hook-needs-capability = le crochet `{ $hook }` livre des données qui demandent la capacité `{ $capability }`
plugin-hook-unavailable = le crochet `{ $hook }` n’est pas disponible pour les extensions (aucun module ne classe ce qu’il transporte)
plugin-hook-description = { $data ->
        [entity] Reçoit les entités `{ $entity_type }` (ou leurs définitions de type et de champ) au fil de leur traitement, y compris celles non publiées ; pour les contrôles d’accès, les listes et les suppressions, elle apprend aussi si le visiteur est connecté et quelles permissions `{ $entity_type }` il détient (qui il est et ses rôles seulement avec `visitor:read`) ; d’une liste, elle ne voit que les types auxquels elle est limitée (les termes de recherche et les filtres du visiteur seulement avec `visitor:read`)
        [page] Reçoit les propriétés partagées de chaque page (nom du site, propriétés ajoutées par d’autres ; le menu du visiteur seulement avec `visitor:read`), jamais le compte du visiteur, ses messages, ses erreurs de formulaire ni ses saisies
        [own] Reçoit uniquement les appels adressés à cette extension
        [visits] Reçoit des lots de consultations de pages (chemin, site d’origine, campagne, type d’appareil, langue, pays), sans savoir de qui ; la marque qui distingue les visiteurs change chaque jour
        [head] Reçoit l’adresse, le titre et la description de chaque page au moment où elle est affichée
        [events] Reçoit des lots de ce qui se passe sur les pages publiques (pages manquantes, recherches), sans savoir de qui ; les mots qui ressemblent à une adresse ou à un numéro de personne sont retirés
        [own_events] Reçoit des lots sur l’usage de ses propres éléments, liens, fichiers et messages, sans savoir par qui
        [accounts] Reçoit l’identifiant d’un compte lorsqu’il est créé ou utilisé pour se connecter
       *[open] Reçoit une notification qui ne contient aucune donnée du site
    }{ $effect ->
        [notify] ; elle ne peut rien changer par ce crochet.
        [entity_veto] ; avec `entity:write:{ $entity_type }`, elle peut arrêter l’opération.
        [entity_collect] ; avec `entity:write:{ $entity_type }`, elle peut ajouter des erreurs de validation ou des restrictions (et donc bloquer l’opération).
        [entity_alter] ; avec `entity:write:{ $entity_type }`, elle peut modifier leur contenu.
        [describe] ; elle peut ajouter des métadonnées que Corlith vérifie et écrit, jamais de balisage.
        [extend] ; elle peut ajouter de nouvelles propriétés, jamais modifier les existantes.
        [veto] ; elle peut arrêter l’opération.
        [collect] ; elle peut ajouter au résultat.
       *[alter] ; elle peut modifier la charge utile.
    }
plugin-needs-interface = `{ $what }` exige api_version = "{ $version }"
plugin-declaration-needs-capability = exige la capacité `{ $capability }`
plugin-declared-twice = `{ $name }` est déclaré deux fois
plugin-declared-count = au plus { $max } entrées
plugin-collection-invalid = collection `{ $collection }` : { $why }
plugin-personal-unsaid = collection `{ $collection }` : l’extension reçoit des données d’un formulaire public, d’un compte ou d’un visiteur. Nommez le champ qui contient l’adresse (`personal`) ou l’identifiant (`personal_id`) de la personne, laissez l’extension les retrouver (`personal_by_hook`), ou dites en une phrase pourquoi les enregistrements ne concernent personne (`not_personal`)
plugin-personal-hooks = traitez à la fois `{ $id }.personal_export` et `{ $id }.personal_erase`, ou aucun des deux
plugin-personal-by-hook-needs-hooks = collection `{ $collection }` : `personal_by_hook` exige les deux points d’extension, `{ $id }.personal_export` et `{ $id }.personal_erase`
plugin-schedule-invalid = la planification `{ $name }` doit avoir un nom en lettres minuscules, chiffres et `_`, et soit `every` (de "5m" à "31d"), soit un `cron` de cinq champs
plugin-pieces-need-hook = les éléments sont dessinés par le crochet `{ $hook }`, auquel l’extension n’est pas abonnée
plugin-piece-name = `{ $name }` n’est pas un nom d’élément (lettres minuscules, chiffres et `_`)
plugin-piece-secret = l’élément `{ $name }` ne peut pas avoir de réglage secret : ce que saisit un rédacteur est du contenu
plugin-route-mount-public = `{ $method } { $path }` : seule une route GET publique peut avoir un chemin du site
plugin-route-mount-invalid = `{ $method } { $path }` : le chemin du site doit commencer par un segment fixe qui n’appartient pas au site et avoir les paramètres de la route
plugin-route-mount-twice = `{ $method } { $path }` : une autre route a ce chemin du site
plugin-route-webhook-public = `{ $method } { $path }` : un webhook est une route POST publique sans permission
plugin-route-challenge-public = `{ $method } { $path }` : seule une route POST publique qui n’est pas un webhook peut avoir une vérification
plugin-route-signed-in-public = `{ $method } { $path }` : `signed_in` est réservé aux routes publiques ; une route d’administration a sa permission
plugin-route-signature-headers = `{ $method } { $path }` : seul un webhook nomme des en-têtes de signature, chacun une fois et en minuscules, et aucun qui porte des identifiants ou une adresse
plugin-roles-need-setting = donner des rôles exige un réglage `{ $key }` de type `list` sans valeur par défaut, qu’un administrateur remplira
plugin-config-options = `{ $key }` : un choix énumère ses options, chacune une fois ; aucun autre type n’en a
plugin-config-secret-default = `{ $key }` est secret et ne peut donc pas avoir de valeur par défaut : quiconque a le paquet pourrait la lire
plugin-declares-records = Tient des enregistrements nommés « { $collection } » jusqu’à sa désinstallation.
plugin-declares-records-for = Tient des enregistrements nommés « { $collection } », chacun jusqu’à { $days } jours après sa dernière modification.
plugin-declares-personal = Les enregistrements « { $collection } » concernent des personnes, retrouvées par l’adresse électronique de « { $field } » : ils font partie de l’export et de l’effacement des données personnelles du site.
plugin-declares-personal-id = Les enregistrements « { $collection } » concernent des personnes, retrouvées par le compte ou l’invité de « { $field } » : ils font partie de l’export et de l’effacement des données personnelles du site.
plugin-declares-personal-by-hook = Les enregistrements « { $collection } » peuvent nommer des personnes, que l’extension retrouve elle-même : elle les indique au site et les efface sur demande.
plugin-declares-not-personal = Les enregistrements « { $collection } » ne concernent personne, selon l’extension : « { $why } »
plugin-declares-personal-unsaid = L’extension reçoit des données de personnes mais ne dit pas si les enregistrements « { $collection } » les concernent : l’export et l’effacement des données personnelles du site les laissent de côté.
plugin-declares-personal-hooks = Indique au site, et efface sur demande, ce qu’elle conserve d’autre sur une personne.
plugin-declares-personal-kv-unsaid = L’extension reçoit des données de personnes et conserve ses propres valeurs, mais ne peut ni indiquer ni effacer ce qu’elles disent d’une personne.
plugin-declares-schedule = Exécute d’elle-même la tâche « { $name } » ({ $when }).
plugin-declares-public = Répond à tout le monde, connecté ou non, à { $method } { $path }.
plugin-declares-public-permission = Répond aux visiteurs ayant la permission `{ $permission }` à { $method } { $path }.
plugin-declares-webhook = Permet à d’autres services de l’appeler à { $path } ; elle doit vérifier elle-même qui appelle.
plugin-declares-piece = Propose l’élément « { $title } ».
plugin-declares-piece-uncached = Propose l’élément « { $title } » ; les pages qui l’affichent sont reconstruites pour chaque visiteur.
plugin-declares-secret = Demande un secret : « { $title } ».
plugin-section-invalid = { $section } `{ $name }` : { $why }
plugin-declares-action = Fait « { $name } » à la demande de : { $packages }.
plugin-declares-action-any = Fait « { $name } » pour toute autre extension qui peut l’appeler.
plugin-declares-filter = Montre sa valeur « { $name } » aux autres extensions et les laisse en proposer une autre.
plugin-declares-filter-handler = Voit la valeur « { $name } » de l’extension « { $package } » et peut en proposer une autre.
plugin-declares-slot = Affiche l’élément « { $name } » de l’extension « { $package } » dans son propre contenu.
plugin-declares-content-type = Ajoute le type de contenu « { $label } » ({ $name }) avec ces champs : { $fields }. Lui et son contenu restent si l’extension est retirée.
plugin-declares-content-type-at = Ajoute le type de contenu « { $label } » ({ $name }), affiché à { $address }, avec ces champs : { $fields }. Lui et son contenu restent si l’extension est retirée.
plugin-declares-account-page = Ajoute la page « { $title } » aux pages de compte de chaque personne connectée.
plugin-declares-measure = Fait compter au site ce que font les visiteurs sur ses pages, sans savoir qui ils sont : { $name } ({ $what }) { $pattern }
plugin-declares-redirect = Répond aux pages manquantes à { $pattern } par { $target } ({ $status }).
plugin-declares-guest-scope = Reconnaît les visiteurs sans compte par le même identifiant que l’extension « { $package } ».
plugin-declares-admin = { $section ->
        [panels] Affiche « { $title } » à côté du formulaire de `{ $entity_type }`, où elle voit ce qui est écrit avant l’enregistrement.
        [cards] Affiche « { $title } » sur le tableau de bord.
        [list_columns] Ajoute la colonne « { $title } » à la liste de `{ $entity_type }`.
       *[list_actions] Ajoute « { $title } » à ce que l’on peut faire des éléments de la liste de `{ $entity_type }`.
    }
plugin-declares-connection = Travaille avec un compte du site chez « { $title } » : un administrateur s’y connecte à { $authorize }, et l’accès ne sert qu’avec { $hosts } (droits : { $scopes }).
plugin-declares-host = Envoie des données à l’hôte qu’un administrateur saisit dans « { $title } ».
