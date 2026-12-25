### Status: unreviewed machine translation.
### Texte du module média montré aux personnes : téléversements, images et champs de fichier.

### Problèmes d’un champ de fichier et de ses réglages.

media-field-settings-invalid = réglages invalides : { $error }
media-field-text-too-long = { $key } doit comporter au plus { NUMBER($max, useGrouping: "false") } caractères
media-field-text-control = { $key } ne doit pas contenir de caractères de contrôle
media-field-text-not-string = { $key } doit être une chaîne
media-field-type-not-allowed = `{ $mime }` ne peut pas être autorisé dans un champ { $field }
media-field-max-size-min = max_size doit être au moins 1
media-field-image-only = max_width, max_height et alt_required ne s’appliquent qu’aux champs d’image
media-field-dimensions-min = max_width et max_height doivent être au moins 1
media-field-must-be-object = doit être un objet avec un file_id
media-field-file-id = file_id doit être un identifiant de fichier
media-field-unknown-property = `{ $property }` n’est pas une propriété d’une valeur { $field }
media-field-alt-required = le texte alternatif est obligatoire

### Problèmes d’un fichier désigné par un champ.

media-reference-missing = référence un fichier qui n’existe pas
media-reference-not-yours = référence un fichier qui appartient à quelqu’un d’autre
media-reference-type = n’accepte pas les fichiers de type { $mime }
media-reference-size = accepte des fichiers de { NUMBER($max, useGrouping: "false") } octets au plus
media-reference-dimensions = l’image est plus grande que ce que ce champ autorise

### Problèmes d’un téléversement.

media-upload-extension-missing = doit avoir une extension de nom de fichier
media-upload-empty = est vide
media-upload-type-unknown = est d’un type qui n’est pas accepté
media-upload-type-not-allowed = les fichiers du type { $mime } ne sont pas autorisés sur ce site (réglage media.upload.allowed_types)
media-upload-type-mismatch = est { $mime }, mais a été envoyé comme { $declared }
media-upload-extension-mismatch = a l’extension .{ $extension }, qui ne correspond pas à son type { $mime }
media-upload-svg-too-large = est trop volumineux pour une image SVG
media-upload-too-large-pixels = fait { NUMBER($width, useGrouping: "false") }×{ NUMBER($height, useGrouping: "false") } pixels ; le maximum autorisé est { $max_width }×{ $max_height }
media-upload-any-size = aucun
media-upload-too-slow = le téléversement était trop lent et a été arrêté ; réessayez
media-upload-interrupted = le téléversement a été interrompu
media-upload-too-large = dépasse ce que ce site accepte : { $limit } au plus
media-too-slow = a pris trop de temps à traiter

### Fichiers jamais acceptés.

media-never-script = est un script, ce qui n’est jamais accepté
media-never-markup = est du HTML, du XML ou du balisage de script, ce qui n’est jamais accepté
media-never-windows-executable = est un exécutable Windows, ce qui n’est jamais accepté
media-never-elf-executable = est un exécutable ELF, ce qui n’est jamais accepté
media-never-macho-executable = est un exécutable Mach-O ou une classe Java, ce qui n’est jamais accepté
media-never-webassembly = est un module WebAssembly, ce qui n’est jamais accepté
media-never-legacy-office = est un ancien document Office (peut contenir des macros), ce qui n’est jamais accepté
media-never-other = est { $what }, ce qui n’est jamais accepté

### Images SVG refusées.

media-svg-cdata = est une image SVG qui contient une section CDATA
media-svg-css-escape = est une image SVG qui contient une séquence d’échappement CSS
media-svg-processing-instruction = est une image SVG qui contient une instruction de traitement
media-svg-script-url = est une image SVG qui contient un script ou une URL de données
media-svg-element = est une image SVG qui contient un élément non autorisé dans une image SVG
media-svg-event-handler = est une image SVG qui contient un gestionnaire d’événement
media-svg-character-reference = est une image SVG qui contient une référence de caractère invalide
media-svg-document-type = est une image SVG qui déclare un type de document
media-svg-namespace = est une image SVG qui déclare un espace de noms non autorisé dans une image SVG
media-svg-encoding = est une image SVG qui déclare un encodage autre que UTF-8
media-svg-attribute = est une image SVG qui a un attribut non autorisé dans une image SVG
media-svg-root-elements = est une image SVG qui a plus d’un élément racine
media-svg-text-outside-root = est une image SVG qui a du texte en dehors de l’élément racine
media-svg-too-many-elements = est une image SVG qui a trop d’éléments
media-svg-style-import = est une image SVG qui importe une feuille de style
media-svg-xml-version = est une image SVG qui n’est pas du XML 1.0
media-svg-not-svg = est une image SVG qui n’est pas un document SVG
media-svg-not-well-formed = est une image SVG qui n’est pas du XML bien formé
media-svg-too-deep = est une image SVG qui imbrique les éléments trop profondément
media-svg-external-resource = est une image SVG qui référence une ressource externe
media-svg-entity = est une image SVG qui utilise une entité autre que celles intégrées à XML
media-svg-control-characters = est une image SVG qui contient des caractères de contrôle
media-svg-not-utf8 = est une image SVG qui n’est pas de l’UTF-8 valide
media-svg-too-large = est une image SVG qui est trop volumineux pour une image SVG
media-svg-other = est une image SVG qui { $problem }

### Problèmes d’une image.

media-image-limits = dépasse les limites de taille d’image
media-image-corrupt = n’est pas une image valide : elle se termine trop tôt ou est corrompue
media-image-invalid = n’est pas une image valide : { $error }
media-image-no-pixels = n’a aucun pixel
media-image-too-large-pixels = fait { NUMBER($width, useGrouping: "false") }×{ NUMBER($height, useGrouping: "false") } pixels ; la limite est { NUMBER($max_width, useGrouping: "false") }×{ NUMBER($max_height, useGrouping: "false") }
media-image-too-many-pixels = a { NUMBER($pixels, useGrouping: "false") } pixels ; la limite est { NUMBER($max, useGrouping: "false") }
media-image-frame-headers = a plus d’un en-tête d’image
media-image-too-many-scans = a trop de passes (au plus { NUMBER($max, useGrouping: "false") })
media-image-animated = est animée, ce qui n’est pas accepté ici
media-image-too-many-frames = a trop d’images (au plus { NUMBER($frames, useGrouping: "false") } images et { NUMBER($pixels, useGrouping: "false") } pixels au total)
media-image-too-much-memory = aurait besoin d’environ { NUMBER($needed, useGrouping: "false") } Mio pour être traitée ; la limite est { NUMBER($max, useGrouping: "false") } Mio

### Autres problèmes de fichiers.

media-scan-refused = a été refusé par l’analyseur de contenu : { $reason }
media-quota-files-site = le quota de fichiers du site est épuisé
media-quota-files-user = votre quota de fichiers est épuisé
media-quota-bytes-site = le quota de stockage du site n’a pas la place pour ce fichier
media-quota-bytes-user = votre quota de stockage n’a pas la place pour ce fichier
media-rendition-device-name = est un nom de périphérique sous Windows ; choisissez-en un autre
media-rendition-operations = un rendu a de 1 à { NUMBER($max, useGrouping: "false") } opérations
media-rendition-quality = doit être compris entre 1 et 100
media-rendition-sides = les côtés doivent mesurer entre 1 et { NUMBER($max, useGrouping: "false") } pixels
media-signing-nul = ne doit pas contenir de NUL
media-signing-lifetime = un lien signé peut durer au plus { NUMBER($seconds, useGrouping: "false") } secondes
media-key-invalid = clé de stockage invalide
