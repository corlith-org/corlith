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

`corlith approval disable` turns them off again and ends every request that waits. Everybody who decides
requests may do that; only an administrator turns them on.

## What may be asked for

- taking down an item (`content.unpublish`)
- deleting an item or a term (`content.delete`, `term.delete`)
- changing the stable key of an item or a term (`content.rekey`, `term.rekey`)
- removing a menu link (`menu.remove`)

Nothing that changes who may do what can be asked for: accounts, roles, agents, tokens and
configuration stay with you. `corlith approval tools` lists every such tool with the reason.

## Decide

Whoever holds the permission **Decide what API tokens ask for** sees the list. To read a request and
to approve it you must also be allowed to make the call yourself.

The page has two parts. **What this site says** tells what the call is about: the item's type and title,
whether it is published, its address, its languages and its owner, and everything else that would be
deleted or changed with it. **Written by whoever asks, not by this site** holds the reason and the call
itself. Decide by the first part, not by what the second one says.

If something would go that you are not allowed to see, the page tells how many things of what kind, and
you cannot approve the request: somebody who may see all of it has to decide.

- **Approve and run** runs the call once, in your name. If anything it is about changed since you
  opened the page, or something new would go with it, nothing runs and you see how it stands now.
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

`PLAN` is the last line that `show` prints: it names exactly what you looked at.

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
tokens, cannot be brought back; the page says why. A menu or a listing that you deleted comes back
without its translations.

```sh
corlith log list --log audit
corlith log undo ID --dry-run
corlith log undo ID
```

An undo is recorded too, with the record it undid, and can be undone in its turn.
