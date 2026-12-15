import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field, FieldErrors } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { themeAdminUrl } from "../../../lib/routes";
import { contrast, isColour } from "../../../lib/theme";
import type { ThemeSettingsPayload, ThemeSettingsProps } from "../../../types/contract";

/** User-visible text of the page, in one place. */
export const SETTINGS_TEXT = {
  title: (id: string) => `Settings of ${id}`,
  description: "Colours and fonts are checked when you save: text that would be hard to read (below WCAG AA contrast) is refused.",
  back: "Back to themes",
  colours: "Colours",
  fonts: "Fonts",
  options: "Options",
  logo: "Logo",
  noLogo: "No logo",
  logoHelp: "A public image of the media library, shown beside the site's name.",
  contrast: "Contrast",
  pair: (foreground: string, background: string) => `${TOKEN_LABELS[foreground] ?? foreground} on ${TOKEN_LABELS[background] ?? background}`,
  ratio: (ratio: number | null) => (ratio === null ? "not a colour" : `${ratio.toFixed(2)}:1`),
  tooLow: "too low",
  enough: "enough",
  save: "Save settings",
  defaultValue: (value: string) => `Default: ${value}`,
};

/** Labels of the design tokens. */
export const TOKEN_LABELS: Record<string, string> = {
  text: "Text",
  muted: "Secondary text",
  background: "Background",
  surface: "Surfaces",
  accent: "Accent",
  accent_text: "Text on the accent",
  link: "Links",
  body_font: "Body text",
  heading_font: "Headings",
};

export default function ThemeSettings({ package: theme, tokens, fonts, options, pairs, minimum_contrast, logo, images }: ThemeSettingsProps) {
  const form = useAppForm<ThemeSettingsPayload>({
    tokens: Object.fromEntries(tokens.map((token) => [token.name, token.value])),
    options: Object.fromEntries(options.map((option) => [option.name, option.value])),
    logo,
  });
  const setToken = (name: string, value: string) => {
    form.update((previous) => ({ ...previous, tokens: { ...previous.tokens, [name]: value } }));
  };
  const setOption = (name: string, value: string | boolean) => {
    form.update((previous) => ({ ...previous, options: { ...previous.options, [name]: value } }));
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("put", themeAdminUrl(theme.id, "settings"));
  };
  const colours = tokens.filter((token) => token.kind === "colour");
  const fontTokens = tokens.filter((token) => token.kind === "font");
  return (
    <>
      <PageHeader title={SETTINGS_TEXT.title(theme.id)} description={SETTINGS_TEXT.description} />
      <p>
        <Link href={themeAdminUrl()}>{SETTINGS_TEXT.back}</Link>
      </p>
      <form className="form card" onSubmit={onSubmit}>
        <h2>{SETTINGS_TEXT.colours}</h2>
        {colours.map((token) => {
          const value = form.data.tokens[token.name] ?? token.value;
          return (
            <Field
              key={token.name}
              id={`token-${token.name}`}
              label={TOKEN_LABELS[token.name] ?? token.name}
              description={SETTINGS_TEXT.defaultValue(token.default)}
              errors={form.error(`tokens.${token.name}`)}
            >
              {(control) => (
                <span className="colour-input">
                  <input
                    type="color"
                    aria-hidden="true"
                    tabIndex={-1}
                    value={isColour(value) ? value : token.default}
                    onChange={(event) => {
                      setToken(token.name, event.target.value);
                    }}
                  />
                  <TextInput
                    {...control}
                    value={value}
                    pattern="#[0-9a-f]{6}"
                    onValueChange={(next) => {
                      setToken(token.name, next.trim().toLowerCase());
                    }}
                  />
                </span>
              )}
            </Field>
          );
        })}
        <h3>{SETTINGS_TEXT.contrast}</h3>
        <FieldErrors id="tokens-error" errors={form.error("tokens")} />
        <ul className="contrast-list">
          {pairs.map((pair) => {
            const ratio = contrast(form.data.tokens[pair.foreground] ?? "", form.data.tokens[pair.background] ?? "");
            const low = ratio === null || ratio < minimum_contrast;
            return (
              <li key={`${pair.foreground}-${pair.background}`} className={low ? "text-danger" : undefined}>
                {SETTINGS_TEXT.pair(pair.foreground, pair.background)}: {SETTINGS_TEXT.ratio(ratio)} ({low ? SETTINGS_TEXT.tooLow : SETTINGS_TEXT.enough})
              </li>
            );
          })}
        </ul>
        <h2>{SETTINGS_TEXT.fonts}</h2>
        {fontTokens.map((token) => (
          <Field key={token.name} id={`token-${token.name}`} label={TOKEN_LABELS[token.name] ?? token.name} errors={form.error(`tokens.${token.name}`)}>
            {(control) => (
              <Select
                {...control}
                value={form.data.tokens[token.name] ?? token.value}
                options={fonts.map((font) => ({ value: font, label: font }))}
                onValueChange={(next) => {
                  setToken(token.name, next);
                }}
              />
            )}
          </Field>
        ))}
        {options.length > 0 && <h2>{SETTINGS_TEXT.options}</h2>}
        {options.map((option) =>
          option.kind === "boolean" ? (
            <CheckboxField
              key={option.name}
              id={`option-${option.name}`}
              label={option.title}
              description={option.description}
              checked={form.data.options[option.name] === true}
              onCheckedChange={(checked) => {
                setOption(option.name, checked);
              }}
              errors={form.error(`options.${option.name}`)}
            />
          ) : (
            <Field key={option.name} id={`option-${option.name}`} label={option.title} description={option.description} errors={form.error(`options.${option.name}`)}>
              {(control) => (
                <Select
                  {...control}
                  value={String(form.data.options[option.name] ?? option.default)}
                  options={option.choices.map((choice) => ({ value: choice, label: choice }))}
                  onValueChange={(next) => {
                    setOption(option.name, next);
                  }}
                />
              )}
            </Field>
          ),
        )}
        <h2>{SETTINGS_TEXT.logo}</h2>
        <Field id="logo" label={SETTINGS_TEXT.logo} description={SETTINGS_TEXT.logoHelp} errors={form.error("logo")}>
          {(control) => (
            <Select
              {...control}
              value={form.data.logo ?? ""}
              placeholder={SETTINGS_TEXT.noLogo}
              options={images.map((image) => ({ value: image.id, label: image.filename }))}
              onValueChange={(next) => {
                form.set("logo", next === "" ? null : next);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {SETTINGS_TEXT.save}
          </Button>
        </div>
      </form>
    </>
  );
}
