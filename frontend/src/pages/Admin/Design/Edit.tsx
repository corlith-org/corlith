/**
 * The Page Designer (docs/design/page-designer.md, section 6): a bar, the parts and the structure
 * on one side, the settings on the other, and the page itself between them.
 */
import { Head, router, usePage } from "@inertiajs/react";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { flushSync } from "react-dom";
import { Button } from "../../../components/Button";
import { Badge, Time } from "../../../components/display";
import { ConfirmDialog, Dialog } from "../../../components/Dialog";
import { useMatches } from "../../../components/parts/basic/switch";
import { AddList } from "../../../design/add/AddList";
import { offersOf, type Asking, type Offer } from "../../../design/add/make";
import { AskDialog, type Asked } from "../../../design/add/AskDialog";
import { OfferedProvider } from "../../../design/inspector/PieceFields";
import { AskerProvider } from "../../../design/library/asker";
import { onFilesSeen, remember } from "../../../design/library/pages";
import { PictureDialog, type NewPicture } from "../../../design/add/PictureDialog";
import { Canvas } from "../../../design/canvas/Canvas";
import { RealPart } from "../../../design/canvas/draw";
import "../../../design/canvas/editor.css";
import type { Folds } from "../../../design/controls/Fold";
import "../../../design/controls/controls.css";
import { Inspector } from "../../../design/inspector/Inspector";
import { PageSurroundings } from "../../../design/inspector/PageSurroundings";
import { clipboardEvents, strayClipboard } from "../../../design/clipboard/events";
import { ClipboardDesk } from "../../../design/clipboard/desk";
import { PasteNote } from "../../../design/clipboard/PasteNote";
import "../../../design/prefs/tools.css";
import { Finder, type FinderCommand } from "../../../design/finder/Finder";
import { HistoryPanel } from "../../../design/history/HistoryPanel";
import { siteVersions } from "../../../design/history/revisions";
import { VersionCanvas, type VersionView } from "../../../design/history/VersionCanvas";
import { CanvasFiles, CanvasFilesProvider } from "../../../design/canvas/files";
import { LiveParts, LivePartsProvider } from "../../../design/canvas/live";
import { DesignActions, DesignActionsProvider, useActionsState, useDesignActions, type Region } from "../../../design/move/actions";
import { DropTargets } from "../../../design/move/drag";
import { ActionIcon } from "../../../design/move/icons";
import { COMMAND_KEY, historyKey, isTypedIn } from "../../../design/move/keys";
import { KeysDialog } from "../../../design/move/KeysDialog";
import { MoveDialog } from "../../../design/move/MoveDialog";
import { siteBackend } from "../../../design/save/backend";
import { Saver } from "../../../design/save/saver";
import { restoreCommand } from "../../../design/history/restore";
import { openDocument } from "../../../design/store/document";
import { SaveStatus, SaveTrouble, useSaveState } from "../../../design/save/SaveStatus";
import { siteStylesBackend } from "../../../design/site/backend";
import { LiveSite } from "../../../design/site/LiveSite";
import { SiteStylesPanel } from "../../../design/site/SiteStylesPanel";
import { SiteStore, SiteStoreProvider, useSite, useSiteStore } from "../../../design/site/store";
import { PartMenu, type MenuEntry } from "../../../design/move/PartMenu";
import { accountPlace, PrefsProvider, PrefsStore, usePrefs } from "../../../design/prefs/prefs";
import { PrefsDialog } from "../../../design/prefs/PrefsDialog";
import { useScheme } from "../../../design/prefs/scheme";
import { PageWeight } from "../../../design/problems/PageWeight";
import { ProblemsPanel } from "../../../design/problems/ProblemsPanel";
import { QuickBar, type SmallPanel } from "../../../design/move/QuickBar";
import { weightOf } from "../../../design/problems/rules";
import { useProblems } from "../../../design/problems/watch";
import { StarterDesk } from "../../../design/starters/desk";
import { ExampleList, ExamplesDialog, useExamples, useGoToExample } from "../../../design/starters/ExampleList";
import type { Example } from "../../../design/starters/examples";
import { ownBackend, type Own } from "../../../design/own/backend";
import { OwnDesk } from "../../../design/own/desk";
import { KeepDialog } from "../../../design/own/KeepDialog";
import { OwnList } from "../../../design/own/OwnList";
import { PutPageDialog } from "../../../design/own/PutPageDialog";
import { SectionList } from "../../../design/starters/SectionList";
import { StartDialog } from "../../../design/starters/StartDialog";
import { StarterNote } from "../../../design/starters/StarterNote";
import type { PictureSettings } from "../../../design/starters/StarterPicture";
import "../../../design/starters/starters.css";
import { HiddenParts, HiddenProvider, useHidden, useHiddenParts } from "../../../design/structure/hidden";
import { sayHidden } from "../../../design/structure/marks";
import { StructureList } from "../../../design/structure/StructureList";
import { holdersOf } from "../../../design/store/document";
import { DesignStoreProvider, useDesign, useDesignStore } from "../../../design/store/hooks";
import { DesignStore } from "../../../design/store/store";
import { useTrial } from "../../../design/trial";
import { KIND_NAMES, shortName, stepText } from "../../../design/store/words";
import { useMessages, useT } from "../../../hooks/useMessages";
import { useShared } from "../../../hooks/useShared";
import { cx } from "../../../lib/cx";
import { messageId } from "../../../lib/messages";
import { contentUrl, previewUrl } from "../../../lib/routes";
import type { DesignedComposition, DesignEditProps, Place } from "../../../types/design";

export default function DesignEdit(props: DesignEditProps) {
  const t = useT();
  const trial = useTrial();
  const { working_copy: copy, value } = props;
  /** What the edit starts from; a working copy waits for the person's choice. */
  const [start, setStart] = useState<{ value: DesignedComposition; savedAt: string | null; from: "page" | "copy" | "asked" }>({ value, savedAt: null, from: copy === null ? "page" : "asked" });
  const [backend] = useState(() => siteBackend(props.item, props.field, props.draft_saved_at));
  return (
    <>
      <Head title={trial?.title ?? t("admin-design-title", { title: props.item.title })} />
      <Designer key={start.from} {...props} value={start.value} savedAt={start.savedAt} backend={backend} />
      {copy !== null && start.from === "asked" && (
        <Dialog
          open
          title={t("admin-design-copy-title")}
          onClose={() => {
            setStart({ value: copy.value, savedAt: copy.updated_at, from: "copy" });
          }}
          footer={
            <>
              <Button
                onClick={() => {
                  void backend.discard().catch(() => undefined);
                  setStart({ value, savedAt: null, from: "page" });
                }}
              >
                {t("admin-design-copy-discard")}
              </Button>
              <Button
                variant="primary"
                onClick={() => {
                  setStart({ value: copy.value, savedAt: copy.updated_at, from: "copy" });
                }}
              >
                {t("admin-design-copy-continue")}
              </Button>
            </>
          }
        >
          <p>
            {t("admin-design-copy-from")} <Time value={copy.updated_at} />
          </p>
          {copy.conflict && <p>{t("admin-design-copy-conflict")}</p>}
        </Dialog>
      )}
    </>
  );
}

type DesignerProps = DesignEditProps & { savedAt: string | null; backend: ReturnType<typeof siteBackend> };

function Designer(props: DesignerProps) {
  const messages = useMessages();
  const { language } = useShared();
  const trial = useTrial();
  const isRightToLeft = language?.enabled.find(({ code }) => code === props.item.language)?.dir === "rtl";
  const [prefs] = useState(() => new PrefsStore(accountPlace(props.prefs)));
  const [hidden] = useState(() => new HiddenParts());
  const [store] = useState(() => new DesignStore(props.value, { followed: props.followed, contentOnly: !props.may.design }));
  const [siteStore] = useState(() => new SiteStore(props.site_styles, siteStylesBackend));
  const [actions] = useState(() => new DesignActions(store, (id, args) => messages.format(id, args)));
  const [files] = useState(() => new CanvasFiles(props.canvas.files, props.site_styles.devices));
  const [live] = useState(() => new LiveParts((parts) => props.backend.render(parts)));
  const [saver] = useState(() => new Saver(props.backend, () => ({ version: store.get().version, value: store.value() }), { revision: props.revision_id, published: props.item.published, savedAt: props.savedAt, after: trial?.saveAfter }));
  useEffect(() => {
    // The settings name the files of the page, and the canvas draws those chosen from now on.
    remember(Object.values(props.canvas.files));
    return onFilesSeen((seen) => {
      files.add(...seen);
    });
  }, [files, props.canvas.files]);
  useEffect(() => {
    saver.start();
    const stop = store.subscribe(() => {
      saver.changed(store.get().version);
    });
    return () => {
      stop();
      saver.stop();
    };
  }, [store, saver]);
  return (
    <DesignStoreProvider value={store}>
      <DesignActionsProvider value={actions}>
        <CanvasFilesProvider value={files}>
        <LivePartsProvider value={live}>
        <PrefsProvider value={prefs}>
          <HiddenProvider value={hidden}>
            <SiteStoreProvider value={siteStore}>
              <PageSurroundings rightToLeft={isRightToLeft}>
                <Workspace {...props} saver={saver} keeps={() => prefs.get().keepFormatting} />
              </PageSurroundings>
              <LiveSite />
            </SiteStoreProvider>
          </HiddenProvider>
        </PrefsProvider>
        </LivePartsProvider>
        </CanvasFilesProvider>
      </DesignActionsProvider>
    </DesignStoreProvider>
  );
}

const REGION = "data-region";
/** A window with no room for the page and its panels side by side; `editor.css` has the same. */
const SMALL = "(max-width: 55.99rem)";

/** What takes the place of the parts and the structure while it is open. */
type Side = "history" | "problems" | "examples";
const SIDE_NAMES: Record<Side, string> = { history: messageId("admin-design-history"), problems: messageId("admin-design-problems"), examples: messageId("admin-design-examples") };

function Workspace({ saver, keeps, ...props }: DesignerProps & { saver: Saver; keeps: () => boolean }) {
  const t = useT();
  const { language, menu } = useShared();
  const trial = useTrial();
  const store = useDesignStore();
  const siteStore = useSiteStore();
  const siteDevices = useSite((state) => state.value.devices);
  const actions = useDesignActions();
  const prefs = usePrefs();
  const hidden = useHiddenParts();
  const [desk] = useState(() => new ClipboardDesk(actions, t, { origin: window.location.origin, text: props.text, offered: props.offered, get site_styles() { return siteStore.get().value; }, may: props.may, keeps }));
  const messages = useMessages();
  const [starters] = useState(() => new StarterDesk(actions, messages, props.offered, [props.item.language, ...(language === undefined ? [] : [language.default])]));
  const [own] = useState(() => new OwnDesk(actions, desk, t, ownBackend, props.defaults, window.location.origin));
  /** What is to be kept for later, while its name is asked for. */
  const [keeping, setKeeping] = useState<{ use: "section" | "page"; name: string } | null>(null);
  /** A kept page chosen while there is something on this one. */
  const [putting, setPutting] = useState<{ own: Own; styled: boolean } | null>(null);
  const putPage = (page: Own, styled = true, replace = false) => {
    void own.put(page, { styled, replace, place: { parent: null, slot: 0, index: store.doc.top.length } }).then((done) => {
      if (done) {
        actions.focus("canvas");
      }
    });
  };
  const choosePage = (page: Own, styled = true) => {
    if (store.doc.top.length > 0) {
      setPutting({ own: page, styled });
    } else {
      putPage(page, styled);
    }
  };
  const examples = useExamples(starters);
  const goToExample = useGoToExample();
  /** The examples left when somebody pressed Publish, until that is decided. */
  const [asksToPublish, setAsksToPublish] = useState<{ examples: readonly Example[]; publish: () => void } | null>(null);
  const starting = useActionsState((state) => state.starting);
  const mayStart = useDesign((state) => !state.doc.follows) && store.mayDesign;
  useEffect(() => { actions.offerStarters(mayStart && starters.pages.length > 0); }, [actions, mayStart, starters]);
  const [versions] = useState(() => siteVersions(props.item, props.field));
  const [side, setSide] = useState<Side | null>(null);
  const [view, setView] = useState<VersionView | null>(null);
  const [picture, setPicture] = useState<NewPicture | null>(null);
  const [asked, setAsked] = useState<Asked | null>(null);
  const { version } = usePage();
  const { entity_type: entityType, subtype } = props.item;
  const asker = useMemo(() => ({ version, item: { entity_type: entityType, subtype } }), [version, entityType, subtype]);
  const ask = (kind: Asking, place: Place | undefined) => {
    if (kind === "image") {
      setPicture({ place, file: null });
    } else {
      setAsked({ kind, place });
    }
  };
  const [finding, setFinding] = useState(false);
  const [preferring, setPreferring] = useState(false);
  const [renaming, setRenaming] = useState<string | null>(null);
  /** What opened the panel at the side: it has the focus again afterwards. */
  const opener = useRef<HTMLElement | null>(null);
  const rules = useMemo(() => ({ site: { devices: siteDevices }, offered: props.offered }), [siteDevices, props.offered]);
  // A starter's button that waits for its link is in the list of examples; once its words are the owner's it is a problem.
  const waiting = new Set(examples.flatMap(({ kind, part }) => (kind === "link" ? [part] : [])));
  const problems = useProblems(rules, hidden).filter(({ rule, part }) => rule !== "link_nowhere" || part === null || !waiting.has(part));
  const toChange = problems.filter((problem) => weightOf(problem) !== "note").length;
  useScheme(prefs.scheme);
  useEffect(() => { hidden.look(prefs); }, [hidden, prefs]);
  const [targets] = useState(() => new DropTargets());
  const [chosenTab, setTab] = useState<"add" | "structure" | "site">("add");
  /** Which groups of settings are open: the same for every part, and still so after another panel. */
  const [folds] = useState<Folds>(() => new Set());
  const [panelOpen, setPanelOpen] = useState(true);
  const adding = useActionsState((state) => state.addAt !== null);
  // "Add here" brings the list out; afterwards everything is as it was.
  const tab = adding ? "add" : chosenTab;
  /** On a small screen one panel is open at a time, and none at first: the page has the room. */
  const work = useRef<HTMLDivElement>(null);
  const small = useMatches(work, SMALL) === true;
  const [smallPanel, setSmallPanel] = useState<SmallPanel | null>(null);
  const leftOpen = (small ? smallPanel === "left" : panelOpen) || adding || side !== null;
  const rightOpen = !small || (smallPanel === "right" && !leftOpen);
  const openSmall = (panel: SmallPanel | null) => {
    actions.stopAddingHere();
    setView(null);
    setSide(null);
    setSmallPanel(panel);
  };
  useEffect(() => {
    if (!small) {
      return;
    }
    return actions.onOpen((region) => {
      if (region === "right" || region === "left") {
        // It takes the focus right after this, which nothing hidden can.
        flushSync(() => {
          setSmallPanel(region);
          if (region === "right") {
            setView(null);
            setSide(null);
          }
        });
      }
    });
  }, [actions, small]);
  // The page is drawn for the screen it is seen on, not a quarter of its size.
  useEffect(() => {
    if (small && store.get().device === undefined) {
      const fits = siteDevices.filter(({ max }) => max !== undefined && max >= window.innerWidth).sort((a, b) => (a.max ?? 0) - (b.max ?? 0))[0];
      if (fits !== undefined) {
        store.setDevice(fits.name);
      }
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps -- once, when the window is small; the screen can be chosen afterwards.
  }, [small]);
  const openSide = (next: Side | null) => {
    actions.stopAddingHere();
    if (next !== null && side === null) {
      opener.current = document.activeElement as HTMLElement | null;
    }
    setView(null);
    setSide(next);
    if (next === null) {
      const back = opener.current;
      requestAnimationFrame(() => { back?.focus(); });
    }
  };
  /** The parts and the structure again, on one of the two. */
  const openTab = (next: "add" | "structure") => {
    setView(null);
    setSide(null);
    setPanelOpen(true);
    setSmallPanel("left");
    setTab(next);
    requestAnimationFrame(() => { actions.focus("left"); });
  };
  const hide = () => {
    const { selected } = store.get();
    if (selected.length > 0) {
      sayHidden(t, actions, hidden.toggle(selected), selected);
    }
  };
  const rename = () => {
    const { head } = store.get();
    if (head !== null) {
      openTab("structure");
      setRenaming(head);
    }
  };
  const add = (offer: Offer) => {
    if ("asks" in offer) {
      ask(offer.asks, undefined);
    } else if (actions.add(offer.make(store.ids(), t))) {
      actions.focus("canvas");
    }
  };
  /** Entries of the menu of the selected parts. */
  const menuEntries = (): MenuEntry[] => {
    const { selected, doc } = store.get();
    const [only] = selected;
    const mine = store.mayDesign && !doc.follows;
    const kind = only === undefined || selected.length > 1 ? undefined : doc.nodes.get(only)?.part.kind;
    const kindName = kind === undefined ? "" : t(KIND_NAMES[kind]);
    const later = (run: () => Promise<unknown>) => () => { void run(); };
    return [
      { name: "copy", label: t("admin-design-menu-copy"), keys: `${COMMAND_KEY} C`, apart: true, run: later(() => desk.copy()) },
      ...(store.mayDesign
        ? [
            { name: "cut", label: t("admin-design-menu-cut"), keys: `${COMMAND_KEY} X`, run: later(() => desk.copy({ cut: true })) },
            { name: "paste", label: t("admin-design-menu-paste"), keys: `${COMMAND_KEY} V`, run: later(() => desk.pasteFromMenu()) },
          ]
        : []),
      ...(mine ? [{ name: "wrap", label: t("admin-design-menu-wrap"), run: () => { actions.wrap(); } }] : []),
      { name: "copy_look", label: t("admin-design-menu-copy-look"), run: later(() => desk.copyLook()) },
      ...(mine ? [{ name: "reset_look", label: t("admin-design-menu-reset-look"), run: () => { desk.resetLook(); } }] : []),
      ...(mine && props.may.starters && kind !== undefined ? [{ name: "usual_look", label: t("admin-design-own-look-keep", { kind: kindName }), run: later(() => own.keepLook(kind, kindName)) }] : []),
      ...(mine && props.may.starters && kind !== undefined && own.hasUsual(kind) ? [{ name: "no_usual_look", label: t("admin-design-own-look-forget", { kind: kindName }), run: later(() => own.forgetLook(kind, kindName)) }] : []),
      ...(props.may.starters ? [{ name: "keep", label: t("admin-design-own-keep"), apart: true, keepsFocus: true, run: () => { own.look(); setKeeping({ use: "section", name: only === undefined ? "" : (doc.entries.get(only)?.name ?? "") }); } }] : []),
      ...(mine && selected.length === 1 ? [{ name: "rename", label: t("admin-design-menu-rename"), keys: "F2", apart: true, keepsFocus: true, run: rename }] : []),
      { name: "hide", label: t(only !== undefined && selected.every((id) => hidden.get().has(id)) ? "admin-design-show-here" : "admin-design-hide-here"), ...(actions.get().letters ? { keys: "H" } : {}), apart: !mine || selected.length > 1, run: hide },
    ];
  };
  const go = (href: string) => {
    // What could not be saved is asked about by the bar.
    void saver.save().then(() => { router.visit(href); });
  };
  const commands = (): FinderCommand[] => [
    { name: "undo", label: t("admin-design-undo"), keys: `${COMMAND_KEY} Z`, run: () => { actions.undo(); } },
    { name: "redo", label: t("admin-design-redo"), keys: `${COMMAND_KEY} Shift Z`, run: () => { actions.redo(); } },
    { name: "add", label: t("admin-design-find-to-add"), run: () => { openTab("add"); } },
    { name: "structure", label: t("admin-design-structure"), run: () => { openTab("structure"); } },
    ...(mayStart && starters.pages.length > 0 ? [{ name: "start", label: t("admin-design-start-title"), run: () => { actions.startFromPage(true); } }] : []),
    ...(props.may.starters && store.doc.top.length > 0 ? [{ name: "keep_page", label: t("admin-design-own-keep-page"), run: () => { own.look(); setKeeping({ use: "page", name: props.item.title }); } }] : []),
    { name: "examples", label: t("admin-design-examples"), run: () => { openSide("examples"); } },
    ...(trial === null ? [{ name: "history", label: t("admin-design-history"), run: () => { openSide("history"); } }] : []),
    { name: "problems", label: t("admin-design-problems"), run: () => { openSide("problems"); } },
    ...(store.get().selected.length === 0
      ? []
      : [
          { name: "move_to", label: t("admin-design-menu-move-to"), run: () => { actions.openMoveTo(); } },
          { name: "wrap", label: t("admin-design-menu-wrap"), run: () => { actions.wrap(); } },
          { name: "duplicate", label: t("admin-design-menu-duplicate"), keys: `${COMMAND_KEY} D`, run: () => { actions.duplicate(); } },
          { name: "hide", label: t("admin-design-hide-or-show"), keys: "H", run: hide },
          { name: "remove", label: t("admin-design-menu-remove"), run: () => { actions.remove(); } },
        ]),
    { name: "copy", label: t(store.get().selected.length === 0 ? "admin-design-copy-page" : "admin-design-menu-copy"), keys: `${COMMAND_KEY} C`, run: () => { void desk.copy(); } },
    { name: "paste", label: t("admin-design-menu-paste"), keys: `${COMMAND_KEY} V`, run: () => { void desk.pasteFromMenu(); } },
    ...(store.mayDesign && store.doc.top.length > 0
      ? [{ name: "empty", label: t("admin-design-empty-page"), run: () => { if (actions.run({ do: "remove", ids: [...store.doc.top] })) { actions.say(t("admin-design-said-emptied")); } } }]
      : []),
    ...props.site_styles.devices.flatMap(({ name }) => (Object.hasOwn(DEVICE_NAMES, name) ? [{ name: `device_${name}`, label: t("admin-design-find-device", { name: t(DEVICE_NAMES[name] ?? "") }), run: () => { store.setDevice(name); } }] : [])),
    { name: "device_wide", label: t("admin-design-find-device", { name: t("admin-design-device-wide") }), run: () => { store.setDevice(undefined); } },
    { name: "prefs", label: t("admin-design-prefs"), run: () => { setPreferring(true); } },
    { name: "keys", label: t("admin-design-keys-title"), run: () => { actions.showKeys(true); } },
  ];
  const pictured: PictureSettings = { canvas: props.canvas, devices: props.site_styles.devices, language: props.item.language, rightToLeft: language?.enabled.find(({ code }) => code === props.item.language)?.dir === "rtl" };
  const showExample = (example: Example) => {
    starters.dismiss();
    // The page has the room of a small screen; elsewhere the list stays beside it.
    openSide(small ? null : "examples");
    // Focus goes to the part, once a dialog has given it back.
    requestAnimationFrame(() => { goToExample(example); });
  };
  const editorRightToLeft = language?.dir === "rtl";
  const pageLanguage = language?.enabled.find(({ code }) => code === props.item.language);
  const bar = useRef<HTMLElement>(null);
  const foot = useRef<HTMLElement>(null);
  useEffect(() => {
    const first = (region: HTMLElement | null) => () => region?.querySelector<HTMLElement>("a, button:not(:disabled)")?.focus();
    const stops = [actions.onFocus("bar", first(bar.current)), actions.onFocus("foot", first(foot.current))];
    return () => {
      stops.forEach((stop) => { stop(); });
    };
  }, [actions]);

  // Keys pressed in the canvas arrive here too: React's events follow the component tree.
  const onKeyDown = (event: Pick<globalThis.KeyboardEvent, "key" | "shiftKey" | "ctrlKey" | "metaKey" | "altKey" | "preventDefault"> & { target: EventTarget | null }) => {
    if (event.target === null) {
      return;
    }
    if (event.key === "F6") {
      event.preventDefault();
      const here = event.target as Element;
      const region = here.ownerDocument === document ? here.closest(`[${REGION}]`)?.getAttribute(REGION) : "canvas";
      actions.focusNext((region ?? null) as Region | null, event.shiftKey);
    } else if (!isTypedIn(event.target) && historyKey(event, actions)) {
      event.preventDefault();
    } else if ((event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "s") {
      event.preventDefault();
      void saver.save();
    } else if (store.get().editing === null && (event.ctrlKey || event.metaKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "k" && document.querySelector("dialog[open]") === null) {
      // While text is edited, the same keys make a link.
      event.preventDefault();
      setFinding(true);
    }
  };

  const latestKeys = useRef(onKeyDown);
  useEffect(() => {
    latestKeys.current = onKeyDown;
  });
  // When nothing has the focus (Safari gives it to no button that is pressed) the keys go to the body.
  useEffect(() => {
    const onBody = (event: globalThis.KeyboardEvent) => {
      if (event.target === document.body) {
        latestKeys.current(event);
      }
    };
    document.addEventListener("keydown", onBody);
    return () => {
      document.removeEventListener("keydown", onBody);
    };
  }, []);

  const [clipboard] = useState(() => clipboardEvents(desk, actions, targets, setPicture));
  const [frameDocument, setFrameDocument] = useState<Document | null>(null);
  useEffect(() => {
    const stops = [document, ...(frameDocument === null ? [] : [frameDocument])].map((doc) => strayClipboard(doc, clipboard));
    return () => { stops.forEach((stop) => { stop(); }); };
  }, [clipboard, frameDocument]);

  return (
    <OfferedProvider value={props.offered}>
    <AskerProvider value={asker}>
    <div ref={work} className="design__work" role="presentation" onKeyDown={onKeyDown} {...clipboard}>
      <Bar ref={bar} {...props} onKeep={props.may.starters ? () => { own.look(); setKeeping({ use: "page", name: props.item.title }); } : undefined} onPublish={(publish) => { void starters.left().then((left) => { if (left.length === 0) { publish(); } else { setAsksToPublish({ examples: left, publish }); } }); }} saver={saver} leftOpen={leftOpen} small={small} onLeft={() => { setPanelOpen(!leftOpen); setSide(null); setView(null); actions.stopAddingHere(); }} onFind={() => { setFinding(true); }} historyOpen={side === "history"} onHistory={() => { openSide(side === "history" ? null : "history"); }} />
      <div className={cx("design__body", !leftOpen && "design__body--wide", small && "design__body--small", small && (leftOpen || rightOpen) && "design__body--open")} data-side={prefs.side} data-width={prefs.width}>
        {side !== null && (
          <SidePanel key={side} title={t(SIDE_NAMES[side])} onClose={() => { openSide(null); }}>
            {side === "history" ? <HistoryPanel source={versions} onView={setView} /> : side === "problems" ? <><ProblemsPanel problems={problems} /><PageWeight /></> : (
              <>
                <p className="design-panel__note">{t("admin-design-examples-help")}</p>
                <ExampleList examples={examples} onGo={showExample} />
              </>
            )}
          </SidePanel>
        )}
        {leftOpen && side === null && (
          <section id="design-left" className="design-panel" data-region="left" aria-label={t("admin-design-parts-panel")}>
            {small && store.mayDesign && <p className="design-small-note">{t("admin-design-small-note")}</p>}
            <Tabs
              label={t("admin-design-parts-panel")}
              chosen={tab}
              onChoose={(next) => {
                actions.stopAddingHere();
                setTab(next);
              }}
              tabs={[
                { name: "add", label: t("admin-design-add"), panel: <AddList offered={props.offered} targets={targets} onAsk={ask} sections={mayStart && starters.sections.length > 0 ? (query) => (<>{starters.pages.length > 0 && <Button className="design-starters__start" onClick={() => { actions.startFromPage(true); }}>{t("admin-design-start-title")}</Button>}<OwnList desk={own} settings={pictured} targets={targets} query={query} may={props.may.starters} onPage={choosePage} /><SectionList desk={starters} settings={pictured} targets={targets} query={query} /></>) : null} /> },
                { name: "structure", label: t("admin-design-structure"), panel: <StructureList rightToLeft={editorRightToLeft} targets={targets} renaming={renaming} onRename={setRenaming} /> },
                ...(props.may.site_styles ? [{ name: "site" as const, label: t("admin-design-site"), panel: <SiteStylesPanel folds={folds} may={(permission) => permission !== "design.overlay" || props.may.overlay} /> }] : []),
              ]}
            />
          </section>
        )}
        <section className="design__page" data-region="canvas" aria-label={t("admin-design-canvas")}>
          {trial !== null && <trial.Line small={small} />}
          <SaveTrouble
            saver={saver}
            onSettle={(choice) => {
              void saver
                .settle(choice, (value) => {
                  // A page with a design of its own does not become one that follows, nor back.
                  if ((value.design !== undefined && "follow" in value.design) !== store.doc.follows) {
                    return null;
                  }
                  const command = restoreCommand(store.doc, openDocument(value, props.followed));
                  if (command !== null && !store.run(command, { name: "other_draft", select: [], own: true }).done) {
                    return null;
                  }
                  return store.get().version;
                })
                .then((done) => {
                  if (done) {
                    actions.say(t(choice === "keep" ? "admin-design-said-kept-mine" : "admin-design-said-loaded-other"));
                    actions.focus("canvas");
                  }
                });
            }}
            onReload={() => {
              void saver.save({ always: true }).then((kept) => {
                if (kept) {
                  window.location.reload();
                }
              });
            }}
          />
          {view !== null && (
            <>
              <p className="design-compared">{t("admin-design-comparing", { version: view.title })}</p>
              <VersionCanvas view={view} canvas={props.canvas} field={props.field} title={props.item.title} language={props.item.language} rightToLeft={pageLanguage?.dir === "rtl"} devices={props.site_styles.devices} text={props.text} draw={RealPart} />
            </>
          )}
          <div className={cx("design__canvas", view !== null && "design__canvas--behind")} inert={view !== null}>
          <Canvas canvas={props.canvas} field={props.field} title={props.item.title} language={props.item.language} rightToLeft={pageLanguage?.dir === "rtl"} devices={props.site_styles.devices} text={props.text} draw={RealPart} targets={targets} onFrame={(doc) => { hidden.attach(doc); setFrameDocument(doc); }} onHide={hide} />
          </div>
          <PasteNote desk={desk} />
          <StarterNote desk={starters} onList={() => { openSide("examples"); }} />
        </section>
        <section className="design-panel design-panel--right" hidden={!rightOpen} inert={view !== null} data-region="right" aria-label={t("admin-design-settings")}>
          <Inspector may={props.may} folds={folds} />
        </section>
      </div>
      {small && <QuickBar open={leftOpen && side === null ? "left" : rightOpen ? "right" : null} onOpen={openSmall} />}
      <Foot ref={foot} saver={small ? saver : undefined} problems={toChange} notes={problems.length - toChange} examples={examples.length} examplesOpen={side === "examples"} onExamples={() => { openSide(side === "examples" ? null : "examples"); }} problemsOpen={side === "problems"} onProblems={() => { openSide(side === "problems" ? null : "problems"); }} onPrefs={() => { setPreferring(true); }} />
      <Said />
      <PartMenu more={menuEntries} />
      {finding && <Finder item={props.item} menu={menu.flatMap((entry) => (entry.href === undefined ? entry.children : [entry]))} commands={commands} offers={offersOf(props.offered, t)} onAdd={add} onGo={go} onClose={() => { setFinding(false); }} />}
      {asked !== null && <AskDialog asked={asked} onClose={() => { setAsked(null); }} />}
      {picture !== null && <PictureDialog picture={picture} onClose={() => { setPicture(null); }} />}
      <PrefsDialog open={preferring} onClose={() => { setPreferring(false); }} />
      {starting && <StartDialog desk={starters} own={own} onOwn={choosePage} settings={pictured} onClose={() => { actions.startFromPage(false); }} />}
      {putting !== null && <PutPageDialog own={putting.own} onPut={(replace) => { setPutting(null); putPage(putting.own, putting.styled, replace); }} onClose={() => { setPutting(null); }} />}
      {keeping !== null && (
        <KeepDialog
          desk={own}
          title={t(keeping.use === "page" ? "admin-design-own-keep-page" : "admin-design-own-keep")}
          help={t(keeping.use === "page" ? "admin-design-own-keep-page-help" : "admin-design-own-keep-help")}
          confirm={t("admin-design-own-keep-do")}
          start={{ name: keeping.name, category: "" }}
          onKeep={(name, category) => own.keep(keeping.use, name, category)}
          onClose={() => { setKeeping(null); }}
        />
      )}
      {asksToPublish !== null && (
        <ExamplesDialog
          examples={asksToPublish.examples}
          onClose={() => { setAsksToPublish(null); }}
          onGo={(example) => { setAsksToPublish(null); showExample(example); }}
          onPublish={() => { setAsksToPublish(null); asksToPublish.publish(); }}
        />
      )}
      <MoveDialog />
      <KeysDialog />
    </div>
    </AskerProvider>
    </OfferedProvider>
  );
}

/** A panel in the place of the parts and the structure, with a way back to them. */
function SidePanel({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const t = useT();
  const actions = useDesignActions();
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
    return actions.onFocus("left", () => { heading.current?.focus(); });
  }, [actions]);
  return (
    <section id="design-left" className="design-panel" data-region="left" aria-labelledby="design-side-title">
      <header className="design-side">
        <h2 id="design-side-title" ref={heading} tabIndex={-1}>{title}</h2>
        <Button variant="ghost" className="design-bar__icon" aria-label={t("admin-design-side-close", { name: title })} title={t("admin-design-side-close", { name: title })} onClick={onClose}>
          <ActionIcon name="close" />
        </Button>
      </header>
      <div className="design-panel__body">{children}</div>
    </section>
  );
}

/** What was done, for a screen reader. Said politely, so it never cuts off what is being read. */
function Said() {
  const said = useActionsState((state) => state.said);
  return (
    <p className="visually-hidden" role="status" data-testid="design-said">
      {/* The same words again are a new text for the region. */}
      <span key={said.count}>{said.text}</span>
    </p>
  );
}

function Tabs<Name extends string>({ label, tabs, chosen, onChoose }: { label: string; tabs: readonly { name: Name; label: string; panel: ReactNode }[]; chosen: Name; onChoose: (name: Name) => void }) {
  const list = useRef<HTMLDivElement>(null);
  const shown = tabs.find((tab) => tab.name === chosen);
  return (
    <>
      <div
        ref={list}
        role="tablist"
        tabIndex={-1}
        aria-label={label}
        className="design-tabs"
        onKeyDown={(event) => {
          const at = tabs.findIndex((tab) => tab.name === chosen);
          const to = event.key === "ArrowRight" || event.key === "ArrowLeft" ? (at + ((event.key === "ArrowRight") === (getComputedStyle(event.currentTarget).direction !== "rtl") ? 1 : tabs.length - 1)) % tabs.length : event.key === "Home" ? 0 : event.key === "End" ? tabs.length - 1 : null;
          const next = to === null ? undefined : tabs[to];
          if (next !== undefined) {
            event.preventDefault();
            onChoose(next.name);
            list.current?.querySelector<HTMLElement>(`#design-tab-${next.name}`)?.focus();
          }
        }}
      >
        {tabs.map((tab) => (
          <button
            key={tab.name}
            type="button"
            role="tab"
            id={`design-tab-${tab.name}`}
            aria-selected={tab.name === chosen}
            aria-controls="design-tab-panel"
            tabIndex={tab.name === chosen ? 0 : -1}
            onClick={() => {
              onChoose(tab.name);
            }}
          >
            {tab.label}
          </button>
        ))}
      </div>
      <div id="design-tab-panel" role="tabpanel" aria-labelledby={`design-tab-${chosen}`} className="design-panel__body">
        {shown?.panel}
      </div>
    </>
  );
}

const DEVICE_NAMES: Record<string, string> = { tablet: messageId("admin-design-device-tablet"), phone: messageId("admin-design-device-phone") };

function Bar({ ref, saver, small, leftOpen, onLeft, onFind, historyOpen, onHistory, onPublish, onKeep, ...props }: DesignerProps & { /** Keep the page for later, for who may. */ onKeep: (() => void) | undefined; /** Asks first where examples are left; then calls `publish`. */ onPublish: (publish: () => void) => void; ref: React.Ref<HTMLElement>; saver: Saver; small: boolean; leftOpen: boolean; onLeft: () => void; onFind: () => void; historyOpen: boolean; onHistory: () => void }) {
  const t = useT();
  const trial = useTrial();
  const store = useDesignStore();
  const actions = useDesignActions();
  const device = useDesign((state) => state.device);
  // Drawn again after every change: what can be undone is no state of its own.
  useDesign((state) => state.version);
  const save = useSaveState(saver);
  /** Where the person was going when something was not saved. */
  const [leaving, setLeaving] = useState<string | null>(null);
  const [menuOpen, setMenuOpen] = useState(false);
  const [discarding, setDiscarding] = useState(false);
  const back = trial?.back.href ?? contentUrl(props.item.entity_type, props.item.id);
  const close = trial?.back.label ?? t("admin-design-close");
  const goes = useRef(false);

  const isTrial = trial !== null;
  useEffect(() => {
    if (isTrial) {
      // Nothing is asked of who leaves: what they made is kept on the way out.
      const keep = () => { void saver.save(); };
      window.addEventListener("pagehide", keep);
      return () => { window.removeEventListener("pagehide", keep); };
    }
    const warn = (event: BeforeUnloadEvent) => {
      if (saver.unsaved && !goes.current) {
        event.preventDefault();
      }
    };
    window.addEventListener("beforeunload", warn);
    const stop = router.on("before", (event) => {
      if (saver.unsaved && !goes.current && event.detail.visit.method === "get" && !event.detail.visit.prefetch) {
        setLeaving(event.detail.visit.url.href);
        return false;
      }
      return undefined;
    });
    return () => {
      window.removeEventListener("beforeunload", warn);
      stop();
    };
  }, [saver, isTrial]);
  const leave = (to: string) => {
    goes.current = true;
    router.visit(to);
  };
  const publish = (published: boolean) => {
    setMenuOpen(false);
    store.closeStep();
    void saver.publish(published).then((done) => {
      actions.say(done === null ? t("admin-design-save-not") : done.published ? t("admin-design-said-published") : t("admin-design-said-saved"));
    });
  };
  const undo = store.undos.at(-1);
  const redo = store.redos.at(-1);
  const publishing = save.phase === "publishing";
  const devices = useMemo(() => [{ name: undefined, label: t("admin-design-device-wide") }, ...props.site_styles.devices.map(({ name }) => ({ name, label: Object.hasOwn(DEVICE_NAMES, name) ? t(DEVICE_NAMES[name] ?? "") : name }))], [props.site_styles.devices, t]);
  return (
    <header ref={ref} className="design-bar" data-region="bar">
      <div className="design-bar__side">
        <a
          className="btn btn--ghost design-bar__icon"
          href={back}
          aria-label={close}
          title={close}
          onClick={trial !== null ? undefined : (event) => {
            event.preventDefault();
            void saver.save().then((kept) => {
              if (kept) {
                leave(back);
              } else {
                setLeaving(back);
              }
            });
          }}
        >
          <ActionIcon name="close" />
        </a>
        {!small && (
          <Button variant="ghost" className="design-bar__icon" aria-pressed={leftOpen} aria-label={t("admin-design-parts-panel")} title={t("admin-design-parts-panel")} onClick={onLeft}>
            <ActionIcon name="panel" />
          </Button>
        )}
        <Button variant="ghost" className="design-bar__icon" aria-label={t("admin-design-find")} title={t("admin-design-find-keys", { keys: `${COMMAND_KEY} K` })} onClick={onFind}>
          <ActionIcon name="search" />
        </Button>
        <h1 className="design-bar__title">{props.item.title}</h1>
        {trial === null && <Badge tone={save.published ? "success" : "neutral"}>{save.published ? t("common-published") : t("common-unpublished")}</Badge>}
      </div>
      <div className="design-devices" role="group" aria-label={t("admin-design-devices")}>
        {devices.map(({ name, label }) => (
          <button
            key={name ?? ""}
            type="button"
            aria-pressed={device === name}
            title={label}
            aria-label={label}
            onClick={() => {
              store.setDevice(name);
            }}
          >
            <ActionIcon name={name === undefined ? "wide" : name === "phone" ? "phone" : "tablet"} />
          </button>
        ))}
      </div>
      <div className="design-bar__side design-bar__side--end">
        <Button variant="ghost" className="design-bar__icon" disabled={undo === undefined} aria-label={undo === undefined ? t("admin-design-undo") : t("admin-design-undo-step", { step: stepText(t, undo.name) })} title={t("admin-design-undo")} onClick={() => { actions.undo(); }}>
          <ActionIcon name="undo" />
        </Button>
        <Button variant="ghost" className="design-bar__icon" disabled={redo === undefined} aria-label={redo === undefined ? t("admin-design-redo") : t("admin-design-redo-step", { step: stepText(t, redo.name) })} title={t("admin-design-redo")} onClick={() => { actions.redo(); }}>
          <ActionIcon name="redo" />
        </Button>
        {trial !== null ? (
          <>
            {!small && <trial.Status saver={saver} />}
            <trial.Ways />
          </>
        ) : (
          <>
            <Button variant="ghost" className="design-bar__icon" aria-pressed={historyOpen} aria-label={t("admin-design-history")} title={t("admin-design-history")} onClick={onHistory}>
              <ActionIcon name="history" />
            </Button>
            {!small && <SaveStatus saver={saver} />}
            <Button
              onClick={() => {
                void saver.save({ always: true }).then((kept) => {
                  if (kept) {
                    window.open(previewUrl({ entityType: props.item.entity_type, id: props.item.id }), "_blank", "noopener");
                  }
                });
              }}
            >
              {t("common-preview")}
            </Button>
            <div className="design-publish">
              <Button variant="primary" disabled={publishing} onClick={() => { onPublish(() => { publish(true); }); }}>
                {t("admin-design-publish")}
              </Button>
              <Button variant="primary" className="design-publish__more" aria-haspopup="menu" aria-expanded={menuOpen} aria-label={t("admin-design-publish-more")} disabled={publishing} onClick={() => { setMenuOpen(!menuOpen); }}>
                <ActionIcon name="down" />
              </Button>
              {menuOpen && (
                <PublishMenu
                  onClose={() => { setMenuOpen(false); }}
                  entries={[
                    ...(save.published ? [] : [{ name: "save", label: t("admin-design-save-unpublished"), run: () => { publish(false); } }]),
                    ...(onKeep === undefined ? [] : [{ name: "keep", label: t("admin-design-own-keep-page"), run: () => { setMenuOpen(false); onKeep(); } }]),
                    { name: "discard", label: t("admin-design-discard"), run: () => { setMenuOpen(false); setDiscarding(true); } },
                  ]}
                />
              )}
            </div>
          </>
        )}
      </div>
      <ConfirmDialog open={leaving !== null} title={t("admin-design-leave-title")} message={t("admin-design-leave-message")} confirmLabel={t("admin-design-leave")} onCancel={() => { setLeaving(null); }} onConfirm={() => { leave(leaving ?? back); }} />
      <ConfirmDialog
        open={discarding}
        title={t("admin-design-discard")}
        message={t("admin-design-discard-message")}
        confirmLabel={t("admin-design-discard-confirm")}
        onCancel={() => { setDiscarding(false); }}
        onConfirm={() => {
          setDiscarding(false);
          // The page as visitors see it, read again: someone may have published since.
          void props.backend.discard().then(
            () => {
              goes.current = true;
              window.location.reload();
            },
            () => { actions.say(t("admin-design-save-unreachable")); },
          );
        }}
      />
    </header>
  );
}

function PublishMenu({ entries, onClose }: { entries: readonly { name: string; label: string; run: () => void }[]; onClose: () => void }) {
  const t = useT();
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const element = menu.current;
    element?.querySelector<HTMLElement>("button")?.focus();
    const away = (event: Event) => {
      if (!(event.target instanceof Node && element?.parentElement?.contains(event.target) === true)) {
        onClose();
      }
    };
    document.addEventListener("pointerdown", away, true);
    window.addEventListener("blur", onClose);
    return () => {
      document.removeEventListener("pointerdown", away, true);
      window.removeEventListener("blur", onClose);
    };
  }, [onClose]);
  return (
    <div
      ref={menu}
      role="menu"
      tabIndex={-1}
      aria-label={t("admin-design-publish-more")}
      className="design-menu design-publish__menu"
      onKeyDown={(event) => {
        const items = [...event.currentTarget.querySelectorAll<HTMLElement>("button")];
        const at = items.indexOf(document.activeElement as HTMLElement);
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          items[(at + (event.key === "ArrowDown" ? 1 : items.length - 1)) % items.length]?.focus();
        } else if (event.key === "Escape" || event.key === "Tab") {
          event.preventDefault();
          (event.currentTarget.previousElementSibling as HTMLElement | null)?.focus();
          onClose();
        }
      }}
    >
      {entries.map((entry) => (
        <button key={entry.name} type="button" role="menuitem" tabIndex={-1} className="design-menu__item" onClick={entry.run}>
          {entry.label}
        </button>
      ))}
    </div>
  );
}

/** Where the selected part is: the parts that hold it, each to be chosen. */
function Foot({ ref, saver, examples, examplesOpen, onExamples, problems, notes, problemsOpen, onProblems, onPrefs }: { ref: React.Ref<HTMLElement>; saver: Saver | undefined; examples: number; examplesOpen: boolean; onExamples: () => void; problems: number; notes: number; problemsOpen: boolean; onProblems: () => void; onPrefs: () => void }) {
  const t = useT();
  const actions = useDesignActions();
  const store = useDesignStore();
  const doc = useDesign((state) => state.doc);
  const head = useDesign((state) => state.head);
  const moving = useDesign((state) => state.moving);
  const trial = useTrial();
  const hiddenParts = useHiddenParts();
  const hidden = [...useHidden()].filter((id) => doc.nodes.has(id)).length;
  const trail = head === null ? [] : [...holdersOf(doc, head).reverse(), head];
  return (
    <footer ref={ref} className="design-foot" data-region="foot">
      <nav aria-label={t("admin-design-trail")}>
        <ol>
          <li>
            <button type="button" aria-current={head === null ? "true" : undefined} onClick={() => { store.select([]); }}>
              {t("admin-design-the-page")}
            </button>
          </li>
          {trail.map((id) => (
            <li key={id}>
              <button type="button" aria-current={id === head ? "true" : undefined} onClick={() => { actions.choose(id); }}>
                {shortName(t, doc, id)}
              </button>
            </li>
          ))}
        </ol>
      </nav>
      {saver !== undefined && (trial === null ? <SaveStatus saver={saver} /> : <trial.Status saver={saver} />)}
      {moving !== null && <p className="design-foot__hint">{t("admin-design-moving-help")}</p>}
      {hidden > 0 && (
        <p className="design-foot__hint">
          {t("admin-design-hidden-count", { count: hidden })}{" "}
          <button type="button" className="design-link" onClick={() => { hiddenParts.showAll(); }}>
            {t("admin-design-show-all")}
          </button>
        </p>
      )}
      {examples > 0 && (
        <button type="button" aria-expanded={examplesOpen} onClick={onExamples}>
          {t("admin-design-examples-count", { count: examples })}
        </button>
      )}
      <button type="button" aria-expanded={problemsOpen} onClick={onProblems}>
        {/* A note asks for nothing: it is no problem of the page. */}
        {problems === 0 && notes > 0 ? t("admin-design-problems-notes", { count: notes }) : t("admin-design-problems-count", { count: problems })}
      </button>
      <span className="design-foot__count">{t("admin-design-count", { count: doc.nodes.size })}</span>
      <button type="button" onClick={onPrefs}>
        {t("admin-design-prefs")}
      </button>
      <button type="button" className="design-foot__keys" onClick={() => { actions.showKeys(true); }}>
        <ActionIcon name="keys" />
        {t("admin-design-keys-title")}
      </button>
    </footer>
  );
}
