### Status: unreviewed machine translation.

## Shared

kernel-problem-at = { $key } : { $problem }

## Presentations and entry forms

kernel-display-not-presentation = n’est pas une présentation : { $error }
kernel-display-not-entry-form = n’est pas un formulaire de saisie : { $error }
kernel-named-so = décrit `{ $name }` ; le document doit porter ce nom
kernel-display-form-refused = ce formulaire ne peut pas être proposé pour le moment (une extension l’a refusé)
kernel-display-form-changed = ce formulaire ne peut pas être proposé pour le moment (une extension l’a modifié d’une manière non autorisée)
kernel-display-too-many = un type de contenu en compte au plus { $max }
kernel-display-no-content-type = décrit un type de contenu qui n’existe pas

## Compositions

kernel-composition-author = une composition ne peut être écrite que par un auteur connecté ou par le site lui-même
kernel-composition-piece = L’élément « { $name } » de l’extension « { $plugin } » n’existe pas, ou l’un de ses réglages n’est pas rempli correctement.
kernel-text-no-format = le format de texte `{ $format }` n’existe pas
kernel-text-format-not-allowed = vous ne pouvez pas utiliser le format de texte « { $label } »

## Listings

kernel-listings-permission = Définir des listes
kernel-listings-permission-description = Créer, modifier et supprimer des listes — des requêtes enregistrées sur le contenu, avec leurs propres pages publiques, flux, éléments et lectures de l’API web — y compris par l’import et l’export de configuration (`listing.*`). Une liste ne montre à chaque visiteur que ce qu’il peut voir, mais sa page occupe un chemin du site et ses critères décident de ce qui est publié ensemble ; cette permission est donc restreinte.
kernel-listings-not-a-listing = n’est pas une liste : { $error }
kernel-listings-cover = les listes couvrent { $first } ou { $second }
kernel-listings-write-it-as = écrivez-le `{ $path }`
kernel-listings-reserved-prefix = commence par `{ $prefix }`, que les pages propres au site utilisent
kernel-listings-no-presentation = `{ $subtype }` n’a pas de présentation `{ $presentation }`
kernel-listings-name-used = est utilisé par une autre liste
kernel-listings-changed = La liste a été modifiée depuis sa lecture : relisez-la et faites votre modification sur la liste telle qu’elle est maintenant.
kernel-listings-too-many = un site compte au plus { $max } listes
kernel-listings-types-gone = ses types de contenu n’existent plus
kernel-listings-fields-hidden = elle sélectionne ou trie sur des champs que certains visiteurs ne peuvent pas voir (des gestionnaires d’accès aux champs sont abonnés pour ses types de contenu)

## Files

kernel-media-upload = Téléverser des fichiers
kernel-media-upload-description = Téléverser des fichiers et des images, et supprimer ses propres fichiers que rien n’utilise. Uniquement pour les rôles qu’un administrateur attribue : cette permission ne peut pas être accordée aux visiteurs ni à tous les utilisateurs connectés.
kernel-media-administer = Administrer les fichiers
kernel-media-administer-description = Voir tous les fichiers, y compris les privés, et supprimer tout fichier que rien n’utilise. Uniquement pour les rôles qu’un administrateur attribue.
kernel-media-purge = Effacer des fichiers
kernel-media-purge-description = Effacer du stockage tout fichier et ses déclinaisons, même quand du contenu, une révision ou les réglages du site le nomment, après confirmation par votre mot de passe. Ce qui le nommait ne le montre plus ; les copies gardées ailleurs expirent d’elles-mêmes. Uniquement pour les rôles qu’un administrateur attribue.

## Search

kernel-search-permission = Administrer la recherche
kernel-search-permission-description = Choisir les types de contenu recherchés et les champs dont le texte est indexé, et reconstruire l’index, y compris par l’import et l’export de configuration (`search.settings`). Chaque visiteur ne trouve que ce qu’il peut voir, mais ce qui est indexé détermine les textes qu’une recherche atteint ; cette permission est donc restreinte.
kernel-search-not-settings = n’est pas la configuration de la recherche : { $error }

## Terms

kernel-terms-too-deep = rendrait l’ensemble de termes plus profond que { $max } niveaux
kernel-terms-own-parent = un terme ne peut pas être son propre parent
kernel-terms-own-ancestor = ferait du terme son propre ancêtre
kernel-terms-may-not-rearrange = vous ne pouvez pas réorganiser cet ensemble de termes
kernel-terms-no-hierarchy = cet ensemble de termes n’a pas de hiérarchie
kernel-terms-too-many-arranged = au plus { NUMBER($max, useGrouping: "false") } termes peuvent être organisés à la fois
kernel-terms-unknown-term = désigne un terme qui n’est pas dans cet ensemble de termes
kernel-terms-listed-twice = un terme est listé deux fois
kernel-terms-position-range = une position est hors limites
kernel-terms-title-problem = « { $title } » { $problem }
kernel-terms-may-not-move = vous ne pouvez pas déplacer « { $title } »
kernel-terms-arrangement-failed = l’organisation ne peut pas être enregistrée : { $errors }
kernel-terms-choose-existing = choisissez un terme existant
kernel-terms-no-new-here = de nouveaux termes ne peuvent pas être ajoutés à ce champ
kernel-terms-new-name-problem = le nom du nouveau terme { $problem }
kernel-terms-new-needs-name = un nouveau terme a besoin d’un nom
kernel-terms-too-many-new = au plus { $max } nouveaux termes peuvent être ajoutés à la fois
kernel-terms-may-not-add = vous ne pouvez pas ajouter de termes à cet ensemble de termes

## Text formats

kernel-text-loosen-by-admins = Seuls les administrateurs peuvent permettre à un format de texte de conserver plus de balisage (nouveaux éléments, attributs, schémas d’URL ou hôtes d’images, limites plus larges, ou balisage qui n’est plus échappé).
kernel-text-deleted-in-use = Le format de texte « { $format } » disparaît, et { $items ->
    [one] un élément est encore écrit dans ce format : son texte sera ensuite affiché
   *[other] { $items } éléments sont encore écrits dans ce format : leur texte sera ensuite affiché
} comme du texte brut.
kernel-text-permission-administer = Administrer les formats de texte
kernel-text-permission-administer-description = Modifier ce que chaque format de texte conserve (ses filtres, éléments, attributs, hôtes d’images et limites) et qui peut l’utiliser, y compris par l’import et l’export de configuration (`text.format.*`). Permettre à un format de conserver plus nécessite un administrateur.
kernel-text-permission-use = Utiliser le format de texte « { $label } »
kernel-text-permission-use-description = Écrire du texte mis en forme dans ce format.
kernel-text-permission-use-wide-description = Écrire du texte mis en forme dans ce format, qui conserve plus que le HTML de base (par exemple des images ou des tableaux).
kernel-text-image-hosts = les images provenant de { $hosts } ne sont pas autorisées par ce site (text.image_hosts)
kernel-text-not-a-format = n’est pas un format de texte
kernel-text-may-not-use = vous ne pouvez pas utiliser le format de texte « { $label } »
kernel-text-previews-throttled = Trop d’aperçus en peu de temps ; patientez un instant.
kernel-text-item-problem = élément { $item } : { $problem }
kernel-text-author = le texte mis en forme ne peut être écrit que par un auteur connecté ou par le site lui-même
kernel-text-render-failed = n’a pas pu être rendu par son format de texte
kernel-text-not-a-text-format = n’est pas un format de texte : { $error }
kernel-text-document-name = désigne le format `{ $format }` ; le document doit être `{ $document }`
kernel-text-label-taken = est déjà le nom du format de texte `{ $format }`

## Languages

kernel-language-code-too-long = dépasse { $max } caractères
kernel-language-code-characters = ne peut contenir que des lettres, des chiffres et des tirets
kernel-language-code-no-subtag = ne commence pas par un sous-étiquette de langue (comme `en` ou `pt`)
kernel-language-code-special = ne désigne aucune langue (`und`, `mul`, `mis` et `zxx` ne sont pas autorisés)
kernel-language-code-malformed = n’est pas une étiquette de langue bien formée (langue, puis script, région et variantes)
kernel-language-not-a-site-language = n’est pas l’une des langues du site
kernel-language-is-original = est la langue de l’original
kernel-language-bad-source = n’est pas la langue de l’original ni celle d’une de ses traductions
kernel-language-translation-taken = est déjà prise : ce contenu a déjà une traduction dans cette langue
kernel-language-at-least-one = au moins une langue est nécessaire
kernel-language-too-many = au plus { $max } langues peuvent être configurées
kernel-language-code-twice = est configuré deux fois
kernel-language-code-lower-case = doit être écrit en minuscules
kernel-language-name-length = doit comporter de 1 à { $max } caractères de texte brut
kernel-language-prefix-form = doit comporter de 1 à { $max } lettres minuscules, chiffres et tirets
kernel-language-prefix-used = est utilisé par une autre langue
kernel-language-domain-form = doit être un nom d’hôte en minuscules, sans port
kernel-language-domain-used = est utilisé par une autre langue
kernel-language-one-unprefixed = une seule langue au plus peut ne pas avoir de préfixe d’URL
kernel-language-default-unknown = doit être l’une des langues configurées
kernel-language-default-disabled = la langue du site ne peut pas être désactivée
kernel-language-fallback-unknown = n’est pas une langue configurée
kernel-language-fallback-too-many = au plus { $max } langues
kernel-language-fallback-list = doit lister d’autres langues configurées, chacune une seule fois
kernel-language-translate = Traduire en { $language }
kernel-language-translate-description = Avec la permission de traduction d’un type de contenu : ajouter, modifier et supprimer des traductions en { $language } (`{ $code }`). Les champs partagés ne sont jamais modifiés par une traduction.
kernel-language-still-used = { $language } (`{ $code }`) a encore du contenu rédigé dans cette langue : supprimez ou déplacez ce contenu d’abord, ou désactivez plutôt la langue
kernel-language-prefix-reserved = est le début de l’une des adresses propres du site
kernel-language-unknown-document = n’est pas un document de configuration connu de ce site
kernel-language-not-settings = n’est pas une configuration de langues valide : { $error }
kernel-language-permission-administer = Configurer les langues
kernel-language-permission-administer-description = Ajouter, modifier, activer et désactiver les langues du site, choisir la langue du site et la façon dont la langue des visiteurs est choisie.
kernel-language-permission-override = Remplacer les formulations de l’interface
kernel-language-permission-override-description = Remplacer la formulation de n’importe quel message de l’interface, dans n’importe quelle langue, pour tout le monde. Les avertissements et les confirmations sont aussi des messages.
kernel-language-permission-choose = Choisir la langue de l’administration
kernel-language-permission-choose-description = Choisir la langue de l’interface d’administration pour son propre compte.

## Publishing

kernel-editorial-throttled = Trop de requêtes en peu de temps ; patientez un instant.
kernel-editorial-copy-elsewhere = Une autre fenêtre a enregistré ce brouillon entre-temps. Rien n’a été écrasé. Rechargez cette page pour continuer avec ce brouillon ; ce que vous avez modifié ici depuis n’y figure pas.
kernel-editorial-permission-schedule = Planifier la publication
kernel-editorial-permission-schedule-description = Définir quand les éléments que l’on peut modifier sont publiés ou dépubliés. Le changement est effectué avec les droits propres du compte qui a planifié, à l’échéance : un compte qui les a perdus entre-temps n’obtient rien.
kernel-editorial-permission-administer = Administrer la publication
kernel-editorial-permission-administer-description = Définir le fuseau horaire du site, et la durée maximale d’un lien qui partage un aperçu.
kernel-editorial-bad-time-zone = n’est pas un nom de fuseau horaire (comme `Europe/Berlin`)
kernel-editorial-bad-local-time = n’est pas une date et une heure (AAAA-MM-JJTHH:MM)
kernel-editorial-skipped-local-time = n’existe pas dans le fuseau horaire du site (un changement d’heure la saute)
kernel-editorial-not-settings = n’est pas une configuration de publication valide : { $error }
kernel-editorial-title-form = doit comporter au plus { $max } caractères, sans caractères de contrôle
kernel-editorial-copy-too-large = dépasse { NUMBER($max, useGrouping: "false") } octets
kernel-editorial-not-a-name = n’est pas un nom
kernel-editorial-may-not-schedule = vous ne pouvez pas planifier de publication
kernel-editorial-revision-required = est obligatoire : une planification se fait sur la version que vous avez vue
kernel-editorial-item-changed = l’élément a changé depuis que vous l’avez ouvert ; rechargez-le et planifiez à nouveau
kernel-editorial-must-be-future = doit être dans le futur
kernel-editorial-within-ten-years = doit être dans les dix prochaines années
kernel-editorial-no-stage-move = les étapes de révision de ce type de contenu ne prévoient aucun passage pour cette planification
kernel-editorial-may-not-move = vous ne pouvez pas effectuer le passage que cette planification ferait, depuis l’étape où se trouve l’élément
kernel-editorial-pending-unpublish = Il est toujours planifié d’être dépublié le { $time } ({ $zone }) : cette planification reste en vigueur et le mettra hors ligne ; annulez-la dans la section de planification pour le garder publié.
kernel-editorial-permission-share = Partager des aperçus
kernel-editorial-permission-share-description = Créer des liens qui montrent un élément non publié, que l’on peut modifier, à toute personne qui possède le lien, pendant quelques jours, et les retirer. Un lien prend fin quand la personne qui l’a créé perd cette permission.
kernel-share-may-not = vous ne pouvez pas partager d’aperçus
kernel-share-days = doit être compris entre 1 et { $max } jours
kernel-share-public = tout le monde peut voir la dernière version de cet élément : il n’y a pas d’aperçu à partager
kernel-share-too-many = a déjà { $max } liens ; retirez-en un d’abord

## Addresses, redirects and menus

kernel-paths-permission-aliases = Administrer les alias d’URL
kernel-paths-permission-aliases-description = Modifier et supprimer l’alias de n’importe quelle page, régénérer les alias, modifier les modèles d’alias et de titre de page des types de contenu, le plan du site et robots.txt, y compris par l’import et l’export de configuration (`paths.*`).
kernel-paths-permission-redirects = Administrer les redirections
kernel-paths-permission-redirects-description = Créer, modifier et supprimer des redirections de chemins de ce site vers d’autres chemins de ce site, et supprimer les redirections automatiques inutilisées.
kernel-paths-permission-external = Rediriger les visiteurs vers d’autres sites
kernel-paths-permission-external-description = Créer des redirections dont la cible est un autre site : les visiteurs qui suivent un lien de ce site se retrouvent ailleurs, ce sur quoi s’appuie l’hameçonnage. Nécessite aussi l’administration des redirections.
kernel-paths-permission-menus = Administrer les menus
kernel-paths-permission-menus-description = Créer, modifier et supprimer des menus et leurs liens (aussi depuis le formulaire de contenu), y compris par l’import et l’export de configuration (`menu.*`).
kernel-paths-not-settings = n’est pas une configuration de chemins valide : { $error }
kernel-paths-other-type = désigne un autre type de contenu que son document
kernel-paths-not-routed = désigne un type d’entité sans pages publiques (seuls ceux-ci ont des modèles)
kernel-paths-not-patterns = n’est pas un ensemble de modèles valide : { $error }
kernel-paths-other-menu = désigne un autre menu que son document
kernel-paths-not-a-menu-document = n’est pas un menu : { $error }
kernel-paths-source-form = doit être un chemin de ce site commençant par un seul / (sans espaces, caractères de contrôle, barres obliques inverses, points d’interrogation, dièses ni parties . et ..) ; seul le numéro d’une entrée d’un autre site peut le suivre, comme ?p=12
kernel-paths-source-front-page = ne peut pas être la page d’accueil
kernel-paths-status = doit être 301, 302, 307 ou 308
kernel-paths-unused-days = doit être compris entre 1 et 3650
kernel-paths-menu-name-form = doit être composé de lettres minuscules, de chiffres et de tirets bas, et commencer par une lettre
kernel-paths-menu-exists = est déjà un menu
kernel-paths-too-many-menus = un site compte au plus { $max } menus
kernel-paths-built-in-menus = Les menus principal et de pied de page ne peuvent pas être supprimés.
kernel-paths-not-a-menu = n’est pas un menu
kernel-paths-parent-not-in-menu = le lien parent n’est pas dans ce menu
kernel-paths-menu-depth = les menus ont au plus { $max } niveaux de profondeur
kernel-paths-menu-not-valid = n’est pas valide
kernel-paths-link-not-shown = ne mène à rien de ce genre que vous puissiez voir
kernel-paths-menus-need-permission = Modifier les menus nécessite la permission `menus.administer`.
kernel-paths-not-a-content-type = n’est pas un type de contenu ni un ensemble de termes
kernel-paths-held-with-review = est public : sur un élément en révision, il ne change qu’avec un passage qui publie l’élément, dans le même enregistrement

## Review stages

kernel-stages-needs-a-move = l’état de publication de cet élément suit son étape de révision : publiez-le ou dépubliez-le par un passage
kernel-stages-live-needs-review = la version publiée de cet élément ne change que par la révision : enregistrez la modification comme nouvelle version et faites-la passer
kernel-stages-no-set-for-pending = cet élément a une version en attente de révision, mais son type de contenu ne fait partie d’aucun ensemble d’étapes : ajoutez d’abord à nouveau le type de contenu à un ensemble d’étapes
kernel-stages-too-long = dépasse { $max } caractères
kernel-stages-control-characters = ne peut pas contenir de caractères de contrôle
kernel-stages-count = nécessite de 2 à { $max } étapes
kernel-stages-name-used = est utilisé par une autre étape
kernel-stages-needs-live = nécessite une étape publiée (où les éléments sont publiés)
kernel-stages-needs-not-live = nécessite une étape non publiée
kernel-stages-not-a-stage = n’est pas l’une des étapes
kernel-stages-start-live = ne peut pas être une étape publiée
kernel-stages-too-many-moves = au plus { $max } passages
kernel-stages-move-name-used = est utilisé par un autre passage
kernel-stages-names-no-stage = ne désigne aucune étape
kernel-stages-from-unknown = `{ $stage }` n’est pas l’une des étapes
kernel-stages-from-twice = désigne `{ $stage }` deux fois
kernel-stages-stay-live-only = un passage ne peut rester dans son étape que si cette étape est publiée
kernel-stages-not-a-move = n’est pas l’un des passages
kernel-stages-into-live = doit être un passage vers une étape publiée
kernel-stages-into-not-live = doit être un passage vers une étape non publiée
kernel-stages-too-many-subtypes = au plus { $max } types de contenu
kernel-stages-subtype-twice = désigne `{ $subtype }` deux fois
kernel-stages-not-a-set = n’est pas un jeu d’étapes : { $error }
kernel-stages-permission = Définir les étapes de révision
kernel-stages-permission-description = Créer, modifier et supprimer des jeux d’étapes — les étapes de révision des types de contenu, les passages entre elles et les types de contenu qui les utilisent — y compris par l’import et l’export de configuration (`stage_set.*`). Un jeu d’étapes décide quels passages publient et dépublient du contenu ; cette permission est donc restreinte.
kernel-stages-move-permission = { $set } : { $step }
kernel-stages-move-permission-description = Faire passer à « { $to } » les éléments des types de contenu utilisant « { $set } », pour les éléments que l’on peut modifier.
kernel-stages-in-use-removed = est utilisée : déplacez d’abord les éléments qu’elle contient vers une autre étape
kernel-stages-in-use-live-changed = est utilisée, donc son caractère publié ne peut pas changer : déplacez d’abord les éléments qu’elle contient
kernel-stages-title-problem = « { $title } » { $problem }
kernel-stages-pending-items = `{ $subtype }` a des éléments avec une version en attente : publiez-les ou abandonnez-les avant que le type de contenu quitte le jeu d’étapes
kernel-stages-not-a-content-type = `{ $subtype }` n’est pas un type de contenu
kernel-stages-subtype-taken = `{ $subtype }` utilise déjà le jeu d’étapes `{ $set }`
kernel-stages-set-name-used = est utilisé par un autre jeu d’étapes
kernel-stages-too-many-sets = un site compte au plus { $max } jeux d’étapes
kernel-stages-note-too-long = est trop long
kernel-stages-note-required = est obligatoire pour ce passage
kernel-stages-newer-hidden = cet élément a une version plus récente que vous ne pouvez pas voir
kernel-stages-not-this-items-move = n’est pas l’un des passages de cet élément
kernel-stages-cannot-from = « { $step } » ne peut pas être effectué depuis « { $from } »
kernel-stages-live-on-latest = un passage vers une étape publiée se fait sur la dernière version
kernel-stages-may-not-make-move = vous ne pouvez pas effectuer le passage « { $step } »
kernel-stages-someone-else-moves = vous avez modifié cette version, donc quelqu’un d’autre doit effectuer le passage « { $step } »
kernel-stages-changed = l’entité { $id } a été modifiée par quelqu’un d’autre
kernel-stages-no-stages = le type de contenu de cet élément n’a pas d’étapes

## Themes and placements

kernel-themes-not-a-site-language = `{ $language }` n’est pas l’une des langues du site
kernel-themes-not-a-menu = `{ $menu }` n’est pas un menu
kernel-themes-not-a-block = doit désigner un élément du type `block`
kernel-themes-not-a-term-set = `{ $set }` n’est pas un ensemble de termes
kernel-themes-not-a-piece-plugin = `{ $plugin }` n’est pas une extension installée qui déclare le crochet `{ $hook }`
kernel-themes-not-a-listing = `{ $listing }` n’est pas une liste
kernel-themes-not-installed = `{ $theme }` n’est pas un thème installé et activé
kernel-themes-cannot-be-used = `{ $theme }` ne peut pas être utilisé : { $problems }
kernel-themes-logo = doit être une image publique de la médiathèque
kernel-themes-permission-administer = Administrer les thèmes
kernel-themes-permission-administer-description = Choisir le thème du site, prévisualiser des thèmes dans sa propre session et modifier les réglages d’un thème (couleurs, polices, options, logo), y compris par l’import et l’export de configuration (`theme.*`). L’installation, la revue et la suppression des paquets de thème nécessitent l’administration des extensions.
kernel-themes-permission-place = Placer des éléments
kernel-themes-permission-place-description = Choisir quels éléments (menus, identité visuelle du site, texte, éléments de contenu personnalisés, listes de termes, éléments d’extension) les pages publiques affichent dans quelles zones, dans quel ordre et sur quelles pages, y compris par l’import et l’export de configuration (`theme.placements`). Un élément n’affiche du contenu qu’aux visiteurs qui peuvent le voir. Les placements touchent aussi les pages de connexion et autres pages d’identification ; cette permission est donc restreinte.
kernel-themes-no-declaration = un paquet de thème déclare `[theme]`
kernel-themes-not-placements = n’est pas un document de placements : { $error }
kernel-themes-not-site-theme = n’est pas un document de thème du site : { $error }
kernel-themes-not-running = `{ $theme }` n’est pas un thème en service sur ce site
kernel-themes-not-settings = n’est pas un réglage de thème : { $error }
kernel-films-not-settings = Les réglages des films sont mal formés : { $error }
kernel-renditions-not-settings = Les réglages des déclinaisons d’image sont mal formés : { $error }
kernel-renditions-label = doit faire au plus { NUMBER($max, useGrouping: "false") } caractères, sans caractère de contrôle ni invisible
kernel-renditions-too-many = un site a au plus { NUMBER($max, useGrouping: "false") } déclinaisons d’image
kernel-renditions-name-taken = une déclinaison porte déjà ce nom
kernel-renditions-changed = La déclinaison a été modifiée depuis sa lecture : relisez-la et faites votre modification sur elle telle qu’elle est maintenant.
kernel-renditions-fixed = Le fichier de réglages du serveur décide des déclinaisons d’image.
kernel-renditions-in-use = La déclinaison « { $name } » est utilisée et n’est pas supprimée. Choisissez d’abord une autre taille, ici : { $places }
