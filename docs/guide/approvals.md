# Approvals and undo

An [agent](agent-identities.md), or anything else that signs in with an API token, cannot delete or
take down anything on your site by itself. It can ask you to. You see what the call would do and
approve or refuse it.

## Let tokens ask

Requests are off on a new site. An administrator turns them on under **Approvals** in the admin, or
on the command line:

```sh
corlith approval enable
```

Once requests are on, whoever may decide a request, and sees all it would change, is told of it by mail:
at most once an hour, however many come in. This needs no setting of its own; before you turn requests on,
nobody gets such mail. Somebody who is given the right to decide later is told of what still waits. The message has the number of new requests and links to them, and nothing of
what they ask for; you sign in and decide on the site. `approvals.notices` and
`approvals.notice_interval_minutes` in the [settings](self-hosting.md#approvals) turn this off or change
how often.

Each account can turn these messages off for itself: untick **Mail me about new requests** under
**Approvals**. It is on until you do, and changes nothing for the others. Notices about your own
account's safety have no such choice.

`corlith approval disable` turns them off again and ends every request that waits. Everybody who decides
requests may do that; only an administrator turns them on.

## What may be asked for

- taking down an item (`content.unpublish`; for a type with review stages, by the move it names)
- deleting an item or a term (`content.delete`, `term.delete`)
- changing the stable key of an item or a term (`content.rekey`, `term.rekey`)
- removing a menu link (`menu.remove`)

Nothing that changes who may do what can be asked for: accounts, roles, agents, tokens and
configuration stay with you. `corlith approval tools` lists every such tool with the reason.

## Decide

Whoever holds the permission **Decide what API tokens ask for** sees the list. To read a request and
to approve it you must also be allowed to make the call yourself.

The page has two parts. **What this site says** tells what the call is about, as it stands when you open the
page. **Written by whoever asks, not by this site** holds the reason and the call itself. Decide by the
first part, not by what the second one says.

What stands in quotation marks in the first part was written by people: titles, names of types and menus,
addresses, keys. Whoever asks may have written the title of the item too. "Duplicate, may go" as a title is
not something the site says.

For a deletion the site tells:

- the item's type, title and owner, whether it is published, its address, its languages and its key
- each item that is deleted with it, and each item that is changed because it refers to one of them or
  stands below it
- the menus with links to any item that goes, with the number of links
- by their number: the addresses that are given up, the redirects from earlier addresses, the keys of the
  other items that are retired, the files that nothing else uses and that are removed after a while, and
  the items that show one of those that go inside their text

It does not tell what a plugin does when something is deleted or saved, nor what links to the item as plain
text or from another site. A redirect that you wrote yourself to the item's address stays, and leads
nowhere.

If something would go that you are not allowed to see, the page tells how many things of what kind, and
you cannot approve the request: somebody who may see all of it has to decide. That holds for taking an item
down as well, when it has a translation that you may not see.

A request that would delete or change more than 100 things by now cannot be approved any more, and only
an administrator can still read it.

If something changed since the request was made, the page says so. You see how it stands now, and that is
what you approve.

- **Approve and run** runs the call once, in your name. If an item that would go or be changed was changed
  since you opened the page, or another one would go, change or lose what it shows, nothing runs and you
  see how it stands now. The item's own address and its owner, and the numbers of addresses, redirects,
  keys, files and menu links are told as they were when you opened the page; a change of one of those does
  not stop the call.
- **Refuse** ends the request. Your note is shown to whoever asked. You cannot read more of the request
  afterwards than before.

You may approve what your own agent asks for. A program never can: no token decides anything.

A request ends by itself after seven days, and as soon as the agent is paused or deleted, the token
is revoked or the account is blocked. Putting a site back from a backup ends every request that waited
in it. An agent or an account can have twenty requests waiting.

A request marked as **not known** was approved, and the server stopped before it could say how the call
ended. It is not run again. Look at the item, or for the request in the audit log, and ask anew if needed.

On the command line:

```sh
corlith approval list
corlith approval show REQUEST
corlith approval approve REQUEST PLAN
corlith approval refuse REQUEST --note "Still needed"
```

`PLAN` is the last line that `show` prints: it names exactly what you looked at. There is none while the
call would be refused.

## How a program asks

Its token needs `admin.access` in its scope, and whatever the tool it asks for needs. It calls the tool
`approval.ask` with the tool it wants, that tool's input and a reason:

```json
{
  "tool": "content.delete",
  "input": { "type": "article", "id": "key:old-news" },
  "reason": "It was replaced by the new page."
}
```

A call that would delete or change more than 100 things cannot be asked for. `approval.tools` tells it
what it may ask for, and `approval.mine` what became of its requests.

## Undo a recorded change

Every record in the **Audit log** has its own page. For many changes the page shows what undoing
would bring back, with a button **Undo**. It works for menus, placements, listings, forms and
presentations, stage sets, address patterns, most settings, the permissions of a role, blocking an
account, and publishing or taking down an item without review stages.

You need the permission for the change itself, and you confirm your password. If something was
changed since, the page says so and nothing is overwritten. What was deleted, and passwords and
tokens, cannot be brought back; the page says why.

A menu, a listing, a presentation, a form or a stage set that you deleted comes back with its
translations. Each needs the permission to translate configuration into its language, and a language
the site still has. The page and the command name the ones that do not come back, and why. What was
deleted with an earlier version of Corlith comes back without its translations.

```sh
corlith log list --log audit
corlith log undo ID --dry-run
corlith log undo ID
```

An undo is recorded too, with the record it undid, and can be undone in its turn.
