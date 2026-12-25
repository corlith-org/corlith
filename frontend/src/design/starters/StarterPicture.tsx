/**
 * A starter as it would look here: drawn with the page's own components and the site's sheets in a
 * frame of its own, made small. It is drawn once it comes near the window, and is a picture alone:
 * its name is beside it, and nothing in it can be reached.
 */
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useMessages, type Translate } from "../../hooks/useMessages";
import { SlotParts, type TextRules } from "../canvas/CanvasPart";
import { RealPart } from "../canvas/draw";
import { CanvasFiles, CanvasFilesProvider } from "../canvas/files";
import { FRAME_DOCUMENT, linkSheets, LiveSheet } from "../canvas/frame";
import { LiveLooks } from "../canvas/looks";
import { Shell } from "../canvas/Shell";
import { DesignActions, DesignActionsProvider } from "../move/actions";
import { DesignStoreProvider } from "../store/hooks";
import { DesignStore } from "../store/store";
import type { DesignDocument } from "../store/document";
import type { FileView } from "../../types/contract";
import type { DesignedComposition, Device, DesignEditProps } from "../../types/design";
import { made, type Starter } from "./make";
import { PREVIEW_FILES, PREVIEWED } from "./pictures";

/** The window it is drawn for. */
const WIDTH = 1280;
const HEIGHT = 1600;
/** The site's header and footer are not part of it. */
const ALONE = ".canvas-shell{display:none!important}html,body{overflow:hidden!important}";
const NO_TEXT: TextRules = { marks: { strong: false, emphasis: false, code: false }, links: { schemes: [], relative: false } };

function dress(inside: Document, doc: DesignDocument, devices: readonly Device[]): void {
  inside.adoptedStyleSheets = [];
  new LiveLooks(new LiveSheet(inside), devices).update(doc);
  new LiveSheet(inside).set("alone", ALONE);
}

export interface PictureSettings {
  canvas: DesignEditProps["canvas"];
  devices: DesignEditProps["site_styles"]["devices"];
  language: string;
  rightToLeft: boolean;
}

export function StarterPicture({ starter, words, settings }: { starter: Starter; words: Translate; settings: PictureSettings }) {
  const value = (): DesignedComposition => {
    let at = 0;
    return made(starter, () => `p${(at += 1)}`, PREVIEWED, words, starter.page?.hide_title === true);
  };
  return <Picture name={starter.name} whole={starter.page !== undefined} value={value} files={PREVIEW_FILES} settings={settings} />;
}

interface PictureProps {
  name: string;
  /** All of a page: cut off by its place, and not as high as it is. */
  whole: boolean;
  value: () => DesignedComposition;
  /** The files it shows, by id. */
  files: Readonly<Record<string, FileView>>;
  settings: PictureSettings;
}

export function Picture(props: PictureProps) {
  const box = useRef<HTMLSpanElement>(null);
  const [near, setNear] = useState(() => typeof IntersectionObserver === "undefined");
  useEffect(() => {
    if (near || box.current === null) {
      return;
    }
    const watch = new IntersectionObserver(
      (entries) => {
        if (entries.some(({ isIntersecting }) => isIntersecting)) {
          setNear(true);
        }
      },
      { rootMargin: "200px" },
    );
    watch.observe(box.current);
    return () => { watch.disconnect(); };
  }, [near]);
  return (
    <span ref={box} className={props.whole ? "starter-picture starter-picture--page" : "starter-picture"} aria-hidden="true">
      {near && <Drawn {...props} box={box} />}
    </span>
  );
}

function Drawn({ name, whole, value, files: shown, settings: { canvas, devices, language, rightToLeft }, box }: PictureProps & { box: React.RefObject<HTMLSpanElement | null> }) {
  const messages = useMessages();
  const [frame, setFrame] = useState<HTMLIFrameElement | null>(null);
  const [body, setBody] = useState<HTMLElement | null>(null);
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const [{ store, actions }] = useState(() => {
    const drawn = new DesignStore(value());
    return { store: drawn, actions: new DesignActions(drawn, (id, args) => messages.format(id, args)) };
  });
  const files = useMemo(() => new CanvasFiles(shown, devices), [shown, devices]);

  useLayoutEffect(() => {
    const inside = frame?.contentDocument ?? null;
    if (inside === null || body === null) {
      return;
    }
    dress(inside, store.doc, devices);
  }, [frame, body, devices, store]);

  // As wide as its place; a section is as high as it is, a page is cut off by its place.
  useLayoutEffect(() => {
    const around = box.current;
    if (around === null || frame === null) {
      return;
    }
    const place = () => {
      const scale = around.clientWidth / WIDTH;
      frame.style.setProperty("transform", `scale(${scale})`);
      if (!whole && root !== null && root.offsetHeight > 0) {
        frame.style.setProperty("height", `${root.offsetHeight}px`);
        around.style.setProperty("height", `${Math.round(root.offsetHeight * scale)}px`);
      }
    };
    frame.style.setProperty("width", `${WIDTH}px`);
    frame.style.setProperty("height", `${HEIGHT}px`);
    place();
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const outside = new ResizeObserver(place);
    outside.observe(around);
    const view = root?.ownerDocument.defaultView;
    const within = view == null || root === null ? null : new view.ResizeObserver(place);
    if (root !== null) {
      within?.observe(root);
    }
    return () => {
      outside.disconnect();
      within?.disconnect();
    };
  }, [box, frame, root, whole]);

  return (
    <>
    <iframe
      ref={setFrame}
      // It is a picture: the button round it has the name.
      title={name}
      tabIndex={-1}
      inert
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
          <DesignStoreProvider value={store}>
            <DesignActionsProvider value={actions}>
              <CanvasFilesProvider value={files}>
                <div className="canvas-page">
                  <Shell canvas={canvas} title="" field="" page={{ frame: "full_width", hide_title: true, to_top: "none" }}>
                    <div className="composition composition--designed" ref={setRoot}>
                      <SlotParts ids={store.doc.top} draw={RealPart} rules={NO_TEXT} />
                    </div>
                  </Shell>
                </div>
              </CanvasFilesProvider>
            </DesignActionsProvider>
          </DesignStoreProvider>,
          body,
        )}
    </>
  );
}
