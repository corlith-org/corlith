### Status: unreviewed machine translation.
### L'assistant d'extensions : décrivez une extension, obtenez un brouillon à examiner.

admin-assistant-title = Assistant d'extensions
admin-assistant-description = Décrivez une extension et obtenez un brouillon à examiner. Les brouillons ne sont jamais installés automatiquement.
admin-assistant-not-configured-title = L'assistant n'est pas configuré
admin-assistant-not-configured-body = Aucun fournisseur d'IA n'a été configuré dans les réglages du serveur ; les brouillons ne peuvent donc pas être générés.
admin-assistant-request-legend = Demande d'extension
admin-assistant-plugin-id = Identifiant de l'extension
admin-assistant-plugin-id-help = Nom machine de la nouvelle extension.
admin-assistant-instructions = Que doit faire l'extension ?
admin-assistant-generating-button = Génération…
admin-assistant-generate = Générer un brouillon
admin-assistant-failed-title = Le brouillon n'a pas pu être généré
admin-assistant-cancelled-title = Génération annulée
admin-assistant-cancelled-body = Rien n'a été généré. Modifiez la demande et réessayez.
admin-assistant-connection-ended = La connexion s'est terminée avant la fin du brouillon. Réessayez.
admin-assistant-connection-failed = La connexion au serveur a échoué. Vérifiez votre connexion et réessayez.

## Progression.
admin-assistant-progress = Génération
admin-assistant-output = Sortie du modèle
admin-assistant-sending = Envoi de la demande…
admin-assistant-working = Le modèle travaille sur le brouillon…
admin-assistant-revising = Le modèle révise le brouillon (tour { NUMBER($round, useGrouping: "false") })…
admin-assistant-submitting = Le modèle soumet le brouillon à la vérification…
admin-assistant-rejected = Le brouillon du tour { NUMBER($round, useGrouping: "false") } comportait { $problems ->
    [one] { NUMBER($problems, useGrouping: "false") } problème
   *[other] { NUMBER($problems, useGrouping: "false") } problèmes
} ; le modèle les corrige…

## Le brouillon.
admin-assistant-draft = Brouillon d'extension
admin-assistant-warnings = À vérifier avant d'utiliser ce brouillon
admin-assistant-requested = Capacités demandées
admin-assistant-none = Aucune.
admin-assistant-changes = Changements de capacités par rapport à l'original
admin-assistant-kept = Conservées
admin-assistant-removed = Retirées
admin-assistant-added = Ajoutées
admin-assistant-dependencies = Dépendances
admin-assistant-sdk-only = Uniquement le SDK d'extensions.
admin-assistant-features = (fonctionnalités : { $list })
admin-assistant-files = Fichiers
admin-assistant-no-files = Le brouillon ne contient aucun fichier.
