### Status: unreviewed machine translation.
### La médiathèque et le téléversement de fichiers.

admin-media-title = Médias
admin-media-all = Tous les fichiers téléversés.
admin-media-own = Les fichiers que vous avez téléversés.
admin-media-no-upload = Vous ne pouvez pas téléverser de fichiers ; vous pouvez consulter la médiathèque.
admin-media-library = Médiathèque
admin-media-empty = Aucun fichier n'a encore été téléversé.
admin-media-name = Nom
admin-media-size = Taille
admin-media-visibility = Visibilité
admin-media-public = public
admin-media-private = privé
admin-media-used = Utilisé
admin-media-used-times = { NUMBER($count, useGrouping: "false") } { $count ->
    [one] fois
   *[other] fois
 }
admin-media-uploaded-at = Téléversé

## Le formulaire de téléversement.
admin-media-upload-form = Téléverser un fichier
admin-media-file = Fichier
admin-media-up-to = Jusqu'à { $size }.
admin-media-visibility-public = Public : toute personne disposant du lien
admin-media-visibility-private = Privé : seulement les personnes qui peuvent voir le contenu qui l'utilise
admin-media-progress = Progression du téléversement
admin-media-upload = Téléverser
admin-media-choose-file = Choisissez un fichier à téléverser.
admin-media-uploading = Téléversement de { $name }.
admin-media-uploaded = { $name } téléversé.
admin-media-kind-refused = Les fichiers de ce type ne sont pas acceptés. Types acceptés : { $list }.
admin-media-upload-failed = Le téléversement a échoué.
admin-media-upload-unsent = Le téléversement n'a pas pu être envoyé. Vérifiez votre connexion et réessayez.

## Un fichier.
admin-media-back = Retour à la médiathèque
admin-media-delete-aria = Supprimer { $name }
admin-media-delete-title = Supprimer « { $name } » ?
admin-media-delete-message = Le fichier est supprimé définitivement.
admin-media-in-use = Ce fichier ne peut pas être supprimé tant qu'un contenu l'utilise. Retirez-le d'abord des éléments listés ci-dessous.
admin-media-preview-alt = Aperçu de { $name }
admin-media-dimensions = Dimensions
admin-media-dimensions-value = { NUMBER($width, useGrouping: "false") } × { NUMBER($height, useGrouping: "false") } pixels
admin-media-temporary = Temporaire : pas encore utilisé par un contenu
admin-media-permanent = Permanent
admin-media-sha = SHA-256
admin-media-usage = Où il est utilisé
admin-media-usage-more = { $count ->
    [one] …et un autre endroit.
   *[other] …et { NUMBER($count, useGrouping: "false") } autres endroits.
 }
admin-media-unused = Rien n'utilise ce fichier.
admin-media-field-use = (champ { $field })
admin-media-text-use = (son texte nomme le fichier)
admin-media-cited-use = (son texte nomme le fichier ; écrit par quelqu'un qui ne pouvait pas le joindre, il n'empêche pas de le supprimer)
admin-media-revision-use = (une de ses révisions nomme le fichier ; elle n'empêche pas de le supprimer)
admin-media-working-copy-use = (une copie de travail non enregistrée nomme le fichier ; elle n'empêche pas de le supprimer)
admin-media-new-working-copy-use = Votre copie de travail non enregistrée d'un nouvel élément (elle n'empêche pas de supprimer le fichier)
admin-media-configuration-use = La configuration du site
admin-media-configuration-named-use = La configuration du site : { $name }
admin-media-key-value-use = Des données enregistrées par un module ou une extension
admin-media-redirect-use = Une redirection
admin-media-redirect-named-use = Une redirection depuis { $name }
admin-media-hidden-live-use = Quelque chose que vous ne pouvez pas voir utilise le fichier
admin-media-hidden-kept-use = Quelque chose que vous ne pouvez pas voir nomme le fichier (cela n'empêche pas de le supprimer)
admin-media-purge = Effacer
admin-media-purge-aria = Effacer { $name } quoi qui le nomme
admin-media-purge-title = Effacer « { $name } » ?
admin-media-purge-message = Le fichier et ses déclinaisons sont retirés du stockage, même si quelque chose le nomme. { $count ->
    [0] Rien ne le nomme actuellement.
    [one] L'endroit listé ci-dessous affichera une image manquante ou un lien qui ne mène nulle part à sa place.
   *[other] Les { NUMBER($count, useGrouping: "false") } endroits listés ci-dessous afficheront une image manquante ou un lien qui ne mène nulle part à sa place.
 } Les copies déjà gardées par un navigateur ou un autre cache peuvent encore être affichées pendant { NUMBER($minutes, useGrouping: "false") } { $minutes ->
    [one] minute
   *[other] minutes
 } au plus ; les sauvegardes ne sont pas atteintes. Votre mot de passe peut vous être demandé d'abord.
admin-media-purged = { $name } effacé : ses copies stockées ont disparu. Un dernier passage dans { NUMBER($hours, useGrouping: "false") } { $hours ->
    [one] heure
   *[other] heures
 } retire ce qu'une écriture encore en cours laisserait, puis l'effacement est enregistré comme terminé. Les copies gardées ailleurs peuvent encore être affichées pendant { NUMBER($minutes, useGrouping: "false") } { $minutes ->
    [one] minute
   *[other] minutes
 } au plus.
admin-media-purge-requested = Effacement de { $name } demandé : { $count ->
    [one] une copie stockée n'est pas encore retirée
   *[other] { NUMBER($count, useGrouping: "false") } copies stockées ne sont pas encore retirées
 } ; le retrait est réessayé jusqu'à ce que le stockage le confirme. Les copies gardées ailleurs peuvent encore être affichées pendant { NUMBER($minutes, useGrouping: "false") } { $minutes ->
    [one] minute
   *[other] minutes
 } au plus.
admin-media-delete-unseen = { $count ->
    [one] Un endroit que vous ne pouvez pas voir nomme ce fichier ; il en sera privé.
   *[other] { NUMBER($count, useGrouping: "false") } endroits que vous ne pouvez pas voir nomment ce fichier ; ils en seront privés.
 }
admin-media-same-content = Fichiers identiques
admin-media-same-content-description = Ces fichiers que vous pouvez gérer ont exactement le même contenu. Effacer celui-ci les laisse : effacez chacun depuis sa propre page.
admin-media-renditions-title = Les visiteurs chargent chaque image en taille réelle
admin-media-renditions-link = Déclinaisons d’image
admin-media-renditions = Ce site ne crée pas de copies réduites de ses images : les pages sont donc lentes sur un téléphone. Ajoutez des tailles sur la page Déclinaisons d’image, ou ajoutez les lignes ci-dessous au fichier de réglages du serveur puis redémarrez-le. Les images déjà présentes recevront bientôt leurs copies réduites.

## Films of outside services

admin-media-films = Films de services extérieurs
admin-media-films-description = Les extensions peuvent montrer des films de ces services. Autorisé, un film se lit dans la page quand le visiteur appuie sur lecture ; la page dit auparavant quel service est contacté. Sinon, il reste un lien.
admin-media-films-host = Contacte { $host } une fois le bouton pressé. Le service apprend l’adresse du visiteur et que le film est sur votre site.
admin-renditions-title = Déclinaisons d’image
admin-renditions-description = Les copies réduites que le site crée de ses images. Une page montre celle qui convient.
admin-renditions-fixed-title = Fixées par le serveur
admin-renditions-fixed = Les déclinaisons viennent du fichier de réglages du serveur ([media] renditions) et s’y modifient.
admin-renditions-none = Ce site ne crée aucune déclinaison.
admin-renditions-add = Ajouter une déclinaison
admin-renditions-back = Médiathèque
admin-renditions-all = Toutes les déclinaisons
admin-renditions-table = Déclinaisons d’image
admin-renditions-name = Nom
admin-renditions-name-help = Minuscules, chiffres et tirets bas. Il ne pourra plus être changé.
admin-renditions-label = Nom affiché
admin-renditions-steps = Ce qu’elle fait
admin-renditions-format = Format
admin-renditions-format-keep = Celui de l’image
admin-renditions-quality = Qualité
admin-renditions-quality-help = De 1 à 100. Elle s’applique au JPEG.
admin-renditions-used = Utilisée par
admin-renditions-unused = Rien
admin-renditions-use = { $type }.{ $subtype } : { $name } ({ $field })
admin-renditions-sample = Exemple
admin-renditions-sample-alt = « { $file } » tel que la déclinaison « { $rendition } » le montre
admin-renditions-sample-size = { $width } × { $height } pixels
admin-renditions-no-sample = Ajoutez une image publique à la médiathèque pour voir un exemple.
admin-renditions-change = Modifier { $name }
admin-renditions-delete = Supprimer { $name }
admin-renditions-delete-title = Supprimer cette déclinaison ?
admin-renditions-delete-message = Les copies réduites créées avec « { $name } » sont retirées. Les pages qui la demandaient montrent l’image d’origine.
admin-renditions-delete-in-use = Utilisée. Choisissez d’abord une autre taille à chaque endroit.
admin-renditions-new-title = Nouvelle déclinaison
admin-renditions-edit-title = Déclinaison { $name }
admin-renditions-step = Étape { $number }
admin-renditions-operation = Opération
admin-renditions-op-scale = Tenir dans le cadre en gardant les proportions
admin-renditions-op-resize = Étirer à cette taille exacte
admin-renditions-op-scale-and-crop = Remplir cette taille et rogner le reste
admin-renditions-op-crop = Découper cette taille
admin-renditions-width = Largeur en pixels
admin-renditions-height = Hauteur en pixels
admin-renditions-upscale = Agrandir une image plus petite
admin-renditions-anchor = Partie conservée
admin-renditions-anchor-center = Le milieu
admin-renditions-anchor-top-left = En haut à gauche
admin-renditions-anchor-top = Le haut
admin-renditions-anchor-bottom = Le bas
admin-renditions-add-step = Ajouter une étape
admin-renditions-step-added = Étape { $number } ajoutée.
admin-renditions-step-removed = Étape { $number } retirée.
admin-renditions-side-help = De 1 à { $max }.
admin-renditions-scale-help = Donnez une largeur, une hauteur ou les deux, chacune de 1 à { $max }.
