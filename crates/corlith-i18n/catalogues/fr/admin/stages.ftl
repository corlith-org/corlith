### Status: unreviewed machine translation.
### Étapes de relecture : les ensembles d'étapes, leur formulaire, la file de relecture et l'étape d'un élément.

## La liste des ensembles d'étapes.
admin-stages-title = Étapes de relecture
admin-stages-description = Ensembles d'étapes : les étapes que traversent les éléments d'un type de contenu avant d'être publiés, et les transitions entre elles. Les éléments d'une étape publiée sont publiés.
admin-stages-add = Nouvel ensemble d'étapes
admin-stages-full = Un site compte au plus { $max } ensembles d'étapes.
admin-stages-empty = Il n'y a pas encore d'ensemble d'étapes : le contenu est publié avec sa case Publié.
admin-stages-queue = En attente de relecture
admin-stages-live = Publiée
admin-stages-move-count = { $count ->
    [one] 1 transition
   *[other] { NUMBER($count, useGrouping: "false") } transitions
 }
admin-stages-sets = Ensembles d'étapes
admin-stages-set = Ensemble d'étapes
admin-stages-delete-aria = Supprimer l'ensemble d'étapes { $label }
admin-stages-delete-title = Supprimer l'ensemble d'étapes { $label } ?
admin-stages-delete-message = Ses types de contenu sont alors de nouveau publiés avec leur case Publié. Les éléments gardent leur état de publication actuel.

## Le formulaire.
admin-stages-new-title = Nouvel ensemble d'étapes
admin-stages-edit-title = Ensemble d'étapes : { $label }
admin-stages-form-description = Les étapes que traversent les éléments et les transitions entre elles. Les éléments d'une étape publiée sont publiés ; une version plus récente d'un élément publié attend comme version en attente pendant que la version publiée reste publique.
admin-stages-back = Tous les ensembles d'étapes
admin-stages-basics = L'ensemble d'étapes
admin-stages-label = Nom affiché
admin-stages-name = Nom machine
admin-stages-name-help = Lettres minuscules, chiffres et tirets bas. Il ne peut plus être changé ensuite.
admin-stages-about = Description (pour les concepteurs du site)
admin-stages-stages = Étapes
admin-stages-stages-help = Dans l'ordre. Au moins une étape publiée et une qui ne l'est pas. Au plus { $max } étapes.
admin-stages-stage-n = Étape { $n }
admin-stages-live-stage = Publiée (les éléments de cette étape sont publiés)
admin-stages-add-stage = Ajouter une étape
admin-stages-start = Étape de départ
admin-stages-start-help = Où commencent les nouveaux éléments et les nouvelles versions d'éléments publiés. Elle n'est pas publiée.
admin-stages-moves = Transitions
admin-stages-moves-help = Chaque transition a sa propre permission. Au plus { $max } transitions.
admin-stages-move-n = Transition { $n }
admin-stages-from = De
admin-stages-to = Vers
admin-stages-not-by-author = Les auteurs de la version ne peuvent pas faire cette transition (règle du travail personnel)
admin-stages-note-required = Demande une note
admin-stages-add-move = Ajouter une transition
admin-stages-subtypes = Types de contenu
admin-stages-subtypes-help = Les éléments de ces types de contenu traversent les étapes. Un type de contenu utilise au plus un ensemble d'étapes.
admin-stages-covered = Utilise l'ensemble d'étapes { $set }.
admin-stages-no-types = Il n'y a pas encore de type de contenu.
admin-stages-schedule = Planifications
admin-stages-scheduled-publish = Transition d'une planification de publication
admin-stages-scheduled-unpublish = Transition d'une planification de dépublication
admin-stages-choose = Choisir…
admin-stages-save = Enregistrer l'ensemble d'étapes
admin-stages-default-draft = Brouillon
admin-stages-default-publish = Publier
admin-stages-default-unpublish = Dépublier

## La file de relecture.
admin-stages-queue-description = Éléments en attente d'une transition que vous pouvez faire. Ouvrez un élément pour le relire et faire la transition.
admin-stages-queue-empty = Rien n'est en attente de relecture.
admin-stages-pending-help = La version publiée reste publique pendant que celle-ci attend.
admin-stages-queue-translation = Traduction ({ $langcode })
admin-stages-review = Relire
admin-stages-review-aria = Relire { $title }
admin-stages-content-type = Type de contenu

## L'étape, les transitions et l'historique d'un élément.
admin-stages-own-work = vous avez modifié cette version, donc quelqu'un d'autre doit faire cette transition
admin-stages-problems = Problèmes
admin-stages-review-stage = Étape de relecture
admin-stages-begins-in = Un nouvel élément commence à l'étape
admin-stages-stage-colon = Étape :
admin-stages-live-version = Version publiée :
admin-stages-editing-pending = Vous modifiez une version en attente
admin-stages-pending-before = La version publiée reste publique pendant que cette version plus récente attend à l'étape
admin-stages-pending-after = L'enregistrement modifie la version en attente ; une transition vers une étape publiée la publie.
admin-stages-move = Transition
admin-stages-own-work-choose = Une transition que vous ne pouvez pas faire est affichée mais ne peut pas être choisie : { $reason }.
admin-stages-save-without-moving = Enregistrer sans transition
admin-stages-move-blocked = { $move } ({ $reason })
admin-stages-note = Note
admin-stages-note-needed-kept = Cette transition demande une note. Elle est conservée dans l'historique de l'élément.
admin-stages-note-kept = Conservée dans l'historique de l'élément.
admin-stages-live-move-title = { $label } : faire passer la version publiée à { $to } ?
admin-stages-live-move-live = La version publiée passe à une autre étape publiée.
admin-stages-live-move-down = La version publiée est retirée. Une version en attente reste telle quelle.
admin-stages-note-needed = Cette transition demande une note.
admin-stages-note-missing = Écrivez une note pour cette transition.
admin-stages-published-version = La version publiée
admin-stages-live-moves-help = Ces transitions agissent sur la version que voient les visiteurs maintenant, sans enregistrer le formulaire.
admin-stages-own-work-disabled = Une transition que vous ne pouvez pas faire est affichée désactivée : { $reason }.
admin-stages-created-in = créé à l'étape { $stage }
admin-stages-saved-in = enregistré à l'étape { $stage }
admin-stages-moved-to = passé à l'étape { $stage }
admin-stages-history = Historique
admin-stages-history-empty = Pas encore d'historique.
admin-stages-someone = quelqu'un
admin-stages-current-version = Version actuelle
