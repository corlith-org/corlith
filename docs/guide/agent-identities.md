# Agents of your site

For site owners and administrators. An **agent** is a program that works on your site under a
name of its own: a script that writes release notes, or an assistant that keeps old pages in
order. This page says how to make one, how to limit it, how to stop it, and which of your site's
data a language model may be sent.

> **Status: pre-release.** This is a first version. What agents cannot do yet is listed
> [at the end](#what-is-not-there-yet).

## What an agent is

- It has a **name** and an **owner**: the account of the person who answers for it.
- It has no password and cannot sign in. It works through the [web API](web-api.md), with
  **tokens** of its own.
- It never may do more than its owner may at that moment, and never more than the token it uses
  names. If the owner loses a permission, is blocked or is deleted, the agent loses the same thing
  at once.
- Whatever it does is recorded under its name and its owner's: `release-notes (agent of ada)`.
- It has **budgets**, and it can be **paused**.

Whatever its owner may do, an agent can never make or change agents, tokens, budgets, accounts,
roles or permissions, and no tool that destroys something is open to it.

## Make one

You need the permission *Administer agents* (`agents.administer`) and the web API turned on
(`[api] enabled = true`).

In the admin, open **Agents**, give the agent a name and make it. Then open it and make a token:
choose only the permissions it needs, and enter your password. The token is shown once; copy it
into the program that will use it.

On the command line:

```sh
corlith agent create release-notes --owner ada
corlith agent create-token release-notes --name "nightly job" \
  --scopes content.view_published --scopes content.article.create \
  --scopes admin.access --expires-in-days 30
```

(`admin.access` is needed to write content, as for a person.) The program sends the token as
`Authorization: Bearer …`; the [web API guide](web-api.md) describes the rest.

You can make agents for your own account. Making one for another account, or a token for another
account's agent, takes an administrator, because it is the power to act as that person.

A new password, a new email address or new roles of the owner end the agent's tokens, as they end
the owner's own. Make new ones afterwards.

## Limit it

| Budget | Counts | At first |
|---|---|---|
| Requests a minute | every request | 60 |
| Changes a day | requests that change something, also when they fail | 200 |
| Model tokens a day | what the agent uses of a language model through this site | 200000 |

Days and minutes are counted in UTC, together for all servers of the site. An agent that has used
one up is refused with status 429, and the answer says after how many seconds to come back
(`Retry-After`). The audit log records it once a day (`agent.budget.exhausted`). `0` allows
nothing.

```sh
corlith agent set-budgets release-notes --changes-per-day 20
corlith agent show release-notes
```

## Stop it

**Pause** stops one agent: its next request is refused, on every server. Anyone who may administer
agents can pause any agent. A pause that somebody else made can be ended only by an administrator,
not by the agent's owner. **Pause all agents** stops every one, those made later included; only an
administrator can end it. A request that is already running finishes.

```sh
corlith agent pause release-notes
corlith agent pause-all
corlith agent resume-all
```

If a token may have leaked, revoke it on the agent's page or with
`corlith agent revoke-token release-notes PREFIX`. **Delete** ends an agent and all its tokens for
good. The records of what it did keep its name, and no other agent can take it.

## See what it did

- The **audit log** names the agent and its owner beside each record.
- The **revisions** of a piece of content say which agent saved which version.
- `corlith agent show NAME` lists what it used and its tokens, without their secrets.

## Which data a model may be sent

If your site uses a language model (the plugin assistant does; see
[agents.md](agents.md)), the settings file says which kinds of data the model's provider may
receive. Everything the site sends to a model passes this check, and what is not listed is not
sent.

| Name in the settings | What it is | At first |
|---|---|---|
| `published_content` | content every visitor may read | allowed |
| `unpublished_content` | drafts, pending versions, content only some may read | **denied** |
| `personal_data` | anything about a person: accounts, addresses, what visitors sent, the logs | **denied** |
| `configuration` | the site's configuration, without its secrets | allowed |
| `package_source` | the source code of installed packages | allowed |

There is one list for an outside provider and one for a provider of your own:

```toml
[ai]
provider = "openai_compatible"
base_url = "http://127.0.0.1:8000/v1"
model = "local-model"
self_hosted = true   # this provider is ours: what it is sent stays with us

[ai.data]
outside = ["published_content"]
self_hosted = ["published_content", "unpublished_content", "configuration", "package_source"]
```

Every provider counts as an outside one until you set `self_hosted`. An address on the same
machine does not prove that the data stays there. A list you write replaces the default one, and an
empty list allows nothing. A refusal names the setting, the kind of data and the provider.

The policy is only in the settings file, so nobody can widen it in the browser, and no agent can.
The page **Agents** and `corlith agent policy` show what holds.

The check goes by what the site itself puts into a request. It cannot recognise data that a person
types: whatever you write into the assistant's instructions is sent.

## What is not there yet

- No agent can use a language model through the site yet. The budget for it is counted from the day
  one can.
- A site has one model provider at a time, so the policy applies to that one.
- An agent's owner cannot be changed: make a new agent.
- Changes an agent proposes for a person to approve are planned.
