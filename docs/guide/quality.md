# Accessibility, speed and privacy

What a site built with Corlith gets, how each of it is measured, and how to run the measurements
yourself. Nothing here is a promise without a check: where something is not measured, it says so.

The measurements need the source of Corlith and its tools ([running from source](from-source.md)).

## Accessibility

**The standard** is WCAG 2.2 at level AA, for the whole administration, for the sign-in and sign-up
pages, and for public pages in the built-in look and in the default theme, Harbour. In English and in
French, light and dark, on a desktop and at 320 pixels, which is also what somebody sees who enlarges a
desktop's page to 400%.

| What | How it is checked |
|---|---|
| Names, roles, labels, headings, contrast of text, size of targets | axe-core in a browser, by its rules for WCAG 2.0 to 2.2 A and AA, on every page there is: `frontend/e2e/a11y.spec.ts` |
| Nothing to scroll sideways for at 320 pixels | the same run; a table may scroll in its own box |
| Contrast of the edge of a field and of the focus, 3 to 1 | the colours themselves: `frontend/src/styles/contrast.test.ts` |
| States no address opens: a question before a deletion, the question who you are, a form with errors, the open menu of a telephone, the menu at one's name, an empty list | the same run, with each of them opened |
| The keyboard alone: past the menu, along it, into and out of a question, from page to page, the block editor | `a11y.spec.ts`, and `editor.spec.ts` for the editor |
| The focus is always to be seen, and a new page is read out from its start | `a11y.spec.ts` |
| No page is forgotten | `frontend/src/accessible-pages.test.ts` fails for a page that `frontend/e2e/accessible-pages.ts` does not list |

A program finds perhaps half of what keeps people out. Not checked by any program, and not yet by a
person: how the pages sound in a screen reader, whether the order and the words make sense, and speech
control. What authors write is theirs: Corlith asks for alternative text of an image, and cannot tell a
good one.

**Your own theme** is held to less by itself: its text colours are checked when its settings are saved.
Its pages can be checked as Harbour's are, by `themes.spec.ts` with `E2E_THEME_PACKAGE`.

### Running it

`cargo xtask e2e --db sqlite` builds everything in Docker, runs every browser test and tears it down.
With `E2E_PART=site` it leaves out the Page Designer's own tests, three quarters of all, which need no
site and run in three browsers. `E2E_PART=designer-chromium npx playwright test` in `frontend` runs
those in one browser (`-webkit` and `-firefox` in the others). The nightly run does each part in a job
of its own.

Against a site you run yourself, which the tests fill with their own content (so never a real one):

```console
$ cd frontend
$ E2E_BASE_URL=http://127.0.0.1:8080 E2E_CORLITH=/path/to/corlith E2E_CORLITH_DIR=/path/to/the/site \
  npx playwright test a11y.spec.ts privacy.spec.ts
```

The tests sign in as `admin` (`E2E_ADMIN_USER`, `E2E_ADMIN_PASSWORD`). The site needs the web API, open
sign-up and a mail transport. `E2E_CORLITH` runs with the environment of the tests, so give them the
site's own settings.

## Speed

Two budgets, in one file, `xtask/perf/budget.toml`. A number over its budget fails the nightly run and
says which one grew and by how much. Whoever has a reason to let one grow raises it in the same change
and writes the reason there. The first counts the wording a page of the administration loads, too.
Wording only some pages show (the Page Designer's, an account's sign-in security and a few more) is
sent to those pages alone, so it does not weigh on the others.

| Command | What it measures |
|---|---|
| `cargo xtask perf` | What a first visit downloads, compressed: the document, scripts and styles, for the home page, an item, the dashboard, the content list and the editor |
| `cargo xtask bench` | For each kind of request: statements sent to the database, and bytes of the answer |

The second builds the same site each time, first with a few items and then with 150, and asks for the
front page, an item, a listing, a term, a search, the feed, the sitemap, the pages of the
administration and the web API: signed out with nothing cached, signed out from the cache, and signed
in. A request that sends more statements when there are more rows asks once for each row, and fails
however few they are, unless its line in the budget says why it may (`per_row`). The statements of one
request are printed by `CORLITH_BENCH_TRACE="search, reader" cargo test -p corlith-admin --test bench
-- --ignored --nocapture` (with `TEST_DATABASE_URL=sqlite:`).

`cargo xtask bench postgres` (or `mysql`, `mariadb`) does it on another database, whose service it
starts in Docker. **Times are printed and never fail**: they say as much about the machine as about
Corlith.

## Privacy

| What holds | What checks it |
|---|---|
| A visitor who is not signed in gets no cookie | `crates/corlith-admin/tests/anonymous_cookies.rs` on the server; `frontend/e2e/privacy.spec.ts` in a browser. The pages with a form of the account (sign in, sign up, reset) set the session cookie the form needs |
| Nothing is kept in the visitor's browser, and no other host is asked: no fonts, scripts, pictures or counters from elsewhere | `privacy.spec.ts`. An author may still link to a picture elsewhere where the text format allows it, and a plugin or theme may only do what you granted it |
| What a site keeps about a person can be shown and erased | `corlith personal export` and `corlith personal erase`, or People > Personal data |
| Every table is reached by those two, goes with the account, or is listed with the reason why not | `crates/corlith-cli/tests/personal_tables.rs`: a new table fails until somebody decides |
| A copy of the site for tests has no personal data in it | `crates/corlith-cli/tests/backup.rs` |

**What an export and an erasure do not reach**: they cover what plugins and the site assistant keep
about a person, and mail. The account itself goes when you delete it under People, with its roles,
tokens, second step and working copies. What it wrote stays, and so do the records of who changed what:
the audit log is a chain that holds only whole. A text that names somebody is changed by whoever may
edit it.
