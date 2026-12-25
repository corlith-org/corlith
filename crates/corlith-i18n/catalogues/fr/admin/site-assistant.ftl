### L’assistant du site : un souhait en langage courant, un plan à lire, modifier et exécuter.

admin-site-assistant-title = Assistant du site
admin-site-assistant-description = Dites avec vos mots ce que vous voulez pour votre site. Vous recevez un plan à lire et à modifier. Rien ne se passe tant que vous ne l’exécutez pas.
admin-site-assistant-off-title = L’assistant du site est désactivé
admin-site-assistant-off-body = Il lui faut un fournisseur de modèle de langage et le réglage ai.site_assistant. La personne qui gère le serveur peut l’activer.
admin-site-assistant-message = Que voulez-vous pour votre site ?
admin-site-assistant-message-more = Que faut-il changer, ou que voulez-vous d’autre ?
admin-site-assistant-message-help = Par exemple : un type de contenu pour des événements avec une date et un lieu, une liste des événements à venir et un lien de menu vers elle. Ce que vous écrivez est envoyé au modèle de langage : n’écrivez ni mot de passe ni rien de privé.
admin-site-assistant-send = Préparer un plan
admin-site-assistant-thinking = Le modèle réfléchit.
admin-site-assistant-reading = Le modèle regarde le site ({ $tool }).
admin-site-assistant-drafted = Le modèle a préparé une étape ({ $tool }).
admin-site-assistant-drafted-refused = Le site a refusé une étape préparée ({ $tool }). Le modèle peut la corriger.
admin-site-assistant-connection = La connexion s’est terminée avant la réponse. Réessayez.
admin-site-assistant-failed-title = Pas de réponse
admin-site-assistant-busy-elsewhere = Le modèle prépare encore une réponse pour vous, peut-être dans une autre fenêtre.
admin-site-assistant-running = Le plan est en cours d’exécution. Étapes faites : { $done } sur { $count }.
admin-site-assistant-stopping = Le plan s’arrête après l’étape en cours. Étapes faites : { $done } sur { $count }.
admin-site-assistant-plan-ready = { $count ->
    [one] Le plan a une étape. Lisez-la ci-dessous.
   *[other] Le plan a { $count } étapes. Lisez-les ci-dessous.
}
admin-site-assistant-no-plan = Il n’y a pas de plan. Lisez la réponse ci-dessus.
admin-site-assistant-said = Conversation
admin-site-assistant-you = Vous
admin-site-assistant-model = Le modèle de langage
admin-site-assistant-model-note = Ce qu’écrit le modèle de langage peut être faux. Fiez-vous aux étapes du plan : c’est le site lui-même qui les décrit.
admin-site-assistant-plan = Plan
admin-site-assistant-plan-body = Voici ce que ferait le site, dans ses propres mots. Les étapes sont exécutées dans cet ordre.
admin-site-assistant-step-values = Valeurs
admin-site-assistant-step-about = L’élément actuel
admin-site-assistant-step-found = Vérifié par le site
admin-site-assistant-step-refused = Pourquoi elle ne peut pas être exécutée
admin-site-assistant-step-result = Résultat
admin-site-assistant-step-failed = Pourquoi elle a échoué
admin-site-assistant-check-ready = Vérifiée
admin-site-assistant-check-again = Vérifiée, puis revérifiée à son tour
admin-site-assistant-check-again-body = Une étape précédente modifie ce sur quoi porte celle-ci. Ce que vous lisez ici a été vérifié avant : le site vérifie l’étape encore une fois quand vient son tour.
admin-site-assistant-check-later = Vérifiée plus tard
admin-site-assistant-check-later-body = Elle a besoin de ce que crée une étape précédente : le site la vérifie quand vient son tour.
admin-site-assistant-check-refused = Impossible à exécuter
admin-site-assistant-progress-running = En cours
admin-site-assistant-progress-done = Faite
admin-site-assistant-progress-failed = Échouée
admin-site-assistant-progress-not-run = Non exécutée
admin-site-assistant-progress-unknown = Inconnu
admin-site-assistant-remove = Retirer
admin-site-assistant-remove-label = Retirer l’étape { $number } : { $step }
admin-site-assistant-refused-title = Le plan ne peut pas être exécuté ainsi
admin-site-assistant-refused-body = Retirez les étapes impossibles à exécuter, ou dites ce qu’il faut changer.
admin-site-assistant-run = Exécuter le plan
admin-site-assistant-run-title = { $count ->
    [one] Exécuter une étape ?
   *[other] Exécuter { $count } étapes ?
}
admin-site-assistant-run-message = Les étapes sont exécutées l’une après l’autre, en votre nom et avec vos permissions. La première qui échoue arrête le plan ; ce qui a été fait avant reste.
admin-site-assistant-stop = Arrêter après cette étape
admin-site-assistant-stop-other = L’arrêter
admin-site-assistant-clear = Recommencer
admin-site-assistant-clear-title = Supprimer cette conversation ?
admin-site-assistant-clear-message = Les messages et le plan sont supprimés. Ce qui a été exécuté reste.
admin-site-assistant-full = Cette conversation a atteint sa longueur maximale. Recommencez pour continuer.
admin-site-assistant-expires = Vous seul voyez cette conversation. Elle sera supprimée :
admin-site-assistant-ended-done = Le plan a été exécuté
admin-site-assistant-ended-done-body = Étapes faites : { $done } sur { $count }. Le journal d’audit les liste, et certaines peuvent y être annulées.
admin-site-assistant-ended-failed = Le plan s’est arrêté à une étape qui a échoué
admin-site-assistant-ended-failed-body = Étapes faites : { $done } sur { $count }. Elles restent faites ; les étapes suivantes n’ont pas été exécutées.
admin-site-assistant-ended-stopped = Vous avez arrêté le plan
admin-site-assistant-ended-stopped-body = Étapes faites : { $done } sur { $count }. Les autres n’ont pas été exécutées.
admin-site-assistant-ended-unknown = Le serveur s’est arrêté pendant l’exécution du plan
admin-site-assistant-ended-unknown-body = Étapes sûrement faites : { $done } sur { $count }. Regardez le site pour savoir si l’étape en cours a été faite. Rien n’est exécuté de nouveau.
admin-site-assistant-withheld-title = Ce que le modèle de langage n’apprend pas
admin-site-assistant-withheld-configuration = Comment votre site est construit : ses types de contenu, menus et listes. Nommez-les vous-même là où c’est utile.
admin-site-assistant-withheld-published = Votre contenu publié.
admin-site-assistant-withheld-unpublished = Les brouillons et le reste du contenu non publié.
