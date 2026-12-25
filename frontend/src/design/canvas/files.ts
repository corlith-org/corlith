/**
 * The files the page being designed shows, for its canvas: those the server sent with the page,
 * and all that were seen in the library or brought in since (`remember` of `library/pages.ts`),
 * one of which may be chosen.
 */
import { createContext, useContext, useSyncExternalStore } from "react";
import type { FileView, RenderContext } from "../../types/contract";
import type { Device } from "../../types/design";
import { TABLE } from "../compile/compile";

export class CanvasFiles {
  private context: RenderContext;
  /** The screens a second picture may be for. */
  readonly devices: readonly Device[];
  private readonly listeners = new Set<() => void>();

  constructor(files: Readonly<Record<string, FileView>>, devices: readonly Device[] = []) {
    this.devices = devices.length === 0 ? TABLE.devices : devices;
    this.context = { markup: {}, urls: {}, media: files };
  }

  /** Another object after every {@link add}, and the same one until then. */
  readonly get = (): RenderContext => this.context;

  readonly add = (...files: readonly FileView[]): void => {
    this.context = { ...this.context, media: { ...this.context.media, ...Object.fromEntries(files.map((file) => [file.id, file])) } };
    this.listeners.forEach((listener) => {
      listener();
    });
  };

  readonly subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };
}

const FilesContext = createContext(new CanvasFiles({}));

export const CanvasFilesProvider = FilesContext.Provider;

export const useCanvasFiles = (): CanvasFiles => useContext(FilesContext);

/** What the parts on the canvas are drawn with; a part draws again when a file has come. */
export function useFilesContext(): RenderContext {
  const files = useCanvasFiles();
  return useSyncExternalStore(files.subscribe, files.get);
}
