import { createContext, useContext, type ReactNode } from "react";
import { fallbackMessages, type Args, type Messages } from "../lib/messages";

const MessagesContext = createContext<Messages | null>(null);

/** Supplies the page's catalogue to every component below (the app root sets it). */
export function MessagesProvider({ messages, children }: { messages: Messages; children: ReactNode }) {
  return <MessagesContext.Provider value={messages}>{children}</MessagesContext.Provider>;
}

/** The catalogue of the page (the fallback catalogue outside a provider, as in tests). */
export function useMessages(): Messages {
  return useContext(MessagesContext) ?? fallbackMessages();
}

/** `t(id, args)`: a message of the page's catalogue, as text. */
export type Translate = (id: string, args?: Args) => string;

/** The `t` of the page's catalogue: `const t = useT(); t("site-…")`. */
export function useT(): Translate {
  const messages = useMessages();
  return (id, args) => messages.format(id, args);
}
