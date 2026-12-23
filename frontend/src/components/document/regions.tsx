import { usePage } from "@inertiajs/react";
import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode, type SubmitEvent } from "react";
import { createPortal } from "react-dom";
import { xsrfToken, XSRF_HEADER } from "../../lib/xsrf";
import { Notice } from "../display";
import { TOKEN_FIELD } from "./ChallengeField";
import { DocumentContext, useDocument, useWord } from "./context";
import { destination, isRecord, text, whole, type Untrusted } from "./values";

interface Regions {
  /** What each region shows now, where it is not what the document said. */
  shown: ReadonlyMap<string, unknown>;
  replace: (id: string, body: unknown) => void;
}

const RegionsContext = createContext<Regions>({ shown: new Map(), replace: () => undefined });

/** Keeps the regions of one document. A new document starts anew. */
export function RegionsOf({ document, children }: { document: unknown; children: ReactNode }) {
  const [state, setState] = useState<{ of: unknown; shown: ReadonlyMap<string, unknown> }>({ of: document, shown: new Map() });
  const shown = useMemo(() => (state.of === document ? state.shown : new Map<string, unknown>()), [state, document]);
  const replace = useCallback(
    (id: string, body: unknown) => {
      setState((before) => ({ of: document, shown: new Map(before.of === document ? before.shown : []).set(id, body) }));
    },
    [document],
  );
  const regions = useMemo(() => ({ shown, replace }), [shown, replace]);
  return <RegionsContext value={regions}>{children}</RegionsContext>;
}

/**
 * Said with every request for part of a page that is open: none is a page view. A `refresh` nobody
 * asked for either: it renews no session, takes no message and has a limit of its own.
 */
const REGION_HEADER = "X-Corlith-Region";

type Answer = { body: unknown } | { errors: string[] } | { leave: string };

/**
 * Ask the site for a page of the plugin the way the app does, and take the document out of it.
 * Fails when the answer is anything else, and for a `refresh` when it is a refusal: what is shown is
 * better than that.
 */
export async function ask(url: string, version: string, why: "refresh" | "answer", init: RequestInit = {}): Promise<Answer> {
  const token = xsrfToken();
  const response = await fetch(url, {
    ...init,
    credentials: "same-origin",
    headers: {
      Accept: "text/html, application/xhtml+xml",
      "X-Requested-With": "XMLHttpRequest",
      "X-Inertia": "true",
      "X-Inertia-Version": version,
      [REGION_HEADER]: why,
      ...(token === null || init.method === undefined ? {} : { [XSRF_HEADER]: token }),
    },
  });
  const elsewhere = response.headers.get("X-Inertia-Location");
  if (elsewhere !== null) {
    return { leave: elsewhere };
  }
  if (why === "refresh" && !response.ok) {
    throw new Error("the region was not refreshed");
  }
  const page: unknown = await response.json();
  const props = isRecord(page) && isRecord(page.props) ? page.props : {};
  const errors = isRecord(props.errors) ? Object.values(props.errors).flatMap((each) => (Array.isArray(each) ? each.map(text) : [text(each)])) : [];
  if (errors.length > 0) {
    return { errors };
  }
  if (!isRecord(props.document)) {
    throw new Error("the answer holds no document");
  }
  return { body: props.document.body };
}

/** A part of the page that can change in place. What changes is announced. */
export function RegionView({ node, draw }: { node: Untrusted; draw: (nodes: unknown) => ReactNode }) {
  const { shown, replace } = useContext(RegionsContext);
  const { pluginId } = useDocument();
  const version = usePage().version ?? "";
  const ref = useRef<HTMLDivElement>(null);
  const id = text(node.id);
  const refresh = isRecord(node.refresh) ? node.refresh : null;
  const target = refresh === null ? null : destination(pluginId, refresh.href);
  const href = target?.host === null ? target.href : null;
  const seconds = whole(refresh?.seconds, 10, 3600);
  useEffect(() => {
    if (href === null) {
      return undefined;
    }
    let ended = false;
    const timer = setInterval(() => {
      // Never under the reader's hands, nor for a page nobody looks at.
      if (document.visibilityState !== "visible" || ref.current?.contains(document.activeElement) === true) {
        return;
      }
      ask(href, version, "refresh")
        .then((answer) => {
          if (!ended && "body" in answer) {
            replace(id, answer.body);
          }
        })
        // What is shown stays; it is asked for again in a while.
        .catch(() => undefined);
    }, seconds * 1000);
    return () => {
      ended = true;
      clearInterval(timer);
    };
  }, [href, seconds, id, version, replace]);
  return (
    <div ref={ref} className="ui-region" aria-live="polite">
      {draw(shown.has(id) ? shown.get(id) : node.children)}
    </div>
  );
}

/**
 * Forms and buttons whose answer takes the place of a region. Without scripts, and for whatever
 * leads to another site, they work as they do anywhere else.
 */
export function UpdatesView({ node, children }: { node: Untrusted; children: ReactNode }) {
  const word = useWord();
  const { replace } = useContext(RegionsContext);
  const version = usePage().version ?? "";
  const outer = useDocument();
  const context = useMemo(() => ({ ...outer, inPlace: true }), [outer]);
  const [busy, setBusy] = useState(false);
  const [problems, setProblems] = useState<string[]>([]);
  // The form that was sent: what is wrong with it is said there, where the person looks.
  const [sent, setSent] = useState<HTMLFormElement | null>(null);
  const said = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (problems.length > 0) {
      said.current?.focus();
    }
  }, [problems]);
  const region = text(node.region);
  const run = (url: string, form: HTMLFormElement | null, init?: RequestInit) => {
    if (busy) {
      return;
    }
    setSent(form);
    setBusy(true);
    setProblems([]);
    ask(url, version, "answer", init)
      .then((answer) => {
        if ("leave" in answer) {
          window.location.assign(answer.leave);
        } else if ("errors" in answer) {
          setProblems(answer.errors);
        } else {
          replace(region, answer.body);
        }
      })
      .catch(() => {
        setProblems([word("update-failed")]);
      })
      .finally(() => {
        setBusy(false);
      });
  };
  const onSubmit = (event: SubmitEvent<HTMLElement>) => {
    const form = event.target;
    // A form of several steps stops its own event until the last one.
    // One with a challenge needs a new one after every answer, so its answer is a page of its own.
    if (!(form instanceof HTMLFormElement) || event.isDefaultPrevented() || form.elements.namedItem(TOKEN_FIELD) !== null) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    const submitter = event.nativeEvent instanceof globalThis.SubmitEvent ? event.nativeEvent.submitter : null;
    const data = new FormData(form, submitter);
    const url = submitter?.getAttribute("formaction") ?? form.getAttribute("action") ?? "";
    const plain = new URLSearchParams();
    for (const [name, value] of data) {
      if (typeof value === "string") {
        plain.append(name, value);
      }
    }
    if (form.method === "get") {
      run(`${url.split("?")[0] ?? url}?${plain.toString()}`, form);
    } else {
      run(url, form, { method: "POST", body: form.enctype === "multipart/form-data" ? data : plain });
    }
  };
  const onClick = (event: MouseEvent<HTMLElement>) => {
    const link = event.target instanceof Element ? event.target.closest("a.btn") : null;
    // The way back from a question is a page, not an answer for the region.
    if (link instanceof HTMLAnchorElement && link.closest(".ui-confirm") === null && link.origin === window.location.origin && !link.hasAttribute("download") && !event.metaKey && !event.ctrlKey && !event.shiftKey) {
      event.preventDefault();
      event.stopPropagation();
      run(link.href, null);
    }
  };
  const problem = (
    <div ref={said} role="alert" tabIndex={-1} className="ui-form__summary">
      {problems.length > 0 && (
        <Notice level="error">
          {problems.map((each, index) => (
            <p key={index}>{each}</p>
          ))}
        </Notice>
      )}
    </div>
  );
  return (
    // The controls inside are what is operated; this only hears of it.
     
    <div className="ui-updates" aria-busy={busy} onSubmit={onSubmit} onClickCapture={onClick}>
      <DocumentContext value={context}>{children}</DocumentContext>
      {sent?.isConnected === true ? createPortal(problem, sent) : problem}
    </div>
  );
}

/**
 * The confirmation of a form, on a page of its own or in a region. The focus goes to it, unless the
 * visitor is typing somewhere or the package left the focus where it was.
 */
export function AnswerView({ node, children }: { node: Untrusted; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const focus = node.focus !== false;
  useEffect(() => {
    if (focus && document.activeElement?.matches("input, textarea, select") !== true) {
      ref.current?.focus();
    }
  }, [focus]);
  return (
    <div ref={ref} className="ui-answer" role={focus ? "group" : "status"} tabIndex={focus ? -1 : undefined}>
      {children}
    </div>
  );
}
