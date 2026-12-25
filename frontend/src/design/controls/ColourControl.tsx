/**
 * A colour: the theme's own first, then the site's, then any other (a field, a hue, a code, the
 * browser's dropper), and how much shows through. It opens in place, so nothing floats over the
 * page and the keys go through it in order.
 */
import { useId, useRef, useState } from "react";
import { Button } from "../../components/Button";
import { useT, type Translate } from "../../hooks/useMessages";
import { TABLE } from "../compile/compile";
import type { Colour, ColourToken } from "../../types/design";
import { cssOf, fromHsv, NO_COLOUR, parseColour, resolve, toHex, toHsv, type Hsv, type Palette } from "./colours";
import { AmountControl } from "./basic";
import type { Amount } from "./amounts";
import { arrow, dragWithin } from "./pointer";
import { useSurroundings } from "./surroundings";
import { without, type ControlProps } from "./types";
import { messageId } from "../../lib/messages";

const TOKEN_NAMES: Readonly<Record<string, string>> = {
  text: messageId("admin-design-colour-text"),
  muted: messageId("admin-design-colour-muted"),
  background: messageId("admin-design-colour-background"),
  surface: messageId("admin-design-colour-surface"),
  accent: messageId("admin-design-colour-accent"),
  accent_text: messageId("admin-design-colour-accent-text"),
  link: messageId("admin-design-colour-link"),
};

const SHARE: Amount = { factor: 10, sign: "%", step: 1, least: 0, most: 100, from: 0, to: 100 };
const TURN: Amount = { factor: 1, sign: "°", step: 1, least: 0, most: 360, from: 0, to: 360 };

/** Own colours chosen in this visit, newest first. */
let recent: string[] = [];
function remember(hex: string): void {
  if (hex !== NO_COLOUR) {
    recent = [hex, ...recent.filter((one) => one !== hex)].slice(0, 7);
  }
}

export function tokenName(t: Translate, token: string): string {
  return t(TOKEN_NAMES[token] ?? token);
}

/** What a colour is called: its name, or its code. */
export function colourName(t: Translate, colour: Colour, palette: Palette): string {
  const opacity = "hex" in colour ? undefined : colour.opacity;
  const name = "hex" in colour ? (colour.hex === NO_COLOUR ? t("admin-design-no-colour") : colour.hex) : "token" in colour ? tokenName(t, colour.token) : (palette.site.find((one) => one.name === colour.site)?.title ?? colour.site);
  return opacity === undefined || opacity === 1000 ? name : t("admin-design-colour-shares", { name, share: Math.round(opacity / 10) });
}

export function Swatch({ css }: { css: string }) {
  return (
    <span className="design-swatch" aria-hidden="true">
      <span ref={(element) => { element?.style.setProperty("background-color", css); }} />
    </span>
  );
}

/** Any colour at all, as `#rrggbb`. Used for the site's own colours too. */
export function OwnColour({ value, onChange, onDone }: { value: string; onChange: (hex: string, gesture?: string) => void; onDone: () => void }) {
  const t = useT();
  const field = useRef<HTMLDivElement>(null);
  const parsed = parseColour(value) ?? { r: 0, g: 0, b: 0, a: 1 };
  /** Grey has no hue and black no strength: what was chosen is kept while the colour is the one it made. */
  const [kept, setKept] = useState<{ hsv: Hsv; hex: string } | null>(null);
  const solid = toHex({ ...parsed, a: 1 });
  const hsv = kept !== null && kept.hex === solid ? kept.hsv : toHsv(parsed);
  const [typed, setTyped] = useState<string | null>(null);
  const set = (next: Hsv, gesture?: string) => {
    const colour = fromHsv(next, parsed.a === 0 ? 1 : parsed.a);
    setKept({ hsv: next, hex: toHex({ ...colour, a: 1 }) });
    onChange(toHex(colour), gesture);
  };
  const held = (one: number) => Math.min(100, Math.max(0, one));
  const typedColour = (text: string) => parseColour(text.startsWith("#") ? text : `#${text}`);
  const wrong = typed !== null && typed !== "" && typedColour(typed) === null;
  const Dropper = (window as { EyeDropper?: new () => { open: () => Promise<{ sRGBHex: string }> } }).EyeDropper;
  const code = useId();
  return (
    <div className="design-own-colour">
      <div
        ref={(element) => {
          field.current = element;
          element?.style.setProperty("--hue", `hsl(${hsv.h} 100% 50%)`);
        }}
        className="design-colour-field"
        role="slider"
        tabIndex={0}
        aria-label={t("admin-design-colour-field")}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={hsv.s}
        aria-valuetext={t("admin-design-colour-field-value", { strength: hsv.s, brightness: hsv.v })}
        onPointerDown={(event) => {
          event.currentTarget.focus();
          dragWithin(event, event.currentTarget, (x, y, gesture) => { set({ h: hsv.h, s: Math.round(x * 100), v: Math.round(100 - y * 100) }, gesture); }, onDone);
        }}
        onKeyDown={(event) => {
          const step = arrow(event);
          if (step !== null) {
            event.preventDefault();
            set({ h: hsv.h, s: held(hsv.s + step.x), v: held(hsv.v + step.y) });
          }
        }}
      >
        <span
          className="design-handle"
          aria-hidden="true"
          ref={(element) => {
            element?.style.setProperty("left", `${hsv.s}%`);
            element?.style.setProperty("top", `${100 - hsv.v}%`);
            element?.style.setProperty("background-color", solid);
          }}
        />
      </div>
      <div className="design-hue">
        <AmountControl label={t("admin-design-hue")} amount={TURN} value={hsv.h} onChange={(h, gesture) => { set({ ...hsv, h }, gesture); }} onDone={onDone} />
      </div>
      <div className="design-line">
        <label htmlFor={code}>{t("admin-design-colour-code")}</label>
        <input
          id={code}
          className="input design-code"
          spellCheck={false}
          autoComplete="off"
          aria-invalid={wrong}
          value={typed ?? (parsed.a < 1 ? toHex(parsed) : solid)}
          onChange={(event) => {
            const text = event.target.value.trim();
            setTyped(text);
            const colour = typedColour(text);
            // Three digits may be the beginning of six.
            if (colour !== null && text.replace("#", "").length !== 3) {
              onChange(toHex(colour));
            }
          }}
          onBlur={() => {
            const colour = typed === null ? null : typedColour(typed);
            if (colour !== null) {
              onChange(toHex(colour));
              onDone();
            }
            setTyped(null);
          }}
        />
      </div>
        {Dropper !== undefined && (
          <Button
            className="design-small"
            onClick={() => {
              new Dropper().open().then(
                ({ sRGBHex }) => {
                  const colour = parseColour(sRGBHex);
                  if (colour !== null) {
                    onChange(toHex(colour));
                    onDone();
                  }
                },
                () => undefined,
              );
            }}
          >
            {t("admin-design-pick")}
          </Button>
        )}
      {wrong && <p className="design-note">{t("admin-design-colour-code-help")}</p>}
    </div>
  );
}

export function ColourControl({ label, id, value, onChange, onDone, describedBy, drawn, none = false }: ControlProps<Colour> & { /** Whether "no colour" may be chosen. */ none?: boolean }) {
  const t = useT();
  const { palette } = useSurroundings();
  const [open, setOpen] = useState(false);
  const [own, setOwn] = useState(false);
  const panel = useId();
  const css = value === undefined ? (drawn ?? "transparent") : cssOf(value, palette);
  const drawnHex = value === undefined && drawn !== undefined ? parseColour(drawn) : null;
  const names = [
    ...(Object.keys(TABLE.colours) as ColourToken[]).map((token): { key: string; colour: Colour; name: string } => ({ key: `t ${token}`, colour: { token }, name: tokenName(t, token) })),
    ...palette.site.map(({ name, title }): { key: string; colour: Colour; name: string } => ({ key: `s ${name}`, colour: { site: name }, name: title })),
  ];
  const chosen = value === undefined ? null : "token" in value ? `t ${value.token}` : "site" in value ? `s ${value.site}` : null;
  const isOwn = value !== undefined && "hex" in value && value.hex !== NO_COLOUR;
  const choose = (colour: Colour) => {
    // How much shows through is a choice of its own, and stays.
    const opacity = value !== undefined && !("hex" in value) && !("hex" in colour) ? value.opacity : undefined;
    onChange(opacity === undefined ? colour : { ...colour, opacity });
    onDone();
  };
  const now = value === undefined ? drawnHex : resolve(value, palette);
  const share = value === undefined ? 1000 : "hex" in value ? Math.round((parseColour(value.hex)?.a ?? 1) * 100) * 10 : (value.opacity ?? 1000);
  return (
    <div className="design-colour">
      <button
        id={id}
        type="button"
        className="design-colour__button"
        aria-expanded={open}
        aria-controls={open ? panel : undefined}
        aria-label={t("admin-design-colour-now", { name: label, colour: value === undefined ? t("admin-design-not-set") : colourName(t, value, palette) })}
        aria-describedby={describedBy}
        onClick={() => {
          setOpen(!open);
          setOwn(isOwn);
        }}
      >
        <Swatch css={css} />
        <span className="design-colour__name">{value === undefined ? t("admin-design-not-set") : colourName(t, value, palette)}</span>
        <svg className="design-icon design-chevron" viewBox="0 0 20 20" width="16" height="16" fill="none" stroke="currentColor" strokeWidth="1.5" aria-hidden="true">
          <path d="m6 8 4 4 4-4" />
        </svg>
      </button>
      {open && (
        <div
          id={panel}
          className="design-colour__panel"
          role="group"
          aria-label={t("admin-design-choose-colour", { name: label })}
        >
          <ul className="design-swatches" aria-label={t("admin-design-site-colours")}>
            {names.map(({ key, colour, name }) => (
              <li key={key}>
                <button type="button" aria-pressed={key === chosen} aria-label={name} title={name} onClick={() => { choose(colour); }}>
                  <Swatch css={cssOf(colour, palette)} />
                </button>
              </li>
            ))}
            {none && (
              <li>
                <button type="button" aria-pressed={value !== undefined && "hex" in value && value.hex === NO_COLOUR} aria-label={t("admin-design-no-colour")} title={t("admin-design-no-colour")} onClick={() => { choose({ hex: NO_COLOUR }); }}>
                  <span className="design-swatch design-swatch--none" aria-hidden="true" />
                </button>
              </li>
            )}
          </ul>
          <button type="button" className="design-link" aria-expanded={own} onClick={() => { setOwn(!own); }}>
            {t("admin-design-own-colour")}
          </button>
          {own && (
            <>
              {recent.length > 0 && (
                <ul className="design-swatches" aria-label={t("admin-design-recent-colours")}>
                  {recent.map((hex) => (
                    <li key={hex}>
                      <button type="button" aria-label={hex} title={hex} aria-pressed={value !== undefined && "hex" in value && value.hex === hex} onClick={() => { choose({ hex }); }}>
                        <Swatch css={hex} />
                      </button>
                    </li>
                  ))}
                </ul>
              )}
              <OwnColour
                value={now === null ? "#000000" : toHex(now)}
                onChange={(hex, gesture) => { onChange({ hex }, gesture); }}
                onDone={() => {
                  if (isOwn) {
                    remember(value.hex);
                  }
                  onDone();
                }}
              />
            </>
          )}
          {value !== undefined && !("hex" in value && value.hex === NO_COLOUR) && (
            <div className="design-field">
              <span className="design-field__label" aria-hidden="true">{t("admin-design-shows")}</span>
              <AmountControl
                label={t("admin-design-shows")}
                amount={SHARE}
                value={share}
                onDone={onDone}
                onChange={(next, gesture) => {
                  if ("hex" in value) {
                    onChange({ hex: toHex({ ...(parseColour(value.hex) ?? { r: 0, g: 0, b: 0 }), a: next / 1000 }) }, gesture);
                  } else {
                    onChange((next === 1000 ? without(value, "opacity") : { ...value, opacity: next }) as Colour, gesture);
                  }
                }}
              />
            </div>
          )}
        </div>
      )}
    </div>
  );
}
