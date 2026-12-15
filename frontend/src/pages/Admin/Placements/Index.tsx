import { useState, type SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { Badge, Notice } from "../../../components/display";
import { CheckboxField, Field, FieldErrors, Fieldset } from "../../../components/Field";
import { NumberInput, Select, TextArea, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { TreeEditor } from "../../../components/TreeEditor";
import { useAppForm } from "../../../hooks/useAppForm";
import { placementsUrl } from "../../../lib/routes";
import type { NamedChoice, PageKind, PieceKind, PieceSpec, PlacementConditions, PlacementInput, PlacementsIndexProps, PlacementsPayload, ZoneName } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const PLACEMENTS_TEXT = {
  title: "Pieces",
  description:
    "What the public pages show in each zone of the theme, in order, and on which pages. A piece shows content only to visitors who may see it.",
  theme: (theme: string | null) => (theme === null ? "The site uses the built-in look." : `The site uses the theme ${theme}.`),
  notInTheme: "Not in the site's theme: pieces here are not shown until a theme has this zone.",
  empty: "Nothing placed: the zone shows its default.",
  add: "Add a piece",
  kind: "Kind of piece",
  zone: "Zone",
  addButton: "Add",
  remove: (name: string) => `Remove ${name}`,
  removeLabel: "Remove",
  save: "Save the pieces",
  title_: "Heading",
  enabled: "Shown",
  off: "Hidden",
  conditions: "Show only on",
  paths: "Pages (one path a line: /about, /blog/*)",
  excludePaths: "Every page but those",
  pageKinds: "Kinds of page",
  bundles: "Content types of item pages",
  roles: "Visitors with one of these roles",
  languages: "Languages",
  showLogo: "Show the logo",
  menu: "Menu",
  text: "Text",
  item: "Custom content piece (an item of the block type)",
  set: "Term set",
  limit: "How many terms",
  listing: "Listing",
  listingLimit: "How many results",
  plugin: "Plugin",
  pieceName: "The plugin's piece",
  choose: "Choose…",
  searchNote: "A search box that sends visitors to the search page. It has no options.",
  limitReached: (max: number) => `A site has at most ${String(max)} pieces.`,
};

export const KIND_LABELS: Record<PieceKind, string> = {
  branding: "Site name and logo",
  menu: "Menu",
  text: "Text",
  content: "Custom content",
  terms: "Term list",
  listing: "Listing",
  search: "Search form",
  plugin: "Plugin piece",
};

const KINDS = Object.keys(KIND_LABELS) as PieceKind[];

/**
 * The language condition's choices: the site's languages, then any code a placement names that
 * is no longer one of them (labelled by its code, so it can be unticked).
 */
export function languageChoices(site: readonly NamedChoice[], chosen: readonly string[]): NamedChoice[] {
  const known = new Set(site.map((language) => language.name));
  return [...site, ...chosen.filter((code) => !known.has(code)).map((code) => ({ name: code, label: code }))];
}

function defaultPiece(kind: PieceKind): PieceSpec {
  switch (kind) {
    case "branding":
      return { kind, show_logo: true };
    case "menu":
      return { kind, menu: "" };
    case "text":
      return { kind, text: "" };
    case "content":
      return { kind, item: "" };
    case "terms":
      return { kind, set: "", limit: 10 };
    case "listing":
      return { kind, listing: "", limit: 5 };
    case "search":
      return { kind };
    case "plugin":
      return { kind, plugin: "", name: "" };
  }
}

const NO_CONDITIONS: PlacementConditions = { paths: [], exclude_paths: false, page_kinds: [], bundles: [], roles: [], languages: [] };

/** A placement id not used yet, from its kind (`text`, `text-2`, …). */
export function newId(kind: PieceKind, taken: readonly string[]): string {
  if (!taken.includes(kind)) {
    return kind;
  }
  let number = 2;
  while (taken.includes(`${kind}-${String(number)}`)) {
    number += 1;
  }
  return `${kind}-${String(number)}`;
}

/** The placements in zone order (the order within a zone is the order saved). */
export function inZoneOrder(placements: readonly PlacementInput[], zones: readonly ZoneName[]): PlacementInput[] {
  return zones.flatMap((zone) => placements.filter((placement) => placement.zone === zone));
}

function toggle<T>(list: readonly T[], value: T, on: boolean): T[] {
  return on ? [...list.filter((item) => item !== value), value] : list.filter((item) => item !== value);
}

interface Node {
  id: string;
  children: Node[];
}

/** The entries of a list typed as text: split at `separator`, trimmed, empty ones dropped. */
export function parseList(text: string, separator: string): string[] {
  return text
    .split(separator)
    .map((entry) => entry.trim())
    .filter((entry) => entry !== "");
}

/** A list edited as text: the text stays as typed (new lines, trailing commas) while the list follows it. */
function ListText({
  id,
  label,
  values,
  separator,
  errors,
  onChange,
}: {
  id: string;
  label: string;
  values: readonly string[];
  separator: "\n" | ",";
  errors: readonly string[];
  onChange: (values: string[]) => void;
}) {
  const [text, setText] = useState(values.join(separator === "," ? ", " : "\n"));
  const update = (next: string) => {
    setText(next);
    onChange(parseList(next, separator));
  };
  return (
    <Field id={id} label={label} errors={errors}>
      {(control) => (separator === "," ? <TextInput {...control} value={text} onValueChange={update} /> : <TextArea {...control} rows={3} value={text} onValueChange={update} />)}
    </Field>
  );
}

export default function PlacementsIndex(props: PlacementsIndexProps) {
  const { zones, site_theme, menus, term_sets, content_types, blocks, roles, languages, plugin_pieces, listings, page_kinds, limits } = props;
  const zoneNames = zones.map((zone) => zone.name);
  const form = useAppForm<PlacementsPayload>({ placements: inZoneOrder(props.placements, zoneNames) });
  const [announcement, setAnnouncement] = useState("");
  const [newKind, setNewKind] = useState<PieceKind>("text");
  const [newZone, setNewZone] = useState<ZoneName>(zones[0]?.name ?? "header");
  const placements = form.data.placements;
  const change = (id: string, update: (placement: PlacementInput) => PlacementInput) => {
    form.update((previous) => ({
      placements: inZoneOrder(
        previous.placements.map((placement) => (placement.id === id ? update(placement) : placement)),
        zoneNames,
      ),
    }));
  };
  const setPiece = (id: string, piece: PieceSpec) => {
    change(id, (placement) => ({ ...placement, piece }));
  };
  const setConditions = (id: string, update: (conditions: PlacementConditions) => PlacementConditions) => {
    change(id, (placement) => ({ ...placement, conditions: update(placement.conditions) }));
  };
  const add = () => {
    const id = newId(newKind, placements.map((placement) => placement.id));
    form.update((previous) => ({
      placements: inZoneOrder(
        [...previous.placements, { id, zone: newZone, title: "", piece: defaultPiece(newKind), enabled: true, conditions: NO_CONDITIONS }],
        zoneNames,
      ),
    }));
    setAnnouncement(`${KIND_LABELS[newKind]} added to ${zones.find((zone) => zone.name === newZone)?.label ?? newZone}.`);
  };
  const remove = (id: string) => {
    form.update((previous) => ({ placements: previous.placements.filter((placement) => placement.id !== id) }));
    setAnnouncement(`${id} removed.`);
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", placementsUrl());
  };
  const field = (placement: PlacementInput, part: string) => form.error(`placements.${placement.id}${part === "" ? "" : `.${part}`}`);
  const pieceFields = (placement: PlacementInput) => {
    const piece = placement.piece;
    const id = `placement-${placement.id}`;
    switch (piece.kind) {
      case "branding":
        return (
          <CheckboxField
            id={`${id}-logo`}
            label={PLACEMENTS_TEXT.showLogo}
            checked={piece.show_logo}
            onCheckedChange={(show_logo) => {
              setPiece(placement.id, { ...piece, show_logo });
            }}
          />
        );
      case "menu":
        return (
          <Field id={`${id}-menu`} label={PLACEMENTS_TEXT.menu} errors={field(placement, "menu")}>
            {(control) => (
              <Select
                {...control}
                value={piece.menu}
                placeholder={PLACEMENTS_TEXT.choose}
                options={menus.map((menu) => ({ value: menu.name, label: menu.label }))}
                onValueChange={(menu) => {
                  setPiece(placement.id, { ...piece, menu });
                }}
              />
            )}
          </Field>
        );
      case "text":
        return (
          <Field id={`${id}-text`} label={PLACEMENTS_TEXT.text} errors={field(placement, "text")}>
            {(control) => (
              <TextArea
                {...control}
                value={piece.text}
                onValueChange={(text) => {
                  setPiece(placement.id, { ...piece, text });
                }}
              />
            )}
          </Field>
        );
      case "content":
        return (
          <Field id={`${id}-item`} label={PLACEMENTS_TEXT.item} errors={field(placement, "item")}>
            {(control) => (
              <Select
                {...control}
                value={piece.item}
                placeholder={PLACEMENTS_TEXT.choose}
                options={blocks.map((block) => ({ value: block.id, label: block.published ? block.title : `${block.title} (unpublished)` }))}
                onValueChange={(item) => {
                  setPiece(placement.id, { ...piece, item });
                }}
              />
            )}
          </Field>
        );
      case "terms":
        return (
          <>
            <Field id={`${id}-set`} label={PLACEMENTS_TEXT.set} errors={field(placement, "set")}>
              {(control) => (
                <Select
                  {...control}
                  value={piece.set}
                  placeholder={PLACEMENTS_TEXT.choose}
                  options={term_sets.map((set) => ({ value: set.name, label: set.label }))}
                  onValueChange={(set) => {
                    setPiece(placement.id, { ...piece, set });
                  }}
                />
              )}
            </Field>
            <Field id={`${id}-limit`} label={PLACEMENTS_TEXT.limit} errors={field(placement, "limit")}>
              {(control) => (
                <NumberInput
                  {...control}
                  integer
                  min={1}
                  max={50}
                  value={piece.limit}
                  onValueChange={(limit) => {
                    setPiece(placement.id, { ...piece, limit: limit ?? 1 });
                  }}
                />
              )}
            </Field>
          </>
        );
      case "listing":
        return (
          <>
            <Field id={`${id}-listing`} label={PLACEMENTS_TEXT.listing} errors={field(placement, "listing")}>
              {(control) => (
                <Select
                  {...control}
                  value={piece.listing}
                  placeholder={PLACEMENTS_TEXT.choose}
                  options={listings.map((listing) => ({ value: listing.name, label: listing.label }))}
                  onValueChange={(listing) => {
                    setPiece(placement.id, { ...piece, listing });
                  }}
                />
              )}
            </Field>
            <Field id={`${id}-listing-limit`} label={PLACEMENTS_TEXT.listingLimit} errors={field(placement, "limit")}>
              {(control) => (
                <NumberInput
                  {...control}
                  integer
                  min={1}
                  max={limits.max_listing_items}
                  value={piece.limit}
                  onValueChange={(limit) => {
                    setPiece(placement.id, { ...piece, limit: limit ?? 1 });
                  }}
                />
              )}
            </Field>
          </>
        );
      case "plugin":
        return (
          <>
            <Field id={`${id}-plugin`} label={PLACEMENTS_TEXT.plugin} errors={field(placement, "plugin")}>
              {(control) => (
                <Select
                  {...control}
                  value={piece.plugin}
                  placeholder={PLACEMENTS_TEXT.choose}
                  options={plugin_pieces.map((plugin) => ({ value: plugin, label: plugin }))}
                  onValueChange={(plugin) => {
                    setPiece(placement.id, { ...piece, plugin });
                  }}
                />
              )}
            </Field>
            <Field id={`${id}-name`} label={PLACEMENTS_TEXT.pieceName} errors={field(placement, "name")}>
              {(control) => (
                <TextInput
                  {...control}
                  value={piece.name}
                  onValueChange={(name) => {
                    setPiece(placement.id, { ...piece, name });
                  }}
                />
              )}
            </Field>
          </>
        );
      case "search":
        return <p className="field__description">{PLACEMENTS_TEXT.searchNote}</p>;
    }
  };
  const details = (placement: PlacementInput) => {
    const id = `placement-${placement.id}`;
    const conditions = placement.conditions;
    return (
      <div className="placement">
        <FieldErrors id={field(placement, "").length > 0 ? `${id}-error` : undefined} errors={field(placement, "")} />
        <Field id={`${id}-title`} label={PLACEMENTS_TEXT.title_} errors={field(placement, "title")}>
          {(control) => (
            <TextInput
              {...control}
              value={placement.title}
              onValueChange={(title) => {
                change(placement.id, (current) => ({ ...current, title }));
              }}
            />
          )}
        </Field>
        <Field id={`${id}-zone`} label={PLACEMENTS_TEXT.zone}>
          {(control) => (
            <Select
              {...control}
              value={placement.zone}
              options={zones.map((zone) => ({ value: zone.name, label: zone.label }))}
              onValueChange={(zone) => {
                change(placement.id, (current) => ({ ...current, zone: zone as ZoneName }));
                setAnnouncement(`${placement.id} moved to ${zones.find((candidate) => candidate.name === zone)?.label ?? zone}.`);
              }}
            />
          )}
        </Field>
        <CheckboxField
          id={`${id}-enabled`}
          label={PLACEMENTS_TEXT.enabled}
          checked={placement.enabled}
          onCheckedChange={(enabled) => {
            change(placement.id, (current) => ({ ...current, enabled }));
          }}
        />
        {pieceFields(placement)}
        <Fieldset id={`${id}-conditions`} legend={PLACEMENTS_TEXT.conditions}>
          <ListText
            id={`${id}-paths`}
            label={PLACEMENTS_TEXT.paths}
            values={conditions.paths}
            separator={"\n"}
            errors={field(placement, "conditions.paths")}
            onChange={(paths) => {
              setConditions(placement.id, (current) => ({ ...current, paths }));
            }}
          />
          <CheckboxField
            id={`${id}-exclude`}
            label={PLACEMENTS_TEXT.excludePaths}
            checked={conditions.exclude_paths}
            onCheckedChange={(exclude_paths) => {
              setConditions(placement.id, (current) => ({ ...current, exclude_paths }));
            }}
          />
          <Fieldset id={`${id}-kinds`} legend={PLACEMENTS_TEXT.pageKinds}>
            {page_kinds.map((kind: PageKind) => (
              <CheckboxField
                key={kind}
                id={`${id}-kind-${kind}`}
                label={kind}
                checked={conditions.page_kinds.includes(kind)}
                onCheckedChange={(on) => {
                  setConditions(placement.id, (current) => ({ ...current, page_kinds: toggle(current.page_kinds, kind, on) }));
                }}
              />
            ))}
          </Fieldset>
          {content_types.length > 0 && (
            <Fieldset id={`${id}-bundles`} legend={PLACEMENTS_TEXT.bundles}>
              {content_types.map((bundle) => (
                <CheckboxField
                  key={bundle.name}
                  id={`${id}-bundle-${bundle.name}`}
                  label={bundle.label}
                  checked={conditions.bundles.includes(bundle.name)}
                  onCheckedChange={(on) => {
                    setConditions(placement.id, (current) => ({ ...current, bundles: toggle(current.bundles, bundle.name, on) }));
                  }}
                />
              ))}
            </Fieldset>
          )}
          <Fieldset id={`${id}-roles`} legend={PLACEMENTS_TEXT.roles}>
            {roles.map((role) => (
              <CheckboxField
                key={role.name}
                id={`${id}-role-${role.name}`}
                label={role.label}
                checked={conditions.roles.includes(role.name)}
                onCheckedChange={(on) => {
                  setConditions(placement.id, (current) => ({ ...current, roles: toggle(current.roles, role.name, on) }));
                }}
              />
            ))}
          </Fieldset>
          <Fieldset id={`${id}-languages`} legend={PLACEMENTS_TEXT.languages} errors={field(placement, "conditions.languages")}>
            {languageChoices(languages, conditions.languages).map((language) => (
              <CheckboxField
                key={language.name}
                id={`${id}-language-${language.name}`}
                label={language.label}
                checked={conditions.languages.includes(language.name)}
                onCheckedChange={(on) => {
                  setConditions(placement.id, (current) => ({ ...current, languages: toggle(current.languages, language.name, on) }));
                }}
              />
            ))}
          </Fieldset>
        </Fieldset>
      </div>
    );
  };
  const full = placements.length >= limits.max_placements;
  return (
    <>
      <PageHeader title={PLACEMENTS_TEXT.title} description={PLACEMENTS_TEXT.description} />
      <p>{PLACEMENTS_TEXT.theme(site_theme)}</p>
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <section className="card form" aria-labelledby="add-piece">
        <h2 id="add-piece">{PLACEMENTS_TEXT.add}</h2>
        <Field id="new-kind" label={PLACEMENTS_TEXT.kind}>
          {(control) => (
            <Select
              {...control}
              value={newKind}
              options={KINDS.map((kind) => ({ value: kind, label: KIND_LABELS[kind] }))}
              onValueChange={(kind) => {
                setNewKind(kind as PieceKind);
              }}
            />
          )}
        </Field>
        <Field id="new-zone" label={PLACEMENTS_TEXT.zone}>
          {(control) => (
            <Select
              {...control}
              value={newZone}
              options={zones.map((zone) => ({ value: zone.name, label: zone.label }))}
              onValueChange={(zone) => {
                setNewZone(zone as ZoneName);
              }}
            />
          )}
        </Field>
        {full && <p>{PLACEMENTS_TEXT.limitReached(limits.max_placements)}</p>}
        <div className="form__actions">
          <Button onClick={add} disabled={full}>
            {PLACEMENTS_TEXT.addButton}
          </Button>
        </div>
      </section>
      <form className="form" onSubmit={onSubmit}>
        <FieldErrors id={form.error("placements").length > 0 ? "placements-error" : undefined} errors={form.error("placements")} />
        {zones.map((zone) => {
          const inZone = placements.filter((placement) => placement.zone === zone.name);
          const nodes: Node[] = inZone.map((placement) => ({ id: placement.id, children: [] }));
          const byId = new Map(inZone.map((placement) => [placement.id, placement]));
          return (
            <section key={zone.name} className="card" aria-labelledby={`zone-${zone.name}`}>
              <h2 id={`zone-${zone.name}`}>
                {zone.label} {!zone.in_theme && <Badge tone="warning">Not in the theme</Badge>}
              </h2>
              {!zone.in_theme && <Notice level="info">{PLACEMENTS_TEXT.notInTheme}</Notice>}
              {inZone.length === 0 ? (
                <p className="empty-state">{PLACEMENTS_TEXT.empty}</p>
              ) : (
                <TreeEditor<Node>
                  nodes={nodes}
                  onChange={(next) => {
                    const ordered = next.flatMap((node) => {
                      const placement = byId.get(node.id);
                      return placement === undefined ? [] : [placement];
                    });
                    form.update((previous) => ({
                      placements: inZoneOrder(
                        [...previous.placements.filter((placement) => placement.zone !== zone.name), ...ordered],
                        zoneNames,
                      ),
                    }));
                  }}
                  maxDepth={1}
                  noun="Piece"
                  name={(node) => {
                    const placement = byId.get(node.id);
                    return placement === undefined || placement.title === "" ? node.id : placement.title;
                  }}
                  summary={(node) => {
                    const placement = byId.get(node.id);
                    return placement === undefined ? null : (
                      <>
                        {KIND_LABELS[placement.piece.kind]} {!placement.enabled && <Badge tone="neutral">{PLACEMENTS_TEXT.off}</Badge>}
                      </>
                    );
                  }}
                  actions={(node) => (
                    <Button
                      variant="ghost"
                      data-node={node.id}
                      aria-label={PLACEMENTS_TEXT.remove(node.id)}
                      onClick={() => {
                        remove(node.id);
                      }}
                    >
                      {PLACEMENTS_TEXT.removeLabel}
                    </Button>
                  )}
                  details={(node) => {
                    const placement = byId.get(node.id);
                    return placement === undefined ? null : details(placement);
                  }}
                  announce={setAnnouncement}
                />
              )}
            </section>
          );
        })}
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {PLACEMENTS_TEXT.save}
          </Button>
        </div>
      </form>
    </>
  );
}
