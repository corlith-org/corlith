### `corlith setup` : les étapes qui créent un nouveau site. Ce qui ne va pas dans une réponse vient
### du serveur (`server/first-run.ftl`).

setup-title = Installer votre site
setup-steps = Étapes
setup-step = Étape { $number } sur { $count }
setup-continue = Continuer
setup-finish = Installer le site
setup-working = Le site est en cours d’installation. Cela peut prendre une minute.
setup-working-elsewhere = Cette page continue d’elle-même.
setup-problem = Le site n’a pas encore pu être installé
setup-problem-change = Modifier cette réponse
setup-exposed-title = Cette connexion n’est pas chiffrée
setup-exposed = Quiconque se trouve entre vous et le serveur peut lire ce que vous tapez ici, mots de passe compris. Utilisez si possible https ou un tunnel SSH.
setup-take-over = Continuer dans un autre navigateur
setup-take-over-description = Celui-ci n’a plus accès dès que l’autre a donné le code.
setup-take-over-title = Un autre navigateur peut continuer
setup-take-over-ready = Un nouveau code figure dans la sortie de la commande `corlith setup` sur le serveur, et là-bas dans le fichier .setup-code du dossier des extensions. Ouvrez cette adresse dans l’autre navigateur et donnez-le. Il est valable 15 minutes.
setup-host = Serveur
setup-port = Port
setup-port-description = Laissez ce champ vide pour le port habituel.
setup-username = Identifiant
setup-password = Mot de passe
setup-password-kept = Un mot de passe a déjà été indiqué. Laissez ce champ vide pour le garder.

setup-language = Langue
setup-language-label = Dans quelle langue est le site ?

setup-database = Base de données
setup-database-kind = Où sont conservées les données du site ?
setup-database-sqlite = Un seul fichier sur ce serveur, sans rien d’autre à installer. Convient à la plupart des sites.
setup-database-path = Fichier
setup-database-path-description = Sur le serveur, à partir du dossier où il s’exécute. Il est créé s’il n’existe pas.
setup-database-name = Nom de la base de données
setup-database-name-description = Une base de données vide qui existe déjà.

setup-site = Site
setup-site-name = Nom du site
setup-site-address = Adresse
setup-site-address-description = Ce que tapent les visiteurs, par exemple https://example.com.
setup-site-insecure = Utiliser le site sans chiffrement
setup-site-insecure-description = En http, les mots de passe peuvent être lus en chemin. Inutile pour une adresse propre à cette machine.
setup-site-zone = Fuseau horaire
setup-site-zone-description = Les heures sont affichées et les contenus publiés selon cette horloge.
setup-site-reached = Comment les visiteurs atteignent-ils le serveur ?
setup-site-direct = Directement
setup-site-proxy = Par un proxy
setup-site-proxy-description = Un serveur web ou un répartiteur de charge placé devant celui-ci, qui fournit souvent https.
setup-site-proxy-address = Adresse du proxy
setup-site-proxy-address-description = Telle que ce serveur la voit. Seule cette adresse est crue quand elle dit qui est un visiteur.

setup-mail = Courrier
setup-mail-how = Comment le site envoie-t-il du courrier ?
setup-mail-later = Décider plus tard
setup-mail-later-description = D’ici là, personne ne peut s’inscrire ni demander un nouveau mot de passe par courrier.
setup-mail-smtp = Par un serveur de courrier (SMTP)
setup-mail-tls = Chiffrement
setup-mail-start-tls = STARTTLS (port 587 en général)
setup-mail-implicit = TLS dès le début (port 465 en général)
setup-mail-from = Expéditeur
setup-mail-from-description = L’adresse d’où viennent les messages.

setup-start = Point de départ
setup-start-label = Que contient le site au début ?
setup-start-empty = Rien
setup-start-empty-description = Vous commencez avec un type article et un type page, sans aucun élément.
setup-start-example = Un petit exemple
setup-start-example-description = Quelques articles et pages inventés, pour découvrir. Vous pourrez les supprimer.

setup-administrator = Administrateur
setup-administrator-email = Adresse électronique
setup-administrator-password-description = Mieux vaut long que compliqué : quelques mots sans rapport entre eux conviennent bien.
setup-administrator-show = Afficher le mot de passe
setup-administrator-two-step = Vous serez ensuite connecté, et la connexion en deux étapes vous sera proposée.
