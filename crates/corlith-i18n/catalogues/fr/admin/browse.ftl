### Browsing for plugins: the list, a plugin's page, and the line about updates on the plugins page
### and the dashboard. What the list says of a plugin is shown as given, never translated here.

browse-title = Parcourir les extensions
browse-description = Trouvez une extension, lisez ce qu’elle fait et ce qu’elle demande, puis installez-la.
browse-installed-plugins = Extensions installées
browse-off-title = Le parcours est désactivé
browse-off = Les réglages de ce site le désactivent (plugins.catalogue.enabled). Vous pouvez toujours envoyer le fichier d’une extension sur la page des extensions.

## Before the first look.
browse-open-title = Rien n’a encore été récupéré
browse-open-remote = Votre serveur va récupérer la liste des extensions auprès de { $from }. La liste est la même pour tous et rien n’est envoyé sur votre site, mais { $from } voit l’adresse de votre serveur et, quand vous ouvrez ou installez une extension, laquelle.
browse-open-folder = La liste des extensions est lue dans { $from } sur votre serveur. Aucun autre serveur n’est contacté.
browse-open = Afficher les extensions

## The list itself.
browse-problem-title = Pas de nouvelle liste
browse-problem-unreachable = { $from } n’a pas répondu, ou n’a pas envoyé la liste.
browse-problem-no_keys = Ce site n’a aucune clé pour vérifier une liste : il n’en accepte donc aucune. Réglez plugins.catalogue.keys, ou utilisez une version de Corlith qui contient les clés de sa propre liste.
browse-problem-not_signed = La liste de { $from } n’est pas signée par une clé à laquelle ce site fait confiance : elle a été refusée. Si cela persiste, quelqu’un la modifie peut-être en chemin.
browse-problem-older = { $from } a envoyé une liste plus ancienne que la vôtre : elle a été refusée. Si cela persiste, quelqu’un retient peut-être de nouvelles versions.
browse-problem-changed = { $from } a envoyé une liste qui diffère de la vôtre sous le même numéro : elle a été refusée. Prévenez la personne qui la gère.
browse-problem-unreadable = Cette version de Corlith ne sait pas lire la liste de { $from }.
browse-problem-kept = Vous voyez la dernière liste valable.
browse-no-keys-title = Cette version de Corlith n’a pas les clés des extensions officielles
browse-no-keys = Elle ne demande donc la liste à personne et ne fait confiance à aucune extension signée par Corlith. Utilisez une version publiée de Corlith, ou indiquez votre propre liste (plugins.catalogue).
browse-old-title = Cette liste est ancienne
browse-old = Personne ne l’a renouvelée depuis le { $date }. L’installation fonctionne toujours, mais de nouvelles versions vous sont peut-être cachées.
browse-foot = Liste du { $issued } de { $from }, récupérée le { $looked }.
browse-look-again = Chercher à nouveau
browse-looking = Recherche…

## Once a day.
browse-daily-question = Chercher les mises à jour une fois par jour ?
browse-daily-help = Votre serveur récupère alors chaque jour la même liste auprès de { $from }. Rien ne s’installe tout seul.
browse-daily-yes = Oui, une fois par jour
browse-daily-no = Non
browse-daily-is-on = Votre serveur cherche les mises à jour une fois par jour.
browse-daily-is-off = Votre serveur ne cherche les mises à jour que lorsque vous choisissez « Chercher à nouveau ».
browse-daily-stop = Ne plus chercher
browse-daily-start = Chercher une fois par jour

## Searching.
browse-search-label = Rechercher des extensions
browse-search-words = Rechercher
browse-category = Catégorie
browse-category-all = Toutes les catégories
browse-category-count = { $name } ({ $count })
browse-sort = Trier par
browse-sort-best = Pertinence
browse-sort-name = Nom
browse-sort-updated = Dernière mise à jour
browse-sort-newest = Nouveautés
browse-only-installed = Seulement les extensions installées
browse-found = { $count ->
    [one] { $count } extension
   *[other] { $count } extensions
  }
browse-nothing = Aucune extension trouvée. Essayez d’autres mots ou toutes les catégories.
browse-unlisted-title = Installées, mais absentes de cette liste
browse-unlisted-help = Elles continuent de fonctionner. Aucune mise à jour n’est proposée ici pour elles.

## Where a plugin stands on this site.
browse-state-available = Version { $version }
browse-state-installed = Installée ({ $version })
browse-state-installed-off = Installée, non activée ({ $version })
browse-state-update = Mise à jour vers { $version }
browse-state-update-security = Mise à jour de sécurité vers { $version }
browse-state-waiting = { $version } en attente
browse-state-misfit-corlith = Nécessite Corlith { $needs }
browse-state-misfit-interface = Nécessite un Corlith plus récent (interface d’extension { $needs })
browse-state-withdrawn = Retirée
browse-state-untrusted = Éditeur non approuvé
browse-state-other = Par { $name }, pas par Corlith
browse-withdrawn-here = Votre version a été retirée

## A plugin's page.
browse-back = Toutes les extensions
browse-by = Par { $author }
browse-license = Licence : { $license }
browse-page = Sa page sur { $from }
browse-install = Installer
browse-update = Récupérer la version { $version }
browse-fetching = Récupération…
browse-install-help = Vous verrez ensuite ce qu’elle demande avant de l’activer.
browse-update-help = Si elle demande quelque chose de nouveau, vous l’examinez d’abord. En attendant, la version { $version } continue de fonctionner.
browse-fetch-told = { $from } voit que l’adresse de votre serveur récupère cette extension.
browse-size = { $size } à récupérer.
browse-failed = Elle n’a pas été récupérée
browse-installed-text = La version { $version } est installée et activée.
browse-installed-off-text = La version { $version } est installée, mais pas activée.
browse-manage = La gérer
browse-enable = Examiner et activer
browse-waiting-until = La version { $version } est là et attend jusqu’au { $until }, ou approuvez-la maintenant.
browse-waiting-review = La version { $version } est là et attend votre examen.
browse-review = L’examiner
browse-other-publisher = Un autre éditeur a signé cette version que celle que vous avez. Vous devrez l’accepter.
browse-misfit-corlith = Aucune version ne fonctionne avec votre Corlith. La plus récente nécessite Corlith { $needs }.
browse-misfit-interface = Aucune version ne fonctionne avec votre Corlith. La plus récente nécessite un Corlith avec l’interface d’extension { $needs }.
browse-withdrawn-text = Elle ne peut pas être installée : elle a été retirée. La liste de { $from } indique : « { $reason } »
browse-untrusted-text = Elle ne peut pas être installée : ce site ne fait pas confiance à son signataire.
browse-other-text = Cette extension est de { $name }, pas de Corlith. Cette version de Corlith ne peut pas installer d’ici les extensions d’autres éditeurs.
browse-withdrawn-here-text = La version que vous avez a été retirée. La liste de { $from } indique : « { $reason } »
browse-before = Vous avez déjà eu cette extension. Ses réglages et ses données ont été supprimés lors de la désinstallation.
browse-withdrawn-key = La liste le dit de tout ce que cet éditeur a signé. Une liste peut se tromper ou être falsifiée : interrogez l’éditeur par un autre moyen avant de révoquer une clé ou de supprimer une extension.
browse-picture = Image
browse-picture-open = { $alt } Agrandir
browse-asks = Ce qu’elle demande
browse-asks-help = Ce que votre autorisation lui permettrait. Ce qu’elle en fait est décrit plus bas.
browse-asks-nothing = Rien.
browse-does = Ce qu’elle fait
browse-can = À quoi cela lui sert
browse-cannot = Ce qu’elle ne peut pas faire
browse-not-yet = Pas encore
browse-then = Après l’activation
browse-needs = Fonctionne avec d’autres extensions
browse-needs-needed = nécessaire
browse-needs-optional = facultative
browse-needs-have = installée ({ $version })
browse-needs-wrong = la version { $version } est installée, il faut { $range }
browse-needs-missing = non installée
browse-needs-unlisted = absente de cette liste
browse-versions = Versions
browse-version-security = Mise à jour de sécurité
browse-version-withdrawn = Retirée. La liste indique : « { $reason } »
browse-versions-more = { $count ->
    [one] et { $count } version plus ancienne
   *[other] et { $count } versions plus anciennes
  }

## The line about updates.
browse-news-title = Mises à jour des extensions
browse-news-updates = { $count ->
    [one] { $count } mise à jour
   *[other] { $count } mises à jour
  }
browse-news-updates-security = { $count ->
    [one] { $count } mise à jour, de sécurité
   *[other] { $count } mises à jour, dont { $security } de sécurité
  }
browse-news-one = { $name } { $version } (vous avez { $installed })
browse-news-one-security = { $name } { $version }, de sécurité (vous avez { $installed })
browse-news-waits-until = { $name } { $version } attend jusqu’au { $until }, ou approuvez-la maintenant
browse-news-waits = { $name } { $version } attend votre examen
browse-news-withdrawn = { $name } { $version } a été retirée. La liste de { $from } indique : « { $reason } »

## The publisher keys on the plugins page.
browse-key-official = Cette clé est fournie avec Corlith et signe ses propres extensions. Pour ne plus lui faire confiance, indiquez dans les réglages du site :

## The key of the ledger, on Browse and on the plugins page.
browse-ledger-missing-title = Toutes les extensions sont suspendues : une clé manque
browse-ledger-missing-1 = La clé qui protège le registre des éditeurs approuvés a disparu. Remettez le fichier { $file } dans le dossier des extensions à partir de votre sauvegarde et redémarrez ; tout fonctionne alors comme avant.
browse-ledger-missing-2 = Sans copie, créez-en une nouvelle avec la première commande, redémarrez, puis décidez avec la seconde de chaque entrée du registre :
browse-ledger-unset-title = Il manque un réglage avant de pouvoir installer des extensions
browse-ledger-unset-1 = Votre site a besoin d’une clé conservée hors de sa base de données, et n’a pas pu en créer une durable lui-même. Exécutez cette commande sur votre serveur :
browse-ledger-unset-2 = Ajoutez ensuite cette ligne à l’environnement de chaque serveur du site, avec ce que la commande a affiché, puis redémarrez :
browse-ledger-unset-value = ce que la commande a affiché
