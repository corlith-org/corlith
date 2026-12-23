### Browsing for plugins: the list, a plugin's page, and the line about updates on the plugins page
### and the dashboard. What the list says of a plugin is shown as given, never translated here.

browse-title = Browse plugins
browse-description = Find a plugin, read what it does and what it asks for, and install it.
browse-installed-plugins = Installed plugins
browse-off-title = Browsing is switched off
browse-off = This site’s settings switch it off (plugins.catalogue.enabled). You can still upload a plugin’s file on the plugins page.

## Before the first look.
browse-open-title = Nothing has been fetched yet
browse-open-remote = Your server will fetch the list of plugins from { $from }. The list is the same for everyone and nothing about your site is sent, but { $from } sees your server’s address, and when you open or install a plugin, which one it is.
browse-open-folder = The list of plugins is read from { $from } on your server. No other server is asked.
browse-open = Show the plugins

## The list itself.
browse-problem-title = No new list
browse-problem-unreachable = { $from } did not answer, or not with the list.
browse-problem-no_keys = This site has no key to check a list with, so it takes none. Set plugins.catalogue.keys, or use a release of Corlith that has the keys of its own list.
browse-problem-not_signed = The list from { $from } is not signed by a key this site trusts, so it was not taken. If it stays so, somebody may be changing it on the way.
browse-problem-older = { $from } sent an older list than the one you have, so it was not taken. If it stays so, somebody may be holding back newer versions.
browse-problem-changed = { $from } sent a list that differs from yours under the same number, so it was not taken. Tell whoever runs it.
browse-problem-unreadable = This version of Corlith cannot read the list from { $from }.
browse-problem-kept = You see the last good list.
browse-no-keys-title = This build of Corlith has no keys for the official plugins
browse-no-keys = So it asks nobody for the list and trusts no plugin signed by Corlith. Use a release of Corlith, or set a list of your own (plugins.catalogue).
browse-old-title = This list is old
browse-old = Nobody has renewed it since { $date }. Installing still works, but newer versions may be held back from your site.
browse-foot = List of { $issued } from { $from }, fetched { $looked }.
browse-look-again = Look again
browse-looking = Looking…

## Once a day.
browse-daily-question = Look for updates once a day?
browse-daily-help = Your server then fetches the same list from { $from } every day. Nothing is installed by itself.
browse-daily-yes = Yes, once a day
browse-daily-no = No
browse-daily-is-on = Your server looks for updates once a day.
browse-daily-is-off = Your server looks for updates only when you press Look again.
browse-daily-stop = Stop looking
browse-daily-start = Look once a day

## Searching.
browse-search-label = Search plugins
browse-search-words = Search
browse-category = Category
browse-category-all = All categories
browse-category-count = { $name } ({ $count })
browse-sort = Sort by
browse-sort-best = Best match
browse-sort-name = Name
browse-sort-updated = Last updated
browse-sort-newest = Newest
browse-only-installed = Only installed plugins
browse-found = { $count ->
    [one] { $count } plugin
   *[other] { $count } plugins
  }
browse-nothing = No plugin found. Try other words or all categories.
browse-unlisted-title = Installed, but not in this list
browse-unlisted-help = They keep running. No updates are offered for them here.

## Where a plugin stands on this site.
browse-state-available = Version { $version }
browse-state-installed = Installed ({ $version })
browse-state-installed-off = Installed, not enabled ({ $version })
browse-state-update = Update to { $version }
browse-state-update-security = Security update to { $version }
browse-state-waiting = { $version } waits
browse-state-misfit-corlith = Needs Corlith { $needs }
browse-state-misfit-interface = Needs a newer Corlith (plugin interface { $needs })
browse-state-withdrawn = Withdrawn
browse-state-untrusted = Publisher not trusted
browse-state-other = By { $name }, not by Corlith
browse-withdrawn-here = Your version was withdrawn

## A plugin's page.
browse-back = All plugins
browse-by = By { $author }
browse-license = Licence: { $license }
browse-page = Its page on { $from }
browse-install = Install
browse-update = Get version { $version }
browse-fetching = Fetching…
browse-install-help = Next you see what it asks for and enable it.
browse-update-help = If it asks for something new, you review that first. Until it is active, version { $version } keeps running.
browse-fetch-told = { $from } sees that your server’s address fetches this plugin.
browse-size = { $size } to fetch.
browse-failed = It was not fetched
browse-installed-text = Version { $version } is installed and enabled.
browse-installed-off-text = Version { $version } is installed, but not enabled.
browse-manage = Manage it
browse-enable = Review and enable
browse-waiting-until = Version { $version } is here and waits until { $until }, or approve it now.
browse-waiting-review = Version { $version } is here and waits for your review.
browse-review = Review it
browse-other-publisher = Another publisher signed this version than the one you have. You will be asked to accept that.
browse-misfit-corlith = No version works with your Corlith. The newest needs Corlith { $needs }.
browse-misfit-interface = No version works with your Corlith. The newest needs a Corlith with plugin interface { $needs }.
browse-withdrawn-text = It cannot be installed: it was withdrawn. The list of { $from } says: “{ $reason }”
browse-untrusted-text = It cannot be installed: this site does not trust who signed it.
browse-other-text = This plugin is by { $name }, not by Corlith. This version of Corlith cannot install plugins of other publishers from here.
browse-withdrawn-here-text = The version you have was withdrawn. The list of { $from } says: “{ $reason }”
browse-before = You had this plugin before. Its settings and what it kept were deleted when it was uninstalled.
browse-withdrawn-key = The list says this of everything this publisher signed. A list can be wrong or tampered with: ask the publisher another way before you revoke a key or remove a plugin.
browse-picture = Picture
browse-picture-open = { $alt } Open large
browse-asks = What it asks for
browse-asks-help = What it could do with your permission. What it does with it stands below.
browse-asks-nothing = Nothing.
browse-does = What it does
browse-can = What it uses this for
browse-cannot = What it cannot do
browse-not-yet = Not yet
browse-then = After enabling
browse-needs = Works with other plugins
browse-needs-needed = needed
browse-needs-optional = optional
browse-needs-have = installed ({ $version })
browse-needs-wrong = version { $version } is installed, { $range } is needed
browse-needs-missing = not installed
browse-needs-unlisted = not in this list
browse-versions = Versions
browse-version-security = Security update
browse-version-withdrawn = Withdrawn. The list says: “{ $reason }”
browse-versions-more = { $count ->
    [one] and { $count } older version
   *[other] and { $count } older versions
  }

## The line about updates.
browse-news-title = Plugin updates
browse-news-updates = { $count ->
    [one] { $count } update
   *[other] { $count } updates
  }
browse-news-updates-security = { $count ->
    [one] { $count } update, for security
   *[other] { $count } updates, { $security } of them for security
  }
browse-news-one = { $name } { $version } (you have { $installed })
browse-news-one-security = { $name } { $version }, for security (you have { $installed })
browse-news-waits-until = { $name } { $version } waits until { $until }, or approve it now
browse-news-waits = { $name } { $version } waits for your review
browse-news-withdrawn = { $name } { $version } was withdrawn. The list of { $from } says: “{ $reason }”

## The publisher keys on the plugins page.
browse-key-official = This key came with Corlith and signs Corlith’s own plugins. To stop trusting it, set in this site’s settings:

## The key of the ledger, on Browse and on the plugins page.
browse-ledger-missing-title = All plugins are held: a key is missing
browse-ledger-missing-1 = The key that protects the record of trusted publishers is gone. Put the file { $file } back into the plugin directory from your backup and restart; everything then runs as before.
browse-ledger-missing-2 = If you have no copy, make a new one with the first command, restart, and decide with the second about each entry the record has:
browse-ledger-unset-title = One setting is missing before you can install plugins
browse-ledger-unset-1 = Your site needs a key that is kept outside its database, and could not make a lasting one by itself. Run this command on your server:
browse-ledger-unset-2 = Then add this line to the environment of every server of the site, with what the command printed, and restart:
browse-ledger-unset-value = what the command printed
