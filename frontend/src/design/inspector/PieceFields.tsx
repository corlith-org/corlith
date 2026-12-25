/** The settings of a part a plugin brings, as its manifest declares them. */
import { createContext, useContext } from "react";
import { PluginPieceFields } from "../../components/PluginPieceFields";
import type { DesignedPart, OfferedPart } from "../../types/design";
import { useDesignActions } from "../move/actions";
import { useDesignStore } from "../store/hooks";

const OfferedContext = createContext<readonly OfferedPart[]>([]);
/** What the field offers, for the inspector to know the plugins' pieces by. */
export const OfferedProvider = OfferedContext.Provider;
export const useOffered = (): readonly OfferedPart[] => useContext(OfferedContext);

const NO_ERRORS = () => [];

export function PieceFields({ part }: { part: Extract<DesignedPart, { kind: "piece" }> }) {
  const offered = useContext(OfferedContext);
  const actions = useDesignActions();
  const store = useDesignStore();
  // What a plugin does with its settings is not known here: they count as layout, for the server too.
  if (!store.mayDesign) {
    return null;
  }
  return (
    <div
      className="design-fields"
      role="presentation"
      onBlur={() => {
        store.closeStep();
      }}
    >
      <PluginPieceFields
        id={`piece-${part.id}`}
        choices={offered.filter((one) => one.kind === "piece")}
        value={{ plugin: part.plugin, name: part.name, settings: part.settings ?? {} }}
        errors={NO_ERRORS}
        onChange={(piece) => {
          actions.run({ do: "set_content", id: part.id, part: { ...part, ...piece } }, { gesture: "piece" });
        }}
      />
    </div>
  );
}
