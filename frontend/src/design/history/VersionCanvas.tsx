/**
 * A saved version drawn as the page is, to look at and not to change: the same frame, sheets and
 * parts as the canvas, without its keys, handles and selection. What differs is outlined; the
 * list beside it says in words how.
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useMessages, useT } from "../../hooks/useMessages";
import { cx } from "../../lib/cx";
import { isDrawnAsDesigned, widthOf, type CanvasProps } from "../canvas/Canvas";
import { SlotParts } from "../canvas/CanvasPart";
import { CONTROLS_SHEET } from "../canvas/controls-sheet";
import { FRAME_DOCUMENT, linkSheets, LiveSheet } from "../canvas/frame";
import { elementOf } from "../canvas/geometry";
import { LiveLooks } from "../canvas/looks";
import { Shell } from "../canvas/Shell";
import { DesignActions, DesignActionsProvider } from "../move/actions";
import { DesignStoreProvider, useDesign } from "../store/hooks";
import type { DesignDocument } from "../store/document";
import type { DesignStore } from "../store/store";
import type { Change } from "./compare";

/** What is drawn in the place of the canvas while versions are compared. */
export interface VersionView {
  store: DesignStore;
  /** Says whose page this is, over it. */
  title: string;
  /** The parts of this version that differ from the other one. */
  changes: readonly Change[];
  /** The part to bring into view; a new object asks again. */
  show: { id: string } | null;
}

/** Outlines by what happened, told apart by their line as well as their colour. */
function outlines(changes: readonly Change[]): string {
  return changes
    .map((change) => {
      const line = change.added ? "solid #13652e" : change.removed ? "dotted #b3261e" : change.moved ? "dashed #0b57d0" : "solid #a15c00";
      return `[data-part="${change.id}"]{outline:3px ${line};outline-offset:3px}`;
    })
    .join("");
}

/** All the sheets anew: another version keeps nothing of the one before, but the place it is scrolled to. */
function dress(inside: Document, doc: DesignDocument, devices: CanvasProps["devices"], changes: readonly Change[]): void {
  inside.adoptedStyleSheets = [];
  new LiveLooks(new LiveSheet(inside), devices).update(doc);
  const marks = new LiveSheet(inside);
  marks.set("controls", CONTROLS_SHEET);
  marks.set("changes", outlines(changes));
}

export function VersionCanvas({ view, ...props }: Pick<CanvasProps, "canvas" | "field" | "title" | "language" | "rightToLeft" | "devices" | "text" | "draw"> & { view: VersionView }) {
  const messages = useMessages();
  const { store } = view;
  const [actions, setActions] = useState(() => new DesignActions(store, (id, args) => messages.format(id, args)));
  if (actions.store !== store) {
    setActions(new DesignActions(store, (id, args) => messages.format(id, args)));
    return null;
  }
  // The device is the one chosen in the bar: read before this version's own store takes over.
  return <WithDevice {...props} view={view} actions={actions} />;
}

type Props = Parameters<typeof VersionCanvas>[0] & { actions: DesignActions };

function WithDevice(props: Props) {
  const device = useDesign((state) => state.device);
  return (
    <DesignStoreProvider value={props.view.store}>
      <DesignActionsProvider value={props.actions}>
        <Frame {...props} device={device} />
      </DesignActionsProvider>
    </DesignStoreProvider>
  );
}

function Frame({ canvas, field, title, language, rightToLeft = false, devices, text, draw, view, actions, device }: Props & { device: string | undefined }) {
  const t = useT();
  const { store, changes, show } = view;
  const pane = useRef<HTMLDivElement>(null);
  const [frame, setFrame] = useState<HTMLIFrameElement | null>(null);
  const [body, setBody] = useState<HTMLElement | null>(null);
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const { doc } = store;

  useLayoutEffect(() => {
    const element = pane.current;
    if (element === null || frame === null) {
      return;
    }
    const place = () => {
      if (element.clientWidth === 0) {
        return;
      }
      const width = widthOf(device, devices, element.clientWidth);
      const scale = Math.min(1, element.clientWidth / width);
      // Through the style object: a style attribute would be refused.
      frame.style.setProperty("width", `${width}px`);
      frame.style.setProperty("height", `${element.clientHeight / scale}px`);
      frame.style.setProperty("transform", scale === 1 ? "none" : `scale(${scale})`);
      frame.style.setProperty("left", `${Math.max(0, (element.clientWidth - width * scale) / 2)}px`);
    };
    place();
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const watch = new ResizeObserver(place);
    watch.observe(element);
    return () => {
      watch.disconnect();
    };
  }, [frame, device, devices]);

  useLayoutEffect(() => {
    const inside = frame?.contentDocument ?? null;
    if (inside !== null && body !== null) {
      dress(inside, doc, devices, changes);
    }
  }, [doc, changes, devices, body, frame]);
  useEffect(() => {
    if (show !== null && root !== null) {
      actions.reveal(show.id);
      // After React has drawn what was opened.
      root.ownerDocument.defaultView?.requestAnimationFrame(() => {
        elementOf(root, show.id)?.scrollIntoView({ block: "center" });
      });
    }
  }, [show, root, actions]);

  return (
    <div className="design-canvas" ref={pane}>
      <iframe
        ref={setFrame}
        className="design-canvas__frame"
        title={view.title}
        srcDoc={FRAME_DOCUMENT}
        onLoad={(event) => {
          const inside = event.currentTarget.contentDocument;
          if (inside === null) {
            return;
          }
          inside.documentElement.lang = language;
          inside.documentElement.dir = rightToLeft ? "rtl" : "ltr";
          const app = document.querySelector<HTMLLinkElement>('link[rel="stylesheet"]:not([data-theme-style])')?.href ?? "";
          linkSheets(inside, canvas.app === "" ? app : canvas.app, canvas.sheets);
          setBody(inside.body);
        }}
      />
      {body !== null &&
        createPortal(
          // Nothing in it can be pressed or reached by keys; the page still scrolls.
          <div className="canvas-page" inert>
            <Shell canvas={canvas} title={title} field={field} page={doc.off ? undefined : doc.page}>
              <div className={cx("composition", isDrawnAsDesigned(doc) && "composition--designed")} ref={setRoot}>
                {doc.top.length === 0 ? <p>{t("admin-design-structure-empty")}</p> : <SlotParts ids={doc.top} draw={draw} rules={text} />}
              </div>
            </Shell>
          </div>,
          body,
        )}
    </div>
  );
}

