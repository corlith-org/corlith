### Status: unreviewed machine translation.
### Les pages du compte connecté : confirmation de l’identité et jetons d’API.

## Confirmer que c’est bien vous.
admin-account-your-password = Votre mot de passe actuel
admin-account-on = Activée
admin-account-off = Désactivée
admin-step-up-title = Confirmez que c’est bien vous
admin-step-up-confirm = Confirmer
admin-step-up-then = { $message } Refaites ensuite la modification.
admin-step-up-goes-on = { $message } Ensuite, ce que vous avez commencé se poursuit tout seul.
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
