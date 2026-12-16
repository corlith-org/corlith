import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Messages } from "../lib/messages";
import { ENGLISH } from "../test/messages";
import { MessagesProvider, useMessages, useT } from "./useMessages";

function Shown({ id }: { id: string }) {
  const t = useT();
  const messages = useMessages();
  return (
    <p lang={messages.lang}>
      {t(id, { n: 2 })}
    </p>
  );
}

describe("useMessages", () => {
  it("formats with the provider's catalogue", () => {
    const french = new Messages({ lang: "fr", rtl: false, m: { greeting: ["Bonjour ", { v: "n" }] } });
    render(
      <MessagesProvider messages={french}>
        <Shown id="greeting" />
      </MessagesProvider>,
    );
    expect(screen.getByText("Bonjour 2")).toHaveAttribute("lang", "fr");
  });

  it("uses the fallback catalogue outside a provider", () => {
    render(<Shown id="app-error-server" />);
    expect(screen.getByText(ENGLISH.format("app-error-server"))).toHaveAttribute("lang", "en");
  });
});
