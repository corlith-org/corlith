### Status: unreviewed machine translation.
### Problèmes de comptes, de mots de passe, de rôles et de codes de connexion, affichés près du champ.

auth-already-taken = est déjà pris
auth-already-in-use = est déjà utilisé
auth-email-invalid = doit être une adresse e-mail valide
auth-email-not-normalized = doit être écrite sous sa forme simple (sans lettres pleine largeur, ligatures ni caractères similaires)
auth-username-length = doit comporter de { $min } à { $max } caractères
auth-username-characters = ne peut contenir que des lettres, des chiffres, des points, des tirets bas et des tirets
auth-username-reserved = ne peut pas commencer par `{ $prefix }` (réservé aux inscriptions non confirmées)
auth-status-invalid = `{ $value }` n’est pas un statut
auth-password-too-short = doit comporter au moins { $min } caractères
auth-password-too-long = doit comporter au plus { NUMBER($max, useGrouping: "false") } caractères
auth-password-same-username = ne doit pas être identique à votre nom d’utilisateur
auth-password-same-email = ne doit pas être identique à votre adresse e-mail
auth-roles-implicit = `{ $role }` est attribué implicitement
auth-roles-missing = `{ $role }` n’existe pas
auth-role-name-invalid = doit commencer par une lettre minuscule et ne contenir que des lettres minuscules, des chiffres et des tirets bas
auth-role-label-length = doit comporter de 1 à { $max } caractères
auth-role-builtin-admin = ne peut pas être modifié sur un rôle intégré
auth-role-unknown-permission = `{ $permission }` n’est pas une permission déclarée
auth-role-admin-implicit = les rôles d’administrateur détiennent implicitement toutes les permissions
auth-two-step-anonymous = les visiteurs non connectés ne peuvent pas se voir demander la connexion en deux étapes

### Liens et codes de connexion.

auth-token-invalid = est invalide ou a expiré
auth-sign-in-link-inactive = Seul un compte actif dont l’adresse est confirmée peut recevoir un lien de connexion.
auth-sign-in-link-two-step = Ce compte utilise la connexion en deux étapes, ou le doit. Un lien de connexion saute la seconde étape : créez-le pour une récupération (`--recovery`), ce que le journal d’audit enregistre.
auth-token-busy = est utilisé par une autre requête ; réessayez dans un instant
auth-token-throttled = a été essayé trop de fois ; patientez un moment et réessayez
auth-code-invalid = Ce code n’est pas valide.
auth-code-locked = Trop de codes erronés ont été saisis pour ce compte aujourd’hui. Connectez-vous avec l’un de vos codes de récupération, ou réessayez demain.
auth-code-no-setup = Recommencez : aucun nouvel authentificateur n’est en cours de configuration dans ce navigateur.

### Permissions déclarées par ce module.

auth-permission-user-administer = Administrer les utilisateurs
auth-permission-user-administer-description = Créer, modifier, bloquer et supprimer des comptes, définir leurs mots de passe et adresses, et attribuer des rôles — limité aux comptes et rôles dont le titulaire détient les permissions et qui ne portent aucune permission restreinte.
auth-permission-user-view = Voir les comptes utilisateurs
auth-permission-role-administer = Administrer les rôles et les permissions
auth-permission-role-administer-description = Créer, modifier et supprimer des rôles et changer les permissions de chaque rôle — limité aux permissions que le titulaire détient et qui ne sont pas restreintes.
auth-permission-admin-access = Utiliser l’interface d’administration
auth-permission-two-step-reset = Réinitialiser la connexion en deux étapes d’un autre compte
auth-permission-two-step-reset-description = Supprimer l’authentificateur et les codes de récupération d’un autre compte, pour qu’il puisse se connecter avec son seul mot de passe (et configurer un nouvel authentificateur) — limité aux comptes dont le titulaire pourrait attribuer les rôles.
