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
plugin-hook-needs-capability = le crochet `{ $hook }` livre des données qui demandent la capacité `{ $capability }`
plugin-hook-unavailable = le crochet `{ $hook }` n’est pas disponible pour les extensions (aucun module ne classe ce qu’il transporte)
plugin-hook-description = { $data ->
        [entity] Reçoit les entités `{ $entity_type }` (ou leurs définitions de type et de champ) au fil de leur traitement, y compris celles non publiées ; pour les contrôles d’accès, les listes et les suppressions, elle apprend aussi si le visiteur est connecté et quelles permissions `{ $entity_type }` il détient (qui il est et ses rôles seulement avec `visitor:read`) ; d’une liste, elle ne voit que les types auxquels elle est limitée (les termes de recherche et les filtres du visiteur seulement avec `visitor:read`)
        [page] Reçoit les propriétés partagées de chaque page (nom du site, propriétés ajoutées par d’autres ; le menu du visiteur seulement avec `visitor:read`), jamais le compte du visiteur, ses messages, ses erreurs de formulaire ni ses saisies
        [own] Reçoit uniquement les appels adressés à cette extension
       *[open] Reçoit une notification qui ne contient aucune donnée du site
    }{ $effect ->
        [notify] ; elle ne peut rien changer par ce crochet.
        [entity_veto] ; avec `entity:write:{ $entity_type }`, elle peut arrêter l’opération.
        [entity_collect] ; avec `entity:write:{ $entity_type }`, elle peut ajouter des erreurs de validation ou des restrictions (et donc bloquer l’opération).
        [entity_alter] ; avec `entity:write:{ $entity_type }`, elle peut modifier leur contenu.
        [extend] ; elle peut ajouter de nouvelles propriétés, jamais modifier les existantes.
        [veto] ; elle peut arrêter l’opération.
        [collect] ; elle peut ajouter au résultat.
       *[alter] ; elle peut modifier la charge utile.
    }
