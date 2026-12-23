import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { FILE_ID, subtype, entity, entryForm, field, fileView, renderTree, uploadRules } from "../../../test/fixtures";
import { renderPage, spyVisits, visit } from "../../../test/harness";
import type { CardFormProps } from "../../../types/contract";
import SiteCard from "../../Site/Card";
import SiteEntity from "../../Site/Entity";
import CardForm from "./Card";
import CardSettings from "./CardSettings";

const cardSubtype = subtype({ entity_type: "card", name: "card", label: "Account card", fields: [field({ name: "links", label: "Links", field_type: "url" })] });

function formProps(overrides: Partial<CardFormProps> = {}): CardFormProps {
  return {
    account: { id: "a1", username: "ada" },
    own: true,
    action: "/admin/account/card",
    base: "/admin/account/card",
    translation: null,
    languages: [],
    subtype: cardSubtype,
    entity: null,
    entry_form: entryForm(cardSubtype),
    terms: {},
    text_formats: [],
    media: {},
    upload: uploadRules(),
    kept_versions: 4,
    card_settings: { pages: "hidden", bylines: false, audiences: { links: "public" }, terms: { pages: "hidden", fields: { links: "public" } }, consent_behind: false },
    can_publish: false,
    public_url: null,
    ...overrides,
  };
}

describe("Admin/People/Card", () => {
  it("saves one's own card with its display name and says cards are private", async () => {
    const visits = spyVisits();
    renderPage(CardForm, formProps());
    expect(screen.getByRole("heading", { name: "Your account card" })).toBeInTheDocument();
    expect(screen.getByText("Cards are private on this site")).toBeInTheDocument();
    expect(screen.getByText("Seen by: everyone who may see the card")).toBeInTheDocument();
    expect(screen.queryByRole("checkbox", { name: "Show this card publicly" })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole("textbox", { name: /Display name/ }), "Ada L.");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/account/card", method: "put" });
  });

  it("lets someone else only turn a shown card off, and links an existing card's page and account", async () => {
    const visits = spyVisits();
    const chosen = { pages: "chosen" as const, bylines: true, audiences: {}, terms: { pages: "chosen" as const, fields: {} }, consent_behind: true };
    const { unmount } = renderPage(
      CardForm,
      formProps({
        own: false,
        action: "/admin/people/a1/card",
        entity: entity({ entity_type: "card", subtype: "card", title: "Ada L.", published: true, fields: { links: [] } }),
        card_settings: chosen,
        public_url: "/cards/c1",
      }),
    );
    expect(screen.getByRole("heading", { name: "Account card of ada" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Account" })).toHaveAttribute("href", "/admin/people/a1/edit");
    expect(screen.getByRole("link", { name: "Public page" })).toHaveAttribute("href", "/cards/c1");
    expect(screen.getByText("Seen by: the account and people administrators")).toBeInTheDocument();
    expect(screen.getByText(/This account has not agreed to the current card settings/)).toBeInTheDocument();
    expect(screen.getByText("If this card is shown publicly, everyone may see its display name only.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", { name: "Shown publicly" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/a1/card", method: "put", data: { published: false } });
    expect(visit(visits).data).not.toHaveProperty("agreed");
    unmount();
    // A card that is off: no switch for anyone but its account.
    renderPage(
      CardForm,
      formProps({ own: false, action: "/admin/people/a1/card", entity: entity({ entity_type: "card", subtype: "card", title: "Ada L.", published: false, fields: { links: [] } }), card_settings: chosen }),
    );
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  });

  it("turns one's own card on when allowed, says what is public and agrees to the terms shown", async () => {
    const visits = spyVisits();
    const terms = { pages: "authors" as const, fields: { links: "public" as const } };
    renderPage(
      CardForm,
      formProps({ can_publish: true, card_settings: { pages: "authors", bylines: true, audiences: { links: "public" }, terms, consent_behind: true } }),
    );
    expect(screen.getByText("If this card is shown publicly, everyone may see its display name and: Links.")).toBeInTheDocument();
    expect(screen.getByText(/Nothing more of yours is shown until you save this form/)).toBeInTheDocument();
    const shown = screen.getByRole("checkbox", { name: "Show this card publicly" });
    expect(shown).toBeChecked();
    await userEvent.click(shown);
    await userEvent.type(screen.getByRole("textbox", { name: /Display name/ }), "Ada L.");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/account/card", method: "put", data: { published: false, agreed: terms } });
  });

  it("switches between the card's languages and marks those not translated yet", () => {
    renderPage(
      CardForm,
      formProps({
        entity: entity({ entity_type: "card", subtype: "card", title: "Ada L.", published: false, fields: { links: [] } }),
        languages: [
          { code: "en", name: "English", dir: "ltr", original: true, translated: true, current: true },
          { code: "fr", name: "Français", dir: "ltr", original: false, translated: false, current: false },
          { code: "ar", name: "العربية", dir: "rtl", original: false, translated: true, current: false },
        ],
      }),
    );
    const switcher = screen.getByRole("navigation", { name: "Languages of this card" });
    expect(switcher).toBeInTheDocument();
    expect(screen.getByText("English")).toHaveAttribute("aria-current", "true");
    expect(screen.getByRole("link", { name: "Français" })).toHaveAttribute("href", "/admin/account/card?language=fr");
    expect(screen.getByRole("link", { name: "العربية" })).toHaveAttribute("dir", "rtl");
    expect(screen.getAllByText("(not translated)")).toHaveLength(1);
    expect(screen.queryByText(/Translating into/)).not.toBeInTheDocument();
  });

  it("starts a translation from the card's values without a revision and without the public switch", async () => {
    const visits = spyVisits();
    renderPage(
      CardForm,
      formProps({
        action: "/admin/account/card?language=fr",
        can_publish: false,
        card_settings: { pages: "chosen", bylines: false, audiences: {}, terms: { pages: "chosen", fields: {} }, consent_behind: false },
        translation: { code: "fr", name: "Français", dir: "ltr", saved: false },
        entity: entity({ entity_type: "card", subtype: "card", title: "Ada L.", published: true, fields: { links: [] } }),
        languages: [
          { code: "en", name: "English", dir: "ltr", original: true, translated: true, current: false },
          { code: "fr", name: "Français", dir: "ltr", original: false, translated: false, current: true },
        ],
      }),
    );
    expect(screen.getByText("Translating into Français")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "English" })).toHaveAttribute("href", "/admin/account/card");
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Remove the/ })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Save" }).closest("form")).toHaveAttribute("lang", "fr");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const sent = visit(visits);
    expect(sent).toMatchObject({ url: "/admin/account/card?language=fr", method: "put" });
    expect(sent.data).not.toHaveProperty("revision_id");
  });

  it("changes and removes a stored translation", async () => {
    const visits = spyVisits();
    const stored = entity({ entity_type: "card", subtype: "card", title: "Ada (fr)", published: false, fields: { links: [] } });
    renderPage(
      CardForm,
      formProps({
        own: false,
        action: "/admin/people/a1/card?language=fr",
        base: "/admin/people/a1/card",
        translation: { code: "fr", name: "Français", dir: "ltr", saved: true },
        entity: stored,
      }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/a1/card?language=fr", method: "put", data: { revision_id: stored.revision_id } });
    await userEvent.click(screen.getByRole("button", { name: "Remove the Français translation" }));
    expect(visit(visits, 1)).toMatchObject({ url: "/admin/people/a1/card?language=fr", method: "delete", options: { preserveState: false } });
  });

  it("proposes a new card shown only under `authors`", () => {
    const settings = (pages: "authors" | "chosen") => ({ pages, bylines: false, audiences: {}, terms: { pages, fields: {} }, consent_behind: false });
    const { unmount } = renderPage(CardForm, formProps({ can_publish: true, card_settings: settings("chosen") }));
    expect(screen.getByRole("checkbox", { name: "Show this card publicly" })).not.toBeChecked();
    unmount();
    renderPage(CardForm, formProps({ can_publish: true, card_settings: settings("authors") }));
    expect(screen.getByRole("checkbox", { name: "Show this card publicly" })).toBeChecked();
  });

  it("does not let someone else tick a card back on once they turned it off", async () => {
    renderPage(
      CardForm,
      formProps({
        own: false,
        action: "/admin/people/a1/card",
        entity: entity({ entity_type: "card", subtype: "card", title: "Ada L.", published: true, fields: { links: [] } }),
        card_settings: { pages: "chosen", bylines: false, audiences: {}, terms: { pages: "chosen", fields: {} }, consent_behind: false },
      }),
    );
    const shown = screen.getByRole("checkbox", { name: "Shown publicly" });
    expect(shown).toBeEnabled();
    await userEvent.click(shown);
    expect(shown).toBeDisabled();
  });

  it("says when a file of the card is public, and what earlier versions keep", () => {
    const stored = entity({ entity_type: "card", subtype: "card", title: "Ada L.", published: false, fields: { links: [] } });
    const { unmount } = renderPage(CardForm, formProps({ entity: stored, media: { [FILE_ID]: fileView({ visibility: "public", filename: "me.png" }) } }));
    expect(screen.getByText("A file of this card is public")).toBeInTheDocument();
    expect(screen.getByText(/^me\.png: anyone who has its address can open it/)).toBeInTheDocument();
    expect(screen.getByText(/The last 4 earlier versions of a card are kept/)).toBeInTheDocument();
    unmount();
    renderPage(CardForm, formProps({ media: { [FILE_ID]: fileView({ visibility: "private" }) } }));
    expect(screen.queryByText("A file of this card is public")).not.toBeInTheDocument();
    expect(screen.queryByText(/earlier versions of a card are kept/)).not.toBeInTheDocument();
  });

  it("offers no switch to an account that may not show its card", () => {
    renderPage(CardForm, formProps({ card_settings: { pages: "chosen", bylines: false, audiences: {}, terms: { pages: "chosen", fields: {} }, consent_behind: false } }));
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
  });
});

describe("Admin/People/CardSettings", () => {
  it("chooses public pages, bylines and each field's audience", async () => {
    const visits = spyVisits();
    renderPage(CardSettings, { pages: "hidden", bylines: false, fields: [{ name: "links", label: "Links", audience: "own" }] });
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Public card pages" }), "authors");
    await userEvent.click(screen.getByRole("checkbox", { name: "Name authors on public pages" }));
    await userEvent.selectOptions(screen.getByRole("combobox", { name: "Links" }), "administrators");
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(visit(visits)).toMatchObject({ url: "/admin/people/cards", method: "put" });
  });
});

describe("Site/Card and bylines", () => {
  it("shows a public card", () => {
    renderPage(SiteCard, { card: { id: "c1", title: "Ada L.", fields: {} }, display: renderTree({ items: [] }), markup: {}, urls: {}, media: {} });
    // A name in another script gives its own direction.
    expect(screen.getByRole("heading", { name: "Ada L." })).toHaveAttribute("dir", "auto");
  });

  it("links a byline to the author's card page, and names nobody without one", () => {
    const props = { subtype: subtype(), display: renderTree({ items: [] }), markup: {}, urls: {}, media: {} };
    const { unmount } = renderPage(SiteEntity, { ...props, entity: entity({ owner: "Ada L.", owner_url: "/cards/c1" }) });
    expect(screen.getByRole("link", { name: "By Ada L." })).toHaveAttribute("href", "/cards/c1");
    unmount();
    renderPage(SiteEntity, { ...props, entity: entity({ owner: null }) });
    expect(screen.queryByText(/^By /)).not.toBeInTheDocument();
  });
});
