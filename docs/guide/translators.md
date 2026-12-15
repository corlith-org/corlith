# Translators guide

This guide is for people who translate a site's content in the admin. It describes what
Corlith does today; the [roadmap](../ROADMAP.md) lists what is planned.

## What a translation is

An item (an article, a page, a term) is written once in its **original language**. A
**translation** is the same item in another language: its own title, its own published state
and its own values for the fields that are **translated per language**. Every other field is
**shared**: it has one value for every language, kept on the original. A photo of a building or
a product code is usually shared; a body text or a caption usually differs per language.

You never change a shared field from a translation. The form for a translation offers the
per-language fields only, and the server refuses a shared value sent another way. To change a
shared value, edit the original (which needs the right to edit it).

## Who may translate

A site builder gives you two permissions on the People › Permissions page:

- **"Content type: translate any"** (or **"translate own"**, for items you own) for each
  content type or term set you translate, and
- **"Translate into Language"** for each language you translate into.

Both are needed. With them you may add, change and delete translations of those items into
those languages, and see unpublished translations into your languages. Anyone who may edit the
original may translate it into every language.

What a translation holds is checked exactly as any other save. You need the text formats you
write in, a file you attach to a per-language image field must be one you may attach (your
own upload, with the upload permission), and fields hidden from you are neither shown nor
taken from your form.

## Translating an item

1. Open the item in **Content** and choose **Translations** (on its edit form), or go to
   `/admin/content/content/<id>/translations`.
2. The overview lists every configured language: the original, the translations you may see
   (with their published state, the language they were translated from, and **outdated** when
   the original changed since), and **Add** where you may add one.
3. **Add** opens the content form in that language (right to left for a right-to-left
   language), filled with the original's per-language values to translate. Save it; it is a new
   translation, unpublished unless you tick **Published**.
4. **Edit** a translation from the overview. When the original's title or per-language values
   changed since the translation was saved, it is marked **outdated**; saving it marks it current
   again, unless you tick **Keep it marked as outdated**.
5. **Delete** removes one translation; the original and the other translations stay. Deleting
   the original deletes all of its translations with it.

A translation keeps its own revisions, and a saved translation has working copies (autosave),
a live preview (in its language, with the original's shared values) and scheduled publishing
like any item. A translation that has not been saved yet has none of them.

## Addresses

Each language has a URL prefix (`/fr/…`); the site language usually has none. A translation
may have its own alias, entered in its form (`/fr/bonjour` for the alias `/bonjour`); without
one, the original's alias is used under the language's prefix. A translation's alias is shown
— in links, the language switcher, the sitemap — and answers only for people who may see that
translation: while it is unpublished, visitors are given the original's address in your
language, and its own alias is an unknown page to them. The item's address without a
prefix shows the original (or, for visitors of another language, see below).

## What visitors see

A visitor reading in a language sees the item's translation into that language when it is
published (and they may see it). Otherwise they see the first published translation in the
language's fallback order (set by the site builder), and otherwise the original. An unpublished
translation is never shown to visitors, and a published translation of an unpublished original
is shown only in its own language. Pages say in which language they are (`lang`, and `dir` for
right-to-left languages), list the published versions as `hreflang` alternates, and offer a
language switcher.

## The admin in your language

If the site offers several languages and you hold **"Choose the admin's language"**, pick your
language in the admin's top bar. The admin's pages then say they are in that language and use
its writing direction, for you only. The admin's own texts are not translated yet: they stay in
English whatever you choose (see the roadmap's open items).
