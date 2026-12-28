### Status: unreviewed machine translation.
### Pages de connexion, d’inscription et de mot de passe.

auth-email = E-mail
auth-password = Mot de passe
auth-username = Nom d’utilisateur
auth-code = Code
auth-continue = Continuer
auth-cancel-start-over = Annuler et recommencer
auth-back-to-login = Retour à la connexion
auth-send-link = Envoyer le lien

## Log in.
auth-login-title = Se connecter
auth-login-identifier = Nom d’utilisateur ou e-mail
auth-create-account = Créer un compte

## Forgot your password.
auth-forgot-title = Mot de passe oublié ?
auth-forgot-description = Saisissez l’adresse e-mail de votre compte et nous vous enverrons un lien pour choisir un nouveau mot de passe.

## Sign up.
auth-register-description = Nous enverrons un lien pour confirmer votre adresse ; vous y choisirez votre nom d’utilisateur et votre mot de passe.
auth-updates = Envoyez-moi les mises à jour du produit et les mises à jour de sécurité

## The page a mailed link leads to.
auth-reset-title = Choisir un nouveau mot de passe
auth-reset-submit = Changer le mot de passe
auth-verify-title = Choisissez votre nom d’utilisateur et votre mot de passe
auth-verify-submit = Confirmer et définir le mot de passe
auth-new-password = Nouveau mot de passe
auth-repeat-password = Répétez le mot de passe
auth-link-unusable-title = Ce lien ne peut pas être utilisé
auth-link-unusable = Le lien est invalide ou a expiré.
auth-link-new = En demander un nouveau
# Must be the same as auth-token-invalid of the server's messages: the page knows it by this.
auth-link-invalid = est invalide ou a expiré
auth-link-not-now-title = Pas maintenant
auth-link-not-now = Ce lien { $reason }.

## A one-time sign-in link from the site's operator.
auth-address-title = Votre adresse e-mail
auth-address-confirmed = confirmée
auth-address-unconfirmed = non confirmée
auth-address-waiting-title = En attente de l’ouverture du lien
auth-address-waiting = Il nous a été demandé de confirmer { $address }. Ouvrez le lien de notre message envoyé à cette adresse en restant connecté ici. Si aucun message n’arrive, vérifiez l’adresse et refaites la demande.
auth-address-waiting-until = Le lien fonctionne jusqu’au
auth-address-confirm-heading = Confirmer cette adresse
auth-address-confirm-description = Nous enverrons un lien à { $address }. Tant que l’adresse n’est pas confirmée, nous ne pouvons pas y envoyer de lien pour choisir un nouveau mot de passe.
auth-address-confirm-submit = M’envoyer le lien
auth-address-change-heading = Changer d’adresse
auth-address-change-description = Nous enverrons un lien à la nouvelle adresse. L’adresse actuelle reste en usage jusqu’à l’ouverture de ce lien. Vous serez alors déconnecté partout ailleurs et vos jetons d’API prendront fin.
auth-address-new = Nouvelle adresse e-mail
auth-address-password-description = Confirmez que c’est vous.
auth-address-updates-heading = E-mails de mise à jour
auth-address-updates-since = Vous les avez demandés le
auth-address-updates-unconfirmed = Confirmez d’abord votre adresse.
auth-address-updates-submit = Enregistrer
auth-address-link-title = Confirmer votre adresse e-mail
auth-address-link-description = Confirmez que vous pouvez lire les messages envoyés à cette adresse, et utilisez-la pour votre compte.
auth-address-link-submit = Confirmer l’adresse
auth-address-link-other-account = Il ne fonctionne qu’une fois, et seulement pour le compte qui l’a demandé.
auth-address-sign-in-title = Connectez-vous d’abord
auth-address-sign-in = Connectez-vous au compte pour lequel vous voulez utiliser cette adresse, puis ouvrez de nouveau le lien du message.

auth-signin-link-title = Se connecter avec un lien
auth-signin-link-description = Ce lien vous connecte une seule fois, sans votre mot de passe.
auth-signin-link-submit = Se connecter
auth-signin-link-password = Connectez-vous avec votre mot de passe.

## The second step of signing in.
auth-twostep-title = Connexion en deux étapes
auth-twostep-description = Votre mot de passe était correct. Encore une étape pour vous connecter.
auth-twostep-code-description = Le code à six chiffres de votre application d’authentification, ou l’un de vos codes de récupération.
auth-twostep-codes-title = La connexion en deux étapes est activée
auth-twostep-codes-description = Vous êtes connecté.

## Setting up the second step at sign-in.
auth-setup-title = Configurer la connexion en deux étapes
auth-setup-required = Ce site exige la connexion en deux étapes pour votre compte. Configurez une application d’authentification pour terminer la connexion.
auth-setup-proof = Confirmez que c’est vous
auth-setup-enrolment-code = Code d’inscription
auth-setup-mailed = Nous avons envoyé un code à votre adresse e-mail. Il ne fonctionne qu’une fois, pendant 15 minutes.
auth-setup-ask-admin = Demandez un code d’inscription à un administrateur de ce site. Il ne fonctionne qu’une fois.
auth-setup-submit = Activer et se connecter

## Setting up an authenticator (also on the security page).
auth-enrol-label = Configurer une application d’authentification
auth-enrol-pending-title = Une nouvelle application d’authentification est en cours de configuration
auth-enrol-pending = Sa clé a été affichée une fois, au début de la configuration. Si vous l’avez ajoutée à votre application, saisissez le code qu’elle affiche maintenant. Sinon, recommencez.
auth-enrol-scan = Ouvrez une application d’authentification sur votre téléphone ou votre ordinateur et ajoutez un compte en scannant ce code.
auth-enrol-manual = Impossible de le scanner ? Saisissez cette clé à la main pour { $issuer } ({ $account }) :
auth-enrol-key = Clé de configuration
auth-enrol-once = La clé n’est affichée qu’une seule fois.
auth-enrol-confirm = Confirmer l’application d’authentification
auth-enrol-code-description = Saisissez le code à six chiffres que l’application affiche maintenant.
auth-enrol-password = Votre mot de passe actuel
auth-enrol-password-description = Confirmez que c’est vous avant d’activer la nouvelle application d’authentification.

## The password of a page a plugin closed.
auth-pass-title = Cette page a un mot de passe
auth-pass-description = Saisissez le mot de passe reçu pour continuer.
auth-pass-password = Mot de passe de la page
auth-pass-continue = Continuer
