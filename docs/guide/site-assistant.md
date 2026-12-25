# The site assistant

Say in your own words what you want of your site, for example:

> Add a content type for events with a date and a place, a listing of coming events, and a menu link
> to it.

A language model draws up a plan of steps. You read the plan, take out what you do not want, and
carry it out. Nothing on your site changes before that.

## Turn it on

The assistant is off on a new site. It needs two things in the
[settings of the server](self-hosting.md):

- a language model: `ai.provider` and what belongs to it, or one of several that
  `ai.site_assistant_provider` names (see [more than one provider](agents.md#more-than-one-provider))
- `ai.site_assistant = true` (`CORLITH_AI__SITE_ASSISTANT=true`)

People also need the permission **Use the site assistant**. Administrators have it. It gives no other
right: a plan does only what its person may do anyway.

## Try it on a copy first

A plan is safest where a mistake costs nothing. For anything bigger than a small change, make a
[preview](previews.md) and use the assistant there:

1. `corlith preview create try-out`, then `corlith preview serve --with-assistant try-out`. A preview
   does not reach a language model by itself; `--with-assistant` lends it the one of your site while
   the command runs.
2. Sign in to the preview and carry out the plan there.
3. Look at the result, then bring the changes over, or delete the preview.

## Read the plan

Open **Site assistant** in the admin (the menu shows it while the assistant is on), write what you want and choose **Draft a plan**.

The answer has two parts. **The language model** holds the model's own words. They may be wrong. The
part **Plan** is written by your site: for each step what would be done, every value it would be done
with, and, for an item that exists, what it is now. Decide by the plan.

Each step is marked:

- **Checked**: your site tried the step without changing anything, and it would work.
- **Checked, and again at its turn**: it would work as your site is now, but an earlier step changes what
  it works on, such as an item that one step changes and the next publishes. What you read was checked
  before that change, so your site checks the step once more when its turn comes. If somebody else saved
  the same item in between, the plan stops there.
- **Checked later**: the step needs something that an earlier step makes. Your site checks it when its
  turn comes.
- **Cannot be carried out**: something is in the way, and the step says what. Remove, move or change
  it, or tell the model what to change.

## Change the plan

While the plan waits, you can change it by hand. After each change your site checks every step again
and shows you the plan as it is then.

- **Remove** takes a step out.
- **Move up** and **Move down** put a step in another place. A listing has to come after the content
  type it lists, a link after its menu.
- **Change values** lets you write another text or number, or turn a yes into a no. Values that are not
  there cannot be added, and lists cannot be made longer.

For anything else, say what should be different: the model draws up a new plan, which takes the place
of the old one.

## Steps that destroy something

Removing a field and deleting a listing destroy something. Such a step says so at its top, and how much
is lost: "7 items lose what is written in this field", drafts and translations counted. You confirm it
by itself, with its own box, before the plan can be carried out. If the number changed since you read
it, nothing runs.

A removed field cannot be brought back with undo. Make a [backup](self-hosting.md#backups) first, or try it in a
preview.

What you confirm has to be what you read. A step that destroys something can therefore not stand after
a step that changes the same content type, its items or the same listing. Move it up, or put it in a
plan of its own.

## Carry it out

**Carry out the plan** runs the steps in order, as you and with your permissions.

- If your site has changed since you read the plan, nothing runs. You see the plan as it is now.
- The first step that fails stops the plan. The page says which steps were done, which failed and which
  were not run. What was done stays done.
- **Stop after this step** ends a plan that is running.

You may close the page: the plan goes on, and the page shows how far it is when you come back.

The [audit log](approvals.md#undo-a-recorded-change) lists every step as a change of yours, marked as part of a
plan of the assistant. Changes that can be undone there can be undone one by one, the last one first.

## What it can do

| | It can |
|---|---|
| Content types | Make one, add a field, change a field's label and help text and whether it is required, remove a field |
| Listings | Make, change and delete one |
| Items | Make, change and publish one, with files that are in the media library already |
| Term sets and terms | Make a set, make and change terms |
| Menus | Make and rename a menu, add and change links |

It never deletes or takes down items, terms, links, menus or files, uploads nothing, and has no access to
accounts, roles, tokens, plugins or settings.

Somebody who is not an administrator has no rights on the items of a type that was only just made. The
assistant then makes the type; an administrator grants the rights before items are added.

## What the model is told

What you write goes to the language model, and so does what the model looks up on your site. Which kinds
of data it may have is set with `ai.data`, or with its own list for a provider you named (see
[which data a model may be sent](agent-identities.md#which-data-a-model-may-be-sent)):

- A model run by somebody else gets published content only. It then does not know your content types,
  menus and listings: name them yourself, or allow `configuration`.
- Drafts are left out unless you allow `unpublished_content`. So are the names of the files in your
  media library.
- Of the library the model is told your own files only, even if you manage everybody's, and never what
  visitors sent. The names of private files are left out unless you allow `personal_data` as well.
- The same goes for what an item says of a private file it holds, such as its description: without
  `personal_data` the model is told which file it is and nothing about it.
- Text inside a formatted field, such as an item's body, is content and is sent as it is written. That
  includes the alternative text of a private file shown in it: `personal_data` does not keep it back.
  Do not describe there what the model must not learn.
- For a file that the model is not told of, give it the id yourself (it is in the address of the file's
  page under **Media**).
- Whether a step fits your site can give away what is there. A model that may not have both your
  `configuration` and `unpublished_content` is therefore not told: it writes such steps down without
  knowing, and you see which of them cannot be carried out. It can correct less by itself; say what
  should be different. What you carried out, and whether it failed, it is told the next time you write.

The page lists what the model is not told. Never write passwords into a message.

A text on your site may contain orders meant for the model. The model is told not to follow them, but
nobody can promise that it does not. That is why it cannot act: the worst that can happen is a step you
did not ask for. Read every step, above all links to other sites and texts you did not write.

## What is kept

Each person has one conversation, which nobody else sees. It stays with the model it was held with:
after the provider or its address was changed, your next message begins a new one, and says so. It holds what was said and the plan, is deleted
24 hours after its last change, and is in no backup. **Start again** deletes it at once. It is part of
what the [personal data](command-line.md) page exports and erases.

A conversation has at most 20 messages and a plan at most 20 steps. One person can use 500,000 tokens a
day (UTC); `ai.site_assistant_daily_tokens` in the [settings](self-hosting.md#ai) changes that. It is a
limit for each person, not for the whole site, and a preview counts its own.

## On the command line

```sh
corlith assist "Add a listing of coming events at /events"
```

prints the plan and asks whether to carry it out. Only the word `yes` does. For a step that destroys
something it first asks you to type the number of that step.

| Command | What it does |
|---|---|
| `corlith assist` | Shows the plan again |
| `corlith assist --remove 2` | Takes out the second step |
| `corlith assist --move 3 --to 1` | Makes the third step the first |
| `corlith assist --edit 2 --set "title=All events"` | Changes a value of the second step, by the name the plan prints. Repeat `--set` for more |
| `corlith assist --new` | Begins again |

The plan runs as the operator, who may do everything: read it with that in mind.
