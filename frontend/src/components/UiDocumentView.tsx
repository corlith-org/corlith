import { createElement, Suspense, useMemo, type ComponentProps, type ReactNode } from "react";
import { useMessages } from "../hooks/useMessages";
import { useShared } from "../hooks/useShared";
import { errorList } from "../lib/errors";
import type { UiDocument } from "../types/ui-document";
import { Badge, Notice, type NoticeLevel, type Tone } from "./display";
import { CalendarView } from "./document/CalendarView";
import { ChartView } from "./document/ChartView";
import { DocumentContext, useDocument, useWord, wordOf, type ItemPicker, type Words } from "./document/context";
import "./document/document.css";
import { ConfirmView, FORM_ERROR_FIELD, FormView } from "./document/FormView";
import { GridView } from "./document/GridView";
import { AudioView, MapView, PdfView } from "./document/larger";
import { compare, countdown, floating, slides } from "./document/late";
import { GalleryView, ImageView, VideoView } from "./document/media";
import { BarView, PopupView } from "./document/over";
import { Said } from "./document/moment";
import { IconView } from "./document/icon";
import { LinksView } from "./document/links";
import { PersonView } from "./document/person";
import { PluginLink } from "./document/PluginLink";
import { QuoteView } from "./document/quote";
import { AnswerView, RegionsOf, RegionView, UpdatesView } from "./document/regions";
import { ScheduleView } from "./document/ScheduleView";
import { CopyView, ProgressView, RatingView, TabsView, type Panel } from "./document/small";
import { ThreadView } from "./document/thread";
import { TableView } from "./document/TableView";
import { isRecord, list, number, records, text, type Untrusted } from "./document/values";
import { FormattedText, isSafeHtml } from "./FormattedText";
import { useChunk } from "./parts/basic/chunk";

export { prepareDocuments } from "./document/late";

export { FORM_ERROR_FIELD } from "./document/FormView";

/** `UI_VERSION` of the plugin SDK: the only document format this renderer knows. */
export const UI_VERSION = 1;
/** `MAX_DEPTH` of the plugin SDK: sections nested deeper are not rendered. */
export const MAX_DEPTH = 8;

const LEVELS: readonly NoticeLevel[] = ["info", "success", "warning", "error"];
const noticeLevel = (value: unknown): NoticeLevel => LEVELS.find((level) => level === value) ?? "info";
const TONES: Readonly<Record<NoticeLevel, Tone>> = { info: "info", success: "success", warning: "warning", error: "danger" };

const HEADINGS = ["h2", "h3", "h4", "h5", "h6"] as const;

/**
 * Document heading levels are 1–6; the page title is the page's only `<h1>`, so every level
 * is shifted down by one (1 → h2, …, 5 and 6 → h6), and further inside a titled piece.
 */
function headingTag(level: unknown, base: number): (typeof HEADINGS)[number] {
  const wanted = Math.trunc(number(level) ?? 1) - 1 + base;
  return HEADINGS[Math.min(6, Math.max(base, wanted)) - 2] ?? "h2";
}

function Heading({ level, children }: { level: unknown; children: string }) {
  const { level: base } = useDocument();
  return createElement(headingTag(level, base), null, children);
}

/** What only some documents have. Pages have the chunk before they are drawn (`prepareDocuments`); an answer that comes later waits for it. */
function Slides(props: ComponentProps<NonNullable<typeof slides.loaded>["SlidesView"]>) {
  const { SlidesView } = useChunk(slides);
  return <SlidesView {...props} />;
}

function Compare(props: ComponentProps<NonNullable<typeof compare.loaded>["CompareView"]>) {
  const { CompareView } = useChunk(compare);
  return <CompareView {...props} />;
}

function Countdown(props: ComponentProps<NonNullable<typeof countdown.loaded>["CountdownView"]>) {
  const { CountdownView } = useChunk(countdown);
  return <CountdownView {...props} />;
}

function Floating(props: ComponentProps<NonNullable<typeof floating.loaded>["FloatingView"]>) {
  const { FloatingView } = useChunk(floating);
  return <FloatingView {...props} />;
}

const late = (shown: ReactNode) => <Suspense fallback={null}>{shown}</Suspense>;

function Nodes({ nodes, depth }: { nodes: unknown; depth: number }) {
  if (depth > MAX_DEPTH) {
    return null;
  }
  return (
    <>
      {list(nodes).map((node, index) => (
        // Document nodes have no ids; their position in the (static) document is their identity.
        <NodeView key={index} node={node} depth={depth} />
      ))}
    </>
  );
}

function Tabs({ tabs, depth }: { tabs: Untrusted[]; depth: number }) {
  const heading = headingTag(2, useDocument().level);
  const panels: Panel[] = tabs.map((tab) => ({ title: text(tab.title), content: <Nodes nodes={tab.children} depth={depth + 1} /> }));
  return panels.length === 0 ? null : <TabsView panels={panels} heading={heading} />;
}

function PagesView({ node }: { node: Untrusted }) {
  const word = useWord();
  const page = number(node.page) ?? 1;
  const pages = number(node.pages);
  return (
    <nav className="pagination" aria-label={word("pages")}>
      <p className="pagination__summary">{pages === undefined ? word("page", { page }) : word("page-of", { page, pages })}</p>
      <ul className="pagination__links">
        {typeof node.previous === "string" && (
          <li>
            <PluginLink href={node.previous} className="btn btn--secondary">
              {word("page-previous")}
            </PluginLink>
          </li>
        )}
        {typeof node.next === "string" && (
          <li>
            <PluginLink href={node.next} className="btn btn--secondary">
              {word("page-next")}
            </PluginLink>
          </li>
        )}
      </ul>
    </nav>
  );
}

/** Another package's piece, filled in by the host; what it links to and sends is that package's. */
function OtherPiece({ node }: { node: Untrusted }) {
  const outer = useDocument();
  const plugin = text(node.plugin);
  if (plugin === "") {
    return null;
  }
  const body = isRecord(node.document) ? node.document.body : [{ type: "list", items: node.items }];
  return (
    <DocumentContext value={{ ...outer, pluginId: plugin }}>
      <div className="ui-piece" data-plugin={plugin}>
        <Nodes nodes={body} depth={1} />
      </div>
    </DocumentContext>
  );
}

const BUTTONS = ["primary", "secondary", "danger"] as const;

function NodeView({ node, depth }: { node: unknown; depth: number }): ReactNode {
  const word = useWord();
  if (!isRecord(node)) {
    return null;
  }
  switch (node.type) {
    case "heading":
      return <Heading level={node.level}>{text(node.text)}</Heading>;
    case "text":
      return <p className="prewrap">{text(node.text)}</p>;
    case "rich_text":
      return isSafeHtml(node.html) ? <FormattedText html={node.html} /> : <p className="prewrap">{text(node.text)}</p>;
    case "key_value":
      return (
        <dl className="key-value">
          {records(node.items).map((item, index) => (
            <div key={index} className="key-value__item">
              <dt>{text(item.key)}</dt>
              <dd>
                <Said words={text(item.value)} />
              </dd>
            </div>
          ))}
        </dl>
      );
    case "table":
      return <TableView node={node} />;
    case "notice":
      return <Notice level={noticeLevel(node.level)}>{text(node.text)}</Notice>;
    case "badge":
      return (
        <p className="ui-badge">
          <Badge tone={TONES[noticeLevel(node.level)]}>{text(node.text)}</Badge>
        </p>
      );
    case "link":
      return (
        <p>
          <PluginLink href={node.href}>{text(node.text)}</PluginLink>
        </p>
      );
    case "button":
      return (
        <p className="ui-action">
          <PluginLink href={node.href} className={`btn btn--${BUTTONS.find((style) => style === node.style) ?? "primary"}`}>
            {text(node.text)}
          </PluginLink>
        </p>
      );
    case "icon":
      return <IconView node={node} />;
    case "links":
      return <LinksView node={node} />;
    case "map_link":
      return (
        <address className="ui-place">
          <strong>{text(node.text)}</strong>
          <span className="prewrap">{text(node.address)}</span>
          <PluginLink href={node.href}>
            {word("map")}
            <span className="visually-hidden">: {text(node.text)}</span>
          </PluginLink>
        </address>
      );
    case "image":
      return <ImageView node={node} />;
    case "gallery":
      return <GalleryView node={node} />;
    case "video":
      return <VideoView node={node} />;
    case "rating":
      return <RatingView node={node} />;
    case "quote":
      return <QuoteView node={node} />;
    case "person":
      return <PersonView node={node} />;
    case "thread":
      return <ThreadView node={node} draw={(nodes) => <Nodes nodes={nodes} depth={depth + 1} />} />;
    case "progress":
      return <ProgressView node={node} />;
    case "countdown":
      return late(<Countdown node={node} />);
    case "copy":
      return <CopyView node={node} />;
    case "chart":
      return <ChartView node={node} />;
    case "calendar":
      return <CalendarView node={node} />;
    case "list": {
      const items = records(node.items).map((item, index) => (
        <li key={index}>
          {item.href === undefined ? (
            text(item.text)
          ) : (
            <PluginLink href={item.href} current={item.current === true}>
              {text(item.text)}
            </PluginLink>
          )}
        </li>
      ));
      if (node.style === "row") {
        return (
          <nav className="ui-sections" aria-label={text(node.label)}>
            <ul>{items}</ul>
          </nav>
        );
      }
      return node.ordered === true ? <ol className="ui-list">{items}</ol> : <ul className="ui-list">{items}</ul>;
    }
    case "empty":
      return (
        <div className="ui-empty">
          <p className="ui-empty__title">{text(node.title)}</p>
          {text(node.text) !== "" && <p>{text(node.text)}</p>}
          {isRecord(node.link) && (
            <p>
              <PluginLink href={node.link.href}>{text(node.link.text)}</PluginLink>
            </p>
          )}
        </div>
      );
    case "pagination":
      return <PagesView node={node} />;
    case "form":
      return <FormView node={node} />;
    case "confirm":
      return <ConfirmView node={node} />;
    case "section": {
      const title = text(node.title);
      return (
        <section className="ui-section">
          {title !== "" && <Heading level={1}>{title}</Heading>}
          <Nodes nodes={node.children} depth={depth + 1} />
        </section>
      );
    }
    case "columns": {
      const columns = list(node.columns).slice(0, 4);
      return (
        <div className={`ui-columns ui-columns--${String(columns.length)}`}>
          {columns.map((column, index) => (
            <div key={index} className="ui-columns__column">
              <Nodes nodes={column} depth={depth + 1} />
            </div>
          ))}
        </div>
      );
    }
    case "tabs":
      return <Tabs tabs={records(node.tabs)} depth={depth} />;
    case "accordion":
      return (
        <div className="ui-accordion">
          {records(node.items).map((item, index) => (
            <details key={index} className="ui-panel">
              <summary>{text(item.title)}</summary>
              <div className="ui-panel__body">
                <Nodes nodes={item.children} depth={depth + 1} />
              </div>
            </details>
          ))}
        </div>
      );
    case "steps":
      return (
        <ol className="ui-steps">
          {records(node.steps).map((step, index) => (
            <li key={index}>
              <p className="ui-steps__title">{text(step.title)}</p>
              <Nodes nodes={step.children} depth={depth + 1} />
            </li>
          ))}
        </ol>
      );
    case "popup":
      return (
        <PopupView node={node}>
          <Nodes nodes={node.children} depth={depth + 1} />
        </PopupView>
      );
    case "bar":
      return (
        <BarView node={node}>
          <Nodes nodes={node.children} depth={depth + 1} />
        </BarView>
      );
    case "slides":
      return late(<Slides node={node} draw={(nodes) => <Nodes nodes={nodes} depth={depth + 1} />} />);
    case "pdf":
      return <PdfView node={node} />;
    case "audio":
      return <AudioView node={node} />;
    case "compare":
      return late(<Compare node={node} />);
    case "map":
      return <MapView node={node} />;
    case "floating":
      return late(
        <Floating node={node}>
          <Nodes nodes={node.children} depth={depth + 1} />
        </Floating>,
      );
    case "schedule":
      return <ScheduleView node={node} />;
    case "grid":
      return <GridView node={node} />;
    case "pictures":
      return <GalleryView node={node} />;
    case "region":
      return <RegionView node={node} draw={(nodes) => <Nodes nodes={nodes} depth={depth + 1} />} />;
    case "updates":
      return (
        <UpdatesView node={node}>
          <Nodes nodes={node.children} depth={depth + 1} />
        </UpdatesView>
      );
    case "answer":
      return (
        <AnswerView node={node}>
          <Nodes nodes={node.children} depth={depth + 1} />
        </AnswerView>
      );
    case "piece":
      return <OtherPiece node={node} />;
    default:
      // Unknown node types (e.g. from a newer document version) render nothing.
      return null;
  }
}

export interface UiDocumentViewProps {
  pluginId: string;
  document: UiDocument;
  /** Drawn in the administration: forms and links go through the app. */
  admin?: boolean;
  itemPicker?: ItemPicker;
  /** The heading level of the document's first level (3 below a piece's own title). */
  level?: number;
}

const NO_WORDS: Words = {};

/**
 * Why nothing came of a button in the administration, where no form is there to say it: the
 * host's refusal ("try again in a few seconds") is kept under the name of a form's own error.
 */
function Refused({ body }: { body: unknown }) {
  const { errors, old } = useShared();
  const refusals = errorList(errors, FORM_ERROR_FIELD);
  const ofForm = isRecord(old) && typeof old._form === "string";
  // Quotes in anybody's words are escaped: only a node is written like this.
  if (refusals.length === 0 || ofForm || JSON.stringify(body).includes('"type":"form"')) {
    return null;
  }
  return (
    <Notice level="error">
      {refusals.map((message) => (
        <p key={message}>{message}</p>
      ))}
    </Notice>
  );
}

/** Renders a plugin's declarative UI document (`body` only; the page shows `title`). */
export function UiDocumentView({ pluginId, document, admin = false, level = 2, itemPicker }: UiDocumentViewProps) {
  const { lang } = useMessages();
  const untrusted: unknown = document;
  const words = isRecord(untrusted) && isRecord(untrusted.words) ? (untrusted.words as Words) : NO_WORDS;
  const context = useMemo(() => ({ pluginId, admin, level, words, itemPicker }), [pluginId, admin, level, words, itemPicker]);
  if (!isRecord(untrusted) || untrusted.version !== UI_VERSION) {
    return <Notice level="warning">{wordOf(words, lang)("unsupported")}</Notice>;
  }
  return (
    <DocumentContext value={context}>
      <div className="ui-document">
        {admin && <Refused body={untrusted.body} />}
        <RegionsOf document={document}>
          <Nodes nodes={untrusted.body} depth={1} />
        </RegionsOf>
      </div>
    </DocumentContext>
  );
}
