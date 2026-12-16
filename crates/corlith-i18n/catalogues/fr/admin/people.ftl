### Status: unreviewed machine translation.
### Personnes, rôles et permissions.

admin-people-title = Personnes
admin-people-add = Ajouter un utilisateur
admin-people-roles = Rôles
admin-people-permissions = Permissions
admin-people-search = Rechercher des personnes
admin-people-username-or-email = Nom d’utilisateur ou adresse e-mail
admin-people-reset = Réinitialiser
admin-people-users = Utilisateurs
admin-people-empty = Aucun utilisateur pour l’instant.
admin-people-no-match = Aucun utilisateur ne correspond à cette recherche.
admin-people-username = Nom d’utilisateur
admin-people-email = Adresse e-mail
admin-people-status-active = Actif
admin-people-status-pending = En attente
admin-people-status-blocked = Bloqué
admin-people-pending-note = en attente de la confirmation de l’adresse
admin-people-last-login = Dernière connexion
admin-people-never = Jamais
admin-people-resend = Renvoyer le lien
admin-people-resend-label = Envoyer à { $email } un nouveau lien de vérification
admin-people-delete-label = Supprimer { $username }
admin-people-delete-title = Supprimer le compte « { $username } » ?
admin-people-delete-message = Le compte est supprimé définitivement. Les contenus qu’il a créés sont conservés.

## Le formulaire d’utilisateur.
admin-people-edit-title = Modifier { $username }
admin-people-new-password = Nouveau mot de passe
admin-people-password = Mot de passe
admin-people-keep-password = Laissez vide pour conserver le mot de passe actuel.
admin-people-two-step-heading = Connexion en deux étapes
admin-people-two-step-label = Connexion en deux étapes :
admin-people-on = activée
admin-people-off = désactivée
admin-people-reset-two-step = Réinitialiser la connexion en deux étapes
admin-people-reset-two-step-title = Réinitialiser la connexion en deux étapes de { $username } ?
admin-people-reset-two-step-message = Cela supprime l’authentificateur et les codes de récupération, et déconnecte { $username } partout. Saisissez votre propre mot de passe pour confirmer.

## La matrice des permissions.
admin-people-permissions-description = Les rôles d’administrateur ont toutes les permissions. Les permissions restreintes donnent un contrôle important sur le site ; ne les accordez qu’à des rôles de confiance.
admin-people-permissions-by-role = Permissions par rôle
admin-people-permission = Permission
admin-people-restricted = Restreinte
admin-people-permission-declared = Déclarée comme « { $title } »
admin-people-grant-label = { $role } : { $permission }
admin-people-save-permissions = Enregistrer les permissions
admin-people-restricted-title = Accorder des permissions restreintes à tous les utilisateurs connectés ?
admin-people-restricted-confirm = Accorder à tous les utilisateurs connectés
admin-people-restricted-message = Tous les comptes de ce site, y compris ceux créés plus tard, pourront : { $list }. Accordez plutôt les permissions restreintes à un rôle dédié, sauf si vous êtes sûr.

## Rôles.
admin-people-role-add = Ajouter un rôle
admin-people-role-edit = Modifier le rôle { $label }
admin-people-role-label = Libellé
admin-people-machine-name = Nom technique
admin-people-machine-name-fixed = Le nom technique ne peut pas être modifié.
admin-people-machine-name-hint = Lettres minuscules, chiffres et tirets bas.
admin-people-weight = Poids
admin-people-weight-hint = Les poids les plus faibles sont listés en premier.
admin-people-admin-role = Rôle d’administrateur
admin-people-admin-locked = Les rôles intégrés conservent leur réglage d’administrateur.
admin-people-admin-hint = Détient toutes les permissions, y compris les permissions restreintes.
admin-people-admin-only = Seuls les administrateurs peuvent modifier ceci.
admin-people-require-two-step = Exiger la connexion en deux étapes
admin-people-require-two-step-hint = Les membres doivent se connecter avec une application d’authentification en plus de leur mot de passe ; ceux qui n’en ont pas la configurent à leur prochaine connexion.
admin-people-role-save = Enregistrer le rôle
admin-people-roles-description = Les rôles regroupent des permissions. Attribuez-les aux personnes ; accordez-leur des permissions sur la page des permissions. Les rôles intégrés ne peuvent pas être supprimés.
admin-people-roles-empty = Aucun rôle.
admin-people-role = Rôle
admin-people-kind = Nature
admin-people-administrator = Administrateur
admin-people-built-in = Intégré
admin-people-not-required = Non exigée
admin-people-role-delete-label = Supprimer le rôle { $label }
admin-people-role-delete-title = Supprimer le rôle « { $label } » ?
admin-people-role-delete-message = Les personnes perdent le rôle et les permissions qu’il leur donnait. Cette action est irréversible.

# Cartes de compte
admin-people-card-link = Carte de compte
admin-cards-title = Carte de compte de { $username }
admin-cards-own-title = Votre carte de compte
admin-cards-description = Ce que le compte dit de lui-même. Les informations de connexion (nom d’utilisateur, adresse, mot de passe, rôles) n’en font jamais partie.
admin-cards-account-link = Compte
admin-cards-public-link = Page publique
admin-cards-private-title = Les cartes sont privées sur ce site
admin-cards-private-body = Tant que le site ne rend pas les cartes publiques, une carte n’est vue que par le compte, les administrateurs des personnes et ceux qui peuvent voir la liste des personnes (son nom affiché et les champs qui leur sont destinés).
admin-cards-display-name = Nom affiché
admin-cards-display-name-help = Affiché partout où la carte l’est : sur sa page et dans les signatures quand le site les utilise.
admin-cards-show-publicly = Montrer cette carte publiquement
admin-cards-show-publicly-help = Sa page et les champs marqués publics sont montrés à tous.
admin-cards-seen-by = Vu par : { $audience }
admin-cards-audience-own = le compte et les administrateurs des personnes
admin-cards-audience-administrators = aussi quiconque peut voir la liste des personnes
admin-cards-audience-public = quiconque peut voir la carte
admin-cards-settings-title = Cartes de compte
admin-cards-settings-description = Rien d’un compte n’est public tant que vous ne le choisissez pas ici et que le compte ne montre pas sa carte. Ce que vous élargissez ici n’est montré sur une carte qu’une fois que son compte l’enregistre de nouveau.
admin-cards-pages = Pages de carte publiques
admin-cards-pages-help = Les comptes dont la carte a une page publique. La carte d’un compte bloqué ou non confirmé n’est jamais publique.
admin-cards-pages-hidden = Aucune (par défaut)
admin-cards-pages-authors = Comptes ayant du contenu publié qui montrent la leur
admin-cards-pages-chosen = Comptes qui activent la leur
admin-cards-bylines = Nommer les auteurs sur les pages publiques
admin-cards-bylines-help = Les signatures montrent le nom affiché d’une carte publique, avec un lien vers sa page. Les noms d’utilisateur ne sont jamais montrés sur les pages publiques.
admin-cards-audiences = Qui voit chaque champ
admin-cards-audiences-help = Un champ n’est montré qu’à son public et aux publics plus larges. Le nom affiché est montré partout où la carte l’est.
admin-cards-shown-publicly = Montrée publiquement
admin-cards-shown-publicly-help = Seul le compte active sa carte ; vous pouvez la désactiver. Renommer une carte montrée la désactive.
admin-cards-behind-title = Les réglages des cartes ont changé
admin-cards-behind-own = Le site montre désormais davantage des cartes que lors de votre dernier enregistrement. Rien de plus de la vôtre n’est montré tant que vous n’enregistrez pas ce formulaire, ce qui vaut accord sur ce qu’il indique.
admin-cards-behind-other = Ce compte n’a pas accepté les réglages actuels des cartes : ce qu’ils montrent au-delà de son dernier enregistrement reste caché jusqu’à ce qu’il enregistre sa carte.
admin-cards-public-summary = Si cette carte est montrée publiquement, tout le monde peut voir son nom affiché et : { $fields }.
admin-cards-public-summary-name = Si cette carte est montrée publiquement, tout le monde ne peut voir que son nom affiché.
