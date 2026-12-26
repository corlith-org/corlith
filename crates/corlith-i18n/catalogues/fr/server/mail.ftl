### Status: unreviewed machine translation.
### Texte du module courriel montré aux personnes et écrit dans les courriels.

### Les courriels de compte que chaque site envoie tant qu’il ne les remplace pas : sujets, et phrases des corps texte et HTML.

mail-greeting = Bonjour,
mail-verify-subject = Confirmez votre adresse e-mail pour { $site_name }
mail-verify-intro = Veuillez confirmer cette adresse e-mail pour terminer votre inscription à { $site_name } (vous y choisissez votre nom d’utilisateur et votre mot de passe) :
mail-verify-link-label = Confirmer mon adresse
mail-verify-outro = Le lien ne fonctionne qu’une fois et expire le { $expires_at }. Si vous ne vous êtes pas inscrit, ignorez ce message ; aucun compte n’est créé sans confirmation.
mail-already-subject = Tentative d’inscription sur { $site_name }
mail-already-intro = Quelqu’un a tenté de s’inscrire à { $site_name } avec cette adresse e-mail, qui a déjà un compte.
mail-already-text-sign-in = Si c’était vous, connectez-vous ici :
mail-already-text-reset = Mot de passe oublié ? Choisissez-en un nouveau ici :
mail-already-html-choice = Si c’était vous, { $sign_in }, ou { $reset }.
mail-already-sign-in-label = connectez-vous
mail-already-reset-label = choisissez un nouveau mot de passe
mail-already-ignore = Si ce n’était pas vous, vous pouvez ignorer ce message.
mail-reset-subject = Réinitialisez votre mot de passe { $site_name }
mail-reset-text-intro = Un nouveau mot de passe a été demandé pour votre compte { $site_name }. Choisissez-en un ici :
mail-reset-html-intro = Un nouveau mot de passe a été demandé pour votre compte { $site_name }.
mail-reset-link-label = Choisir un nouveau mot de passe
mail-reset-outro = Le lien ne fonctionne qu’une fois et expire le { $expires_at }. Si vous n’avez rien demandé, ignorez ce message ; votre mot de passe reste inchangé.
mail-address-subject = L’adresse e-mail de votre compte { $site_name } a été modifiée
mail-address-intro = L’adresse e-mail de votre compte { $site_name } vient d’être modifiée. Les courriels concernant ce compte n’arrivent plus à cette adresse.
mail-address-warning = Si vous ne l’avez pas demandé, prévenez tout de suite les responsables du site : la personne qui a la nouvelle adresse peut réinitialiser votre mot de passe.
mail-confirm-address-subject = Confirmez cette adresse e-mail pour { $site_name }
mail-confirm-address-intro = Cette adresse e-mail a été indiquée pour un compte sur { $site_name }. Pour l’y utiliser, connectez-vous à ce compte et ouvrez ce lien :
mail-confirm-address-link-label = Confirmer cette adresse
mail-confirm-address-outro = Le lien ne fonctionne qu’une fois, seulement pour ce compte, et expire le { $expires_at }. Si vous n’avez rien demandé, ignorez ce message : rien ne change.
mail-address-in-use-subject = Votre adresse e-mail a été indiquée sur { $site_name }
mail-address-in-use-intro = Quelqu’un a demandé à utiliser cette adresse e-mail pour un autre compte sur { $site_name }. Elle appartient déjà à votre compte, et rien n’a été modifié.
mail-address-in-use-ignore = Si c’était vous, connectez-vous au compte qui a cette adresse, ou donnez une autre adresse à l’autre compte. Si ce n’était pas vous, vous pouvez ignorer ce message.
mail-changed-subject = Votre mot de passe { $site_name } a été modifié
mail-changed-intro = Le mot de passe de votre compte { $site_name } vient d’être modifié.
mail-changed-text-warning = Si ce n’était pas vous, réinitialisez votre mot de passe maintenant et vérifiez votre compte :
mail-changed-html-warning = Si ce n’était pas vous, { $reset } et vérifiez votre compte.
mail-changed-reset-label = réinitialisez votre mot de passe maintenant
mail-enrol-subject = Votre code de connexion { $site_name }
mail-enrol-intro = Votre mot de passe vient d’être utilisé pour vous connecter à { $site_name }, et votre compte doit configurer la connexion en deux étapes. Pour confirmer que c’est vous, saisissez ce code sur la page de connexion :
mail-enrol-outro = Il ne fonctionne qu’une fois et expire le { $expires_at }. Si vous ne venez pas de vous connecter, quelqu’un connaît votre mot de passe : ne partagez pas ce code et changez votre mot de passe.
mail-two-step-subject = Connexion en deux étapes sur { $site_name }
mail-two-step-text-warning = Si ce n’était pas vous, quelqu’un connaît peut-être votre mot de passe : réinitialisez-le maintenant et vérifiez votre compte :
mail-two-step-html-warning = Si ce n’était pas vous, quelqu’un connaît peut-être votre mot de passe : { $reset } et vérifiez votre compte.
mail-two-step-reset-label = réinitialisez-le maintenant

### Ce que le site dit à ceux qui s’en occupent.

mail-backup-subject = La sauvegarde planifiée de { $site_name } a échoué
mail-backup-intro = { $site_name } n’a pas pu faire sa sauvegarde planifiée, malgré plusieurs essais.
mail-backup-last = La dernière bonne sauvegarde date du { $last_good }.
mail-backup-never = La planification n’a encore produit aucune bonne sauvegarde.
mail-backup-look = L’administration en donne la raison, tout comme la commande corlith doctor sur le serveur :
mail-backup-link-label = Ouvrir l’administration
mail-requests-subject = Des demandes attendent votre décision sur { $site_name }
mail-requests-intro = Sur { $site_name }, des programmes ont demandé des changements dont une personne décide. Nouvelles demandes que vous pouvez trancher : { $count }.
mail-requests-all = Toutes celles qui attendent :
mail-requests-all-label = Toutes celles qui attendent
mail-requests-sign-in = Connectez-vous, regardez ce que ferait une demande, puis approuvez-la ou refusez-la sur le site. Ouvrir un lien ne déclenche rien.

### Problèmes d’une adresse e-mail.

mail-address-control = l’adresse contient un caractère de contrôle ou de saut de ligne
mail-address-invalid = l’adresse n’est pas une adresse e-mail valide
mail-address-name-control = le nom de l’adresse contient un caractère de contrôle ou de saut de ligne
mail-address-name-deceptive = le nom de l’adresse contient un caractère de mise en forme invisible ou un mot encodé
mail-address-name-long = le nom de l’adresse est trop long
mail-address-empty-or-long = l’adresse est vide ou trop longue

### Problèmes d’un message à envoyer.

mail-recipients-none = au moins un destinataire est requis
mail-recipients-many = au plus { NUMBER($max, useGrouping: "false") } destinataires
mail-recipients-limit = le message a plus de destinataires que la limite globale par minute
mail-subject-length = doit comporter de 1 à { NUMBER($max, useGrouping: "false") } caractères
mail-subject-control = ne doit pas contenir de caractères de contrôle ou de saut de ligne
mail-subject-deceptive = ne doit pas contenir de caractères de mise en forme invisibles ni de mots encodés
mail-body-required = un corps texte ou HTML est requis
mail-body-long = doit faire au plus { NUMBER($max, useGrouping: "false") } octets
mail-body-nul = ne doit pas contenir de caractères NUL
mail-attachments-many = au plus { NUMBER($max, useGrouping: "false") }
mail-attachment-name = un nom de fichier est vide, trop long ou dangereux
mail-attachment-type = un type de contenu est invalide
mail-message-long = le message dépasse { NUMBER($max, useGrouping: "false") } octets
mail-headers-many = au plus { NUMBER($max, useGrouping: "false") }
mail-header-name = les noms d’en-têtes personnalisés doivent être `X-` suivi de lettres, de chiffres ou de `-`
mail-header-value = une valeur d’en-tête est trop longue ou contient un caractère de contrôle ou de saut de ligne
mail-message-id = doit ressembler à { $format }
