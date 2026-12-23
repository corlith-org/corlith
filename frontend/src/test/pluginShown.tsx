import type { ReactElement } from "react";
import PluginShow from "../pages/Admin/Plugins/Show";
import type { PluginConnection, PluginInfo, TextFormatChoice } from "../types/contract";

export interface ShownProps {
  plugins: PluginInfo[];
  connections?: Record<string, PluginConnection[]>;
  text_formats?: TextFormatChoice[];
  chosen_formats?: Record<string, string | null>;
}

/** The page of the one plugin in `plugins`, with what is said about it by its id. */
export function Shown({ plugins, connections = {}, text_formats, chosen_formats = {} }: ShownProps & Record<string, unknown>): ReactElement {
  const only = plugins[0];
  if (only === undefined) {
    throw new Error("no plugin to show");
  }
  return <PluginShow plugin={only} connections={connections[only.id]} text_formats={text_formats} chosen_format={chosen_formats[only.id]} />;
}
