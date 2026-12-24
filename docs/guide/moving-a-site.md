# Moving a site to Corlith

This guide is for people who have a site and want it to live in Corlith. Today Corlith reads one
kind of file: a **WordPress export file**, the XML file that program's own export screen writes.
Corlith is not affiliated with, or endorsed by, WordPress or its makers; the name is used here
only to say which file is read.

The import runs on the command line, on the machine Corlith runs on, by whoever operates the site.

## In short

```sh
corlith import run ./export.xml --dry-run --map ./import.yaml   # what would come, and what not
corlith import run ./export.xml --map ./import.yaml             # do it
corlith import messages                                         # what was said of single things
corlith import rollback --dry-run                               # what taking it back would delete
```

Make a [backup](command-line.md#corlith-backup) before the real run if the site already holds
something you care about.

## Before you start

1. **Export the old site**: all content, in one file.
2. **Prepare the types here.** The import creates no content types, fields or term sets: it uses
   what you have, and says what has no place. By default it looks for these:

   | In the file | Goes to |
   |---|---|
   | posts | the content type `article` |
   | pages | the content type `page` |
   | another type | the content type of the same name |
   | the body | a `composition` field called `content`, `body` or `blocks`, and a `formatted_text` field called `body`, `content` or `text` (or the only one of its kind) |
   | the excerpt | a field called `excerpt`, `summary`, `teaser` or `introduction` |
   | the featured image | an `image` field called `image`, `picture`, `cover` or `photo` (or the only one) |
   | the page above a page | a reference field `parent` to the same type |
   | categories | the term set `categories` or `category` |
   | tags | the term set `tags` or `tag` |
   | which terms a post has | the first reference field to that term set |
   | menus | the menu of the same name, made if there is none |

   A type needs a field that holds a body with its formatting. On a new site the field `body` of
   `article` and `page` does. A site made before 2026-12-24 has a plain text there: add a formatted
   text field to both. The best is **both**: a composition,
   for bodies whose blocks Corlith has (paragraphs, headings, lists, quotes, images, code, tables),
   and a formatted text for the others. Which one an item uses is decided item by item, so that
   nothing is lost that one of them would keep.
3. **Choose a text format that keeps what you have.** The format `rich` allows images and tables,
   `basic` does not. The dry run names what a format would leave out.

## The mapping file

Write one when the names differ, or to say who wrote what. Every part may be left out.

```yaml
# Who wrote it: the login name there -> the user name here. The accounts must exist.
authors:
  ann: ann
  bob: robert
# The owner of everything else. Without it, such items have no owner.
default_author: editor

types:
  post:
    type: news                 # the content type
    format: rich               # the text format of the body
    fields:                    # body, blocks, excerpt, image, parent -> your fields
      body: text
      blocks: parts
      image: cover
    terms:                     # their term set -> your field
      category: topic
  testimonial: skip            # do not bring these

term_sets:                     # their term set -> yours
  category: topics
  post_tag: skip

menus:                         # their menu -> yours
  primary: main
```

A plain text field is used for a body only when you name it under `fields: { body: … }`: it keeps
the words and loses all formatting. A name in the file that does not exist here is refused before
anything is written.

## Try it

`--dry-run` reads the whole file, converts every body, and prints how many of each thing would
come, what does not come, what comes otherwise than it was, and which old addresses clash with
something this site has. It changes nothing, and fetches nothing.

Then import a few with `--limit 5`, look at them, and run the same command again without the limit:
it goes on where it stopped.

## Images and files

The export file holds only the addresses of files, not the files. Without more, an image in a body
becomes a link to where it was. To fetch them while the old site is still up:

```sh
corlith import run ./export.xml --fetch-media --media-host old.example.com
```

Only files that an imported entry shows are fetched, only from the hosts you name (repeat
`--media-host` for more), never from a private network address, never through a redirect, and each
passes the same checks as an upload: allowed types, sizes, contents. If you forgot, run the import
again with these options: the items get their images then, unless someone changed them meanwhile.

**Fetched files are public**, as they were on the old site: also those that only a draft or a protected
entry shows. Nobody is led to them, but whoever has a file's address can open it. If the owner an entry
gets already has the same public file here, that one is used, and it stays when the import is taken back.

## Running it again

Every item of the old site is remembered with what it became. Running the import again, with the
same file or a newer export of the same site:

- makes nothing twice;
- brings what is new, and updates what changed in the file;
- leaves alone what someone changed here since, and says so if the file changed too;
- does not bring back what someone deleted here: entries, files, menus and menu links;
- never unpublishes and never deletes.

Which site a file is from is what the file says. So import only files you trust to be from that site:
one that names another site's address and ids updates, and can publish, what was brought from there and
nobody changed since.

One import or rollback of a site works at a time; a second is refused. If an import was killed, wait
half a minute and run it again: it goes on.

Links of a menu that were brought once are not changed by a later run.

## Old addresses

Each published item keeps its old address as a permanent redirect to its new one, so links from
elsewhere go on working once the domain points at Corlith. An address that Corlith uses itself, or
that something else here has, is listed as a clash. The addresses of term, author and date pages, of
files, and those with a query (`/?p=12`) are not kept: add redirects by hand for those that matter.

## Taking it back

`corlith import rollback` deletes what a run made (the newest, or the one you name), after asking.
Something that was changed since, or that something else refers to, is kept and listed. Terms that
were here before stay. What a run *updated* is not changed back.

If the import brought files, this can take about two minutes longer: a file is kept that long after the
last thing that showed it is gone, and the rollback waits for it. A run that ends as
`partly_rolled_back` left something, and says what and why. Run the rollback again when the reason is
gone, or leave it: what stays is yours. What was rolled back wholly can be imported again.

## What does not come over

- **Comments.** Corlith has none. They are counted, and their texts are not read.
- **Accounts, passwords and e-mail addresses.** No account is made; name existing ones in the
  mapping file.
- **Values other programs added to entries** (custom fields), except the featured image.
- **Blocks from themes and plugins, and short codes** (`[gallery]`): their text is kept as it stands,
  and each is reported by name.
- **Forms, scripts and styles** in bodies. Something embedded becomes a link to its address.
- **Password protection**: a protected entry comes unpublished. So do drafts, private, waiting and
  scheduled ones, and everything of a type that goes through [review stages](site-builders.md#review-stages).
- **Older versions of entries, and what is in the trash.**
- **The date of the last change** (the date of creation does come), and whether a post was sticky.
- **Files no entry shows**, and what files are called and described as beyond their alternative text.
- **Themes, plugins, widgets and settings.**
- **Languages**: every item comes in the site's own language.

`corlith import messages --level not_imported` lists what did not come, one by one;
`--level changed` what came otherwise than it was.

## Limits

The file may be of any size: it is read as a stream. It is refused if it is cut off, is not UTF-8,
declares a document type or entities, nests deeper than 16 levels, or holds more than 500,000
items, 50,000 terms or one entry above 16 MiB. A body above 256 KiB does not fit a field and is
reported.
