### Status: unreviewed machine translation.
### Les pages du compte connecté : sécurité de connexion et jetons d’API.

admin-account-your-password = Votre mot de passe actuel

## Sécurité de connexion.
admin-account-security-title = Sécurité de connexion
admin-account-security-description = La connexion en deux étapes demande un code d’une application d’authentification en plus de votre mot de passe.
admin-account-two-step = Connexion en deux étapes
admin-account-status = État :
admin-account-on = Activée
admin-account-off = Désactivée
admin-account-set-up = Authentificateur configuré
admin-account-codes-left = . Codes de récupération restants : { NUMBER($count, useGrouping: "false") }.
admin-account-required-title = Exigée par votre rôle
admin-account-required-message = L’un de vos rôles exige la connexion en deux étapes, vous ne pouvez donc pas vous en passer : vous pouvez remplacer votre authentificateur, pas le retirer.
admin-account-replace-heading = Remplacer l’authentificateur
admin-account-setup-heading = Configurer un authentificateur
admin-account-begin-description = Confirmez que c’est bien vous avant la création d’un nouvel authentificateur. Celui que vous avez reste en vigueur jusqu’à la confirmation du nouveau.
admin-account-replace = Remplacer l’authentificateur
admin-account-setup = Configurer l’authentificateur
admin-account-turn-on = Activer
admin-account-cancel-setup = Annuler la configuration
admin-account-codes-heading = Créer de nouveaux codes de récupération
admin-account-codes-description = Les codes actuels cessent de fonctionner.
admin-account-codes-submit = Créer de nouveaux codes
admin-account-codes-confirm-title = Créer de nouveaux codes de récupération ?
admin-account-codes-confirm-message = Les codes de récupération actuels cessent de fonctionner immédiatement.
admin-account-remove-heading = Retirer l’authentificateur
admin-account-remove-description = La connexion revient au mot de passe seul.
admin-account-remove = Retirer l’authentificateur
admin-account-remove-confirm-title = Retirer l’authentificateur ?
admin-account-remove-confirm-message = La connexion n’exigera plus que votre mot de passe, et vos codes de récupération cesseront de fonctionner.
admin-step-up-title = Confirmez que c’est bien vous
admin-step-up-confirm = Confirmer
admin-step-up-then = { $message } Refaites ensuite la modification.
admin-step-up-code = Code de votre application d’authentification
admin-step-up-code-description = Seulement si vous utilisez la connexion en deux étapes : un code actuel, ou l’un de vos codes de récupération.

## Jetons d’API.
admin-account-state-active = actif
admin-account-state-expired = expiré
admin-account-state-revoked = révoqué
admin-account-make-token = Créer un jeton
admin-account-name = Nom
admin-account-name-description = À quoi sert le jeton, par exemple le programme qui l’utilise.
admin-account-days = Expire après (jours)
admin-account-days-description = Tout jeton expire : de 1 à { NUMBER($max, useGrouping: "false") } jours ({ NUMBER($default, useGrouping: "false") } si le champ est vide).
admin-account-scope-legend = Ce que le jeton peut faire
admin-account-scope-some = Seulement certaines de mes permissions
admin-account-scope-description = Sans cette option, le jeton peut faire tout ce que votre compte peut faire. Dans tous les cas, il ne fait jamais plus que ce que votre compte peut faire au moment voulu.
admin-account-scope-list = Permissions du jeton
admin-account-password-description = Un jeton agit en votre nom : confirmez que c’est bien vous.
admin-account-make = Créer le jeton
admin-account-made-title = Jeton « { $name } » créé
admin-account-made-message = Copiez-le maintenant : il n’est affiché qu’une seule fois. Quiconque le possède peut agir en votre nom jusqu’à son expiration ou jusqu’à ce que vous le révoquiez.
admin-account-new-token = Le nouveau jeton
admin-account-copied = Copié
admin-account-copy = Copier
admin-account-tokens-title = Jetons d’API
admin-account-tokens-description = Les jetons permettent à des programmes d’utiliser l’API web en votre nom. Chacun n’est affiché qu’une fois, à sa création.
admin-account-api-off-title = L’API web est désactivée
admin-account-api-off-before = Ce site ne répond pas à l’API pour le moment (
admin-account-api-off-after = ) ; les jetons créés ici fonctionneront dès qu’elle sera activée.
admin-account-cannot-create = Votre compte ne peut pas créer de jetons d’API.
admin-account-your-tokens = Vos jetons
admin-account-no-tokens = Vous n’avez aucun jeton.
admin-account-token = Jeton
admin-account-may-do = Peut faire
admin-account-everything = Tout ce que vous pouvez faire
admin-account-state = État
admin-account-expires = Expire
admin-account-last-used = Dernière utilisation
admin-account-never = Jamais
admin-account-revoke = Révoquer
admin-account-revoke-label = Révoquer le jeton { $name }
admin-account-revoke-title = Révoquer le jeton « { $name } » ?
admin-account-revoke-message = Les programmes qui l’utilisent cessent de fonctionner immédiatement. Cette action est irréversible.
