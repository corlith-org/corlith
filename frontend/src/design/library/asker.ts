import { createContext, useContext } from "react";
import type { Asker } from "./pages";

const Context = createContext<Asker>({ version: null, item: { entity_type: "", subtype: "" } });
export const AskerProvider = Context.Provider;
export const useAsker = () => useContext(Context);
