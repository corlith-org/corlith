/**
 * The smallest editor that asks everything of the canvas the Page Designer will: a panel on each
 * side of a frame React fills, the public page's own components in it, live styles from the
 * canvas's compiler, text edited in place, dragging over the frame's edge, and the keyboard.
 */
import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { createRoot } from "react-dom/client";
import { CompositionView } from "../../src/components/CompositionView";
import { RunEditor } from "../../src/components/RunEditor";
import { MessagesProvider } from "../../src/hooks/useMessages";
import { compilePart, TABLE } from "../../src/design/compile/compile";
import { plainText, selectionIn } from "../../src/lib/composition";
import { Messages, type CatalogueData } from "../../src/lib/messages";
import catalogue from "../../src/test/catalogues/en.admin.json";
import type { Run, ShownPart } from "../../src/types/contract";
import { FRAME_DOCUMENT, linkSheets, LiveSheet, partAt, toEditor } from "./canvas";
import "../../src/styles/tokens.css";
import "../../src/styles/app.css";

interface TextPart {
  id: string;
  kind: "heading" | "paragraph";
  runs: Run[];
}

const PARTS: TextPart[] = [
  { id: "h1", kind: "heading", runs: [{ text: "Fresh bread, daily" }] },
  { id: "p1", kind: "paragraph", runs: [{ text: "Baked " }, { text: "every morning", marks: ["strong"] }, { text: " in " }, { text: "our shop", link: "/shop" }, { text: "." }] },
  { id: "p2", kind: "paragraph", runs: [{ text: "Closed on Mondays." }] },
];
const RULES = { marks: { strong: true, emphasis: true, code: true }, links: { schemes: ["https"], relative: true } };
const REGIONS = ["parts", "canvas", "settings"] as const;

function shown(part: TextPart): ShownPart {
  return part.kind === "heading" ? { part: "heading", level: 2, runs: part.runs } : { part: "paragraph", runs: part.runs };
}

function Canvas({ frame, width, scale, onReady, children }: { frame: React.RefObject<HTMLIFrameElement | null>; width: number; scale: number; onReady: (doc: Document) => void; children: ReactNode }) {
  const [root, setRoot] = useState<HTMLElement | null>(null);
  useEffect(() => {
    // Sizes go through the style object: a style attribute would be refused.
    frame.current?.style.setProperty("width", `${width}px`);
    frame.current?.style.setProperty("height", "600px");
    frame.current?.style.setProperty("border", "0");
    frame.current?.style.setProperty("transform", `scale(${scale})`);
    frame.current?.style.setProperty("transform-origin", "0 0");
  }, [frame, width, scale]);
  return (
    <>
      <iframe
        ref={frame}
        title="Page canvas"
        srcDoc={FRAME_DOCUMENT}
        onLoad={(event) => {
          const doc = event.currentTarget.contentDocument;
          if (doc !== null) {
            doc.documentElement.lang = "en";
            onReady(doc);
            setRoot(doc.body);
          }
        }}
      />
      {root !== null && createPortal(children, root)}
    </>
  );
}

function Editor() {
  const query = new URLSearchParams(window.location.search);
  const scale = Number(query.get("scale") ?? "1");
  const [parts, setParts] = useState(PARTS);
  const [selected, setSelected] = useState("h1");
  const [editing, setEditing] = useState<string | null>(null);
  const [width, setWidth] = useState(1100);
  const [padding, setPadding] = useState(0);
  const [said, setSaid] = useState("");
  const [drag, setDrag] = useState<{ id: string | null; over: string | null; outside: boolean } | null>(null);
  const frame = useRef<HTMLIFrameElement>(null);
  const live = useRef<LiveSheet | null>(null);
  const editor = useRef<HTMLDivElement>(null);

  const look = compilePart(
    { styles: { self: { base: { padding: [{ length: padding * 1000, unit: "px" }], background: [{ colour: { token: "surface" } }] }, at: { phone: { text_align: "centre" } }, hover: { text_colour: { hex: "#0e5a63" } } } } },
    TABLE.devices,
  ).self;
  const drawLook = () => {
    if (look !== undefined) {
      live.current?.set("look", look.css.replaceAll(`.${look.name}`, ".live-look"));
    }
  };
  useEffect(drawLook);

  const inCanvas = (id: string) => frame.current?.contentDocument?.querySelector<HTMLElement>(`[data-part="${id}"]`);
  const choose = (id: string, focus = true) => {
    setSelected(id);
    const index = parts.findIndex((part) => part.id === id);
    setSaid(`${parts[index]?.kind ?? ""}, ${index + 1} of ${parts.length}`);
    if (focus) {
      inCanvas(id)?.focus();
    }
  };

  const enter = (region: (typeof REGIONS)[number]) => {
    if (region === "canvas") {
      inCanvas(selected)?.focus();
    } else {
      editor.current?.querySelector<HTMLElement>(`[data-region="${region}"] button, [data-region="${region}"] input`)?.focus();
    }
  };

  // Keys pressed in the frame arrive here too: React's events follow the component tree.
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "F6") {
      return;
    }
    event.preventDefault();
    const here = event.target as Element;
    const region = here.ownerDocument === document ? here.closest("[data-region]")?.getAttribute("data-region") : "canvas";
    const at = REGIONS.findIndex((name) => name === region);
    enter(REGIONS[(at + (event.shiftKey ? REGIONS.length - 1 : 1)) % REGIONS.length] ?? "canvas");
  };

  const onCanvasKeyDown = (event: KeyboardEvent) => {
    if (editing !== null) {
      if (event.key === "Escape") {
        setEditing(null);
        inCanvas(editing)?.focus();
      }
      return;
    }
    if (event.key === "Tab") {
      // One stop: whatever could take focus inside the page is passed over.
      event.preventDefault();
      enter(event.shiftKey ? "parts" : "settings");
      return;
    }
    const index = parts.findIndex((part) => part.id === selected);
    const next = event.key === "ArrowDown" ? parts[index + 1] : event.key === "ArrowUp" ? parts[index - 1] : undefined;
    if (next !== undefined) {
      event.preventDefault();
      choose(next.id);
    } else if (event.key === "Enter") {
      event.preventDefault();
      setEditing(selected);
    }
  };
  useEffect(() => {
    if (editing !== null) {
      frame.current?.contentDocument?.getElementById(`text-${editing}`)?.focus();
    }
  }, [editing]);

  // Dragging: the pressed element keeps the pointer, whichever document the pointer is over.
  const onPointerDown = (id: string | null) => (event: PointerEvent<HTMLElement>) => {
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag({ id, over: null, outside: false });
  };
  const onPointerMove = (event: PointerEvent<HTMLElement>) => {
    if (drag === null || frame.current === null) {
      return;
    }
    const point = toEditor(event, event.currentTarget, frame.current, scale);
    const box = frame.current.getBoundingClientRect();
    setDrag({ ...drag, over: partAt(point, frame.current, scale), outside: point.x < box.left || point.x >= box.right });
  };
  const onPointerUp = () => {
    if (drag === null) {
      return;
    }
    setDrag(null);
    if (drag.outside && drag.id !== null) {
      setParts(parts.filter((part) => part.id !== drag.id));
      return;
    }
    if (drag.over === null || drag.over === drag.id) {
      return;
    }
    const moved: TextPart = parts.find((part) => part.id === drag.id) ?? { id: "new", kind: "heading", runs: [{ text: "New heading" }] };
    const rest = parts.filter((part) => part.id !== moved.id);
    const after = rest.findIndex((part) => part.id === drag.over) + 1;
    setParts([...rest.slice(0, after), moved, ...rest.slice(after)]);
  };
  const dragging = { onPointerMove, onPointerUp };

  return (
    <div ref={editor} className="proof" onKeyDown={onKeyDown} role="presentation">
      <section data-region="parts" aria-label="Add">
        <button type="button" onPointerDown={onPointerDown(null)} {...dragging}>
          Heading
        </button>
      </section>
      <section data-region="settings" aria-label="Settings">
        <label>
          Inner space
          <input
            type="range"
            min={0}
            max={80}
            value={padding}
            onChange={(event) => {
              setPadding(Number(event.target.value));
            }}
          />
        </label>
        <button
          type="button"
          onClick={() => {
            setWidth(390);
          }}
        >
          Phone
        </button>
        <button
          type="button"
          onClick={() => {
            const text = editing === null ? null : frame.current?.contentDocument?.getElementById(`text-${editing}`);
            setSaid(JSON.stringify(text === null || text === undefined ? null : selectionIn(text)));
          }}
        >
          Say selection
        </button>
      </section>
      <Canvas
        frame={frame}
        width={width}
        scale={scale}
        onReady={(doc) => {
          linkSheets(doc, document.querySelector<HTMLLinkElement>("link[rel=stylesheet]")?.href ?? "", ["/tokens.css", "/theme.css", "/design.css"]);
          live.current = new LiveSheet(doc);
          // Over the page, never in its flow: a handle that moved the text on the first press
          // would put the second press of a double click somewhere else.
          live.current.set("handles", "[data-part]{position:relative}.canvas-move{position:absolute;inset-block-end:0;inset-inline-end:0}");
          drawLook();
        }}
      >
        <div
          className="corlith-site corlith-themed"
          role="presentation"
          onKeyDown={onCanvasKeyDown}
          onClickCapture={(event) => {
            // Links and forms do nothing here; a click selects.
            const target = event.target as Element;
            if (editing === null) {
              event.preventDefault();
              event.stopPropagation();
            }
            const id = target.closest("[data-part]")?.getAttribute("data-part");
            if (id !== null && id !== undefined && id !== editing) {
              setEditing(null);
              choose(id);
            }
          }}
          onDoubleClick={(event) => {
            const id = (event.target as Element).closest("[data-part]")?.getAttribute("data-part");
            if (id !== null && id !== undefined) {
              setEditing(id);
            }
          }}
          onFocusCapture={(event) => {
            // Tab from a panel may land on a link of the page: the selected part takes it.
            if (editing === null && !event.target.hasAttribute("data-part")) {
              inCanvas(selected)?.focus();
            }
          }}
        >
          <header className="site-header">
            <a href="/">Bakery</a>
          </header>
          {parts.map((part) => {
            const label = part.kind === "heading" ? "Heading" : "Paragraph";
            return (
              <div
                key={part.id}
                data-part={part.id}
                role="group"
                aria-label={`${label}: ${plainText(part.runs)}`}
                aria-current={part.id === selected ? "true" : undefined}
                tabIndex={part.id === selected ? 0 : -1}
                className={part.id === "p1" ? "live-look" : part.id === "p2" ? (query.get("look") ?? undefined) : undefined}
              >
                {part.id === selected && editing === null && (
                  <button type="button" className="canvas-move" tabIndex={-1} onPointerDown={onPointerDown(part.id)} {...dragging}>
                    Move
                  </button>
                )}
                {part.id === editing ? (
                  <RunEditor
                    id={`text-${part.id}`}
                    label={`${label} text`}
                    runs={part.runs}
                    rules={RULES}
                    onChange={(runs) => {
                      setParts((now) => now.map((entry) => (entry.id === part.id ? { ...entry, runs } : entry)));
                    }}
                  />
                ) : (
                  <CompositionView parts={[shown(part)]} context={{ markup: {}, urls: {}, media: {} }} leaf={() => null} />
                )}
              </div>
            );
          })}
        </div>
      </Canvas>
      <p role="status">{said}</p>
      <div data-testid="drag">{drag === null ? "" : JSON.stringify(drag)}</div>
      <div data-testid="document">{JSON.stringify(parts.map((part) => [part.id, part.runs]))}</div>
    </div>
  );
}

const root = document.getElementById("app");
if (root !== null) {
  createRoot(root).render(
    <MessagesProvider messages={new Messages(catalogue as unknown as CatalogueData)}>
      <Editor />
    </MessagesProvider>,
  );
}
