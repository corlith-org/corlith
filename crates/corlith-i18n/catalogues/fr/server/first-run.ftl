# Installation d’un nouveau site (`corlith setup`).
first-run-title = Installer votre site
first-run-code-intro = Ce site n’est pas encore installé. Seule la personne qui gère le serveur peut le faire : il faut donc d’abord un code.
first-run-code-label = Code d’installation
first-run-code-help = Il figure dans la sortie de la commande `corlith setup` sur le serveur, et là-bas dans le fichier { $file } du dossier des extensions.
first-run-code-held =
    Un autre navigateur installe ce site. Pour continuer dans celui-ci, choisissez là-bas « Continuer dans un autre navigateur ». Ou rechargez cette page quand cet autre navigateur n’a rien fait pendant { $minutes } minutes. Un nouveau code figure alors dans la sortie de la commande `corlith setup` sur le serveur, et là-bas dans le fichier { $file } du dossier des extensions.
first-run-code-submit = Continuer
first-run-code-wrong = Ce n’est pas le bon code. Regardez de nouveau la sortie du serveur ; chaque code ne sert qu’une fois.
first-run-code-new = Trop de codes erronés ont été envoyés. Le serveur en a écrit un nouveau.
first-run-code-wait =
    { $minutes ->
        [one] Trop de codes erronés ont été envoyés depuis votre adresse. Réessayez dans { $minutes } minute.
       *[other] Trop de codes erronés ont été envoyés depuis votre adresse. Réessayez dans { $minutes } minutes.
    }
first-run-language = Langue
first-run-required = Remplissez ce champ.
first-run-unfit = C’est trop long, ou contient des caractères invisibles.
first-run-choose = Choisissez l’une des réponses.
first-run-host = Indiquez seulement le nom ou le numéro du serveur, sans http:// ni chemin.
first-run-port = Un port est un nombre de 1 à 65535.
first-run-path = Indiquez le chemin d’un fichier, sans ?, # ni %.
first-run-path-unwritable = Le serveur ne peut pas écrire dans ce dossier. Choisissez-en un autre, ou donnez-en le droit au compte du serveur.
first-run-time-zone = Ce n’est pas un fuseau horaire. Exemple : Europe/Paris.
first-run-proxy = Indiquez l’adresse qu’a le proxy pour ce serveur, par exemple 172.18.0.2 ou 10.0.0.0/24.
first-run-address = Indiquez l’adresse entière, avec http:// ou https:// et sans chemin, par exemple https://example.com.
first-run-insecure = En http simple, les mots de passe peuvent être lus en chemin. Indiquez une adresse https, ou confirmez que vous l’acceptez.
first-run-mail-login = L’identifiant et le mot de passe vont ensemble : indiquez les deux ou aucun.
first-run-database-used = Cette base de données est déjà utilisée : elle contient des comptes, des contenus ou un historique. L’installation n’y change rien. Choisissez-en une vide.
first-run-database-foreign = Cette base de données contient des tables d’autre chose. Choisissez-en une vide.
first-run-database-login = Le serveur de base de données refuse cet identifiant et ce mot de passe.
first-run-database-rights = Cet utilisateur n’a pas le droit d’utiliser cette base de données. Donnez-lui d’abord tous les droits sur elle.
first-run-database-name = Le serveur n’a pas de base de données de ce nom. Créez-la d’abord.
first-run-database-host = Il n’y a pas de serveur de ce nom.
first-run-database-silent = Aucun serveur de base de données n’a répondu à temps. Vérifiez le nom et le port, et que le serveur accepte les connexions depuis cette machine.
first-run-database-file = Ce fichier ne peut pas être ouvert comme base de données SQLite.
first-run-database-failed = La base de données est inutilisable. Le journal du serveur dit pourquoi.
first-run-unwritable = Le serveur ne peut pas écrire dans le dossier { $folder }. Donnez-en le droit à son compte, ou faites de la place sur le disque, puis réessayez.
first-run-settings-there = Le fichier de réglages { $file } existe déjà, et l’installation n’écrase jamais un fichier qu’elle n’a pas créé. Déplacez-le, puis réessayez.
first-run-tables-failed = Les tables du site n’ont pas pu être créées. Ce qui est fait reste, et rien n’est terminé : réessayez, ou choisissez une autre base de données. Le journal du serveur dit pourquoi.
first-run-failed = Le site n’a pas pu être installé. Rien n’est terminé : réessayez. Le journal du serveur dit pourquoi.
first-run-not-started = Le site est installé, mais il n’a pas pu démarrer. Le journal du serveur dit pourquoi. Démarrez-le avec `corlith serve` et connectez-vous.
first-run-busy = Le site est en cours d’installation.
