import { screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { subtype, entity, entryForm, field, renderTree, uploadRules } from "../../../test/fixtures";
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
    subtype: cardSubtype,
    entity: null,
    entry_form: entryForm(cardSubtype),
    terms: {},
    text_formats: [],
    media: {},
    upload: uploadRules(),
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
    expect(screen.getByRole("heading", { name: "Ada L." })).toBeInTheDocument();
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
