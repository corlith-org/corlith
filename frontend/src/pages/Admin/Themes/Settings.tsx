import { Link } from "@inertiajs/react";
import type { SubmitEvent } from "react";
import { Button } from "../../../components/Button";
import { CheckboxField, Field, FieldErrors, type ControlProps } from "../../../components/Field";
import { Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT, type Translate } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { themeAdminUrl } from "../../../lib/routes";
import { contrast, isColour } from "../../../lib/theme";
import type { ThemeSettingsPayload, ThemeSettingsProps } from "../../../types/contract";

/** Messages of the design tokens' labels. */
const TOKEN_LABELS: Record<string, string> = {
  text: messageId("admin-themes-token-text"),
  muted: messageId("admin-themes-token-muted"),
  background: messageId("admin-themes-token-background"),
  surface: messageId("admin-themes-token-surface"),
  accent: messageId("admin-themes-token-accent"),
  accent_text: messageId("admin-themes-token-accent-text"),
  link: messageId("admin-themes-token-link"),
  body_font: messageId("admin-themes-token-body-font"),
  heading_font: messageId("admin-themes-token-heading-font"),
};

/** The label of design token `name` (its key when it has none). */
function tokenLabel(name: string, t: Translate): string {
  const id = TOKEN_LABELS[name];
  return id === undefined ? name : t(id);
}

/** One colour, as a picker beside the `#rrggbb` text it stands for. */
function ColourInput({ control, value, fallback, onChange }: { control: ControlProps; value: string; fallback: string; onChange: (value: string) => void }) {
  return (
    <span className="colour-input">
      <input
        type="color"
        aria-hidden="true"
        tabIndex={-1}
        value={isColour(value) ? value : fallback}
        onChange={(event) => {
          onChange(event.target.value);
        }}
      />
      <TextInput
        {...control}
        value={value}
        pattern="#[0-9a-f]{6}"
        onValueChange={(next) => {
          onChange(next.trim().toLowerCase());
        }}
      />
    </span>
  );
}

function ContrastList({ pairs, colours, minimum }: { pairs: ThemeSettingsProps["pairs"]; colours: (name: string) => string; minimum: number }) {
  const t = useT();
  return (
    <ul className="contrast-list">
      {pairs.map((pair) => {
        const ratio = contrast(colours(pair.foreground), colours(pair.background));
        const low = ratio === null || ratio < minimum;
        return (
          <li key={`${pair.foreground}-${pair.background}`} className={low ? "text-danger" : undefined}>
            {t("admin-themes-pair", { foreground: tokenLabel(pair.foreground, t), background: tokenLabel(pair.background, t) })}:{" "}
            {ratio === null ? t("admin-themes-ratio-none") : `${ratio.toFixed(2)}:1`} ({low ? t("admin-themes-too-low") : t("admin-themes-enough")})
          </li>
        );
      })}
    </ul>
  );
}

export default function ThemeSettings({ package: theme, dark, dark_declared, tokens, fonts, options, pairs, minimum_contrast, logo, images }: ThemeSettingsProps) {
  const t = useT();
  const form = useAppForm<ThemeSettingsPayload>({
    tokens: Object.fromEntries(tokens.map((token) => [token.name, token.value])),
    options: Object.fromEntries(options.map((option) => [option.name, option.value])),
    logo,
    dark,
  });
  const darkOn = dark_declared || Object.keys(form.data.dark).length > 0;
  const darkColour = (name: string) => form.data.dark[name] ?? tokens.find((token) => token.name === name)?.dark_default ?? "";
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
      <PageHeader title={t("admin-themes-settings-title", { id: theme.id })} description={t("admin-themes-settings-description")} />
      <p>
        <Link href={themeAdminUrl()}>{t("admin-themes-settings-back")}</Link>
      </p>
      <form className="form card" onSubmit={onSubmit}>
        <h2>{t("admin-themes-colours")}</h2>
        {colours.map((token) => {
          const value = form.data.tokens[token.name] ?? token.value;
          return (
            <Field
              key={token.name}
              id={`token-${token.name}`}
              label={tokenLabel(token.name, t)}
              description={t("admin-themes-default", { value: token.default })}
              errors={form.error(`tokens.${token.name}`)}
            >
              {(control) => (
                <ColourInput
                  control={control}
                  value={value}
                  fallback={token.default}
                  onChange={(next) => {
                    setToken(token.name, next);
                  }}
                />
              )}
            </Field>
          );
        })}
        <h3>{t("admin-themes-contrast")}</h3>
        <FieldErrors id="tokens-error" errors={form.error("tokens")} />
        <ContrastList pairs={pairs} minimum={minimum_contrast} colours={(name) => form.data.tokens[name] ?? ""} />
        <h2>{t("admin-themes-dark")}</h2>
        {dark_declared ? (
          <p>{t("admin-themes-dark-declared")}</p>
        ) : (
          <CheckboxField
            id="dark-own"
            label={t("admin-themes-dark-own")}
            description={t("admin-themes-dark-own-help")}
            checked={darkOn}
            onCheckedChange={(checked) => {
              form.set("dark", checked ? Object.fromEntries(colours.map((token) => [token.name, token.dark_default ?? token.value])) : {});
            }}
          />
        )}
        {darkOn && (
          <>
            {colours.map((token) => (
              <Field
                key={token.name}
                id={`dark-${token.name}`}
                label={t("admin-themes-dark-label", { token: tokenLabel(token.name, t) })}
                description={t("admin-themes-default", { value: token.dark_default ?? "" })}
                errors={form.error(`dark.${token.name}`)}
              >
                {(control) => (
                  <ColourInput
                    control={control}
                    value={darkColour(token.name)}
                    fallback={token.dark_default ?? "#000000"}
                    onChange={(next) => {
                      form.update((previous) => ({ ...previous, dark: { ...previous.dark, [token.name]: next } }));
                    }}
                  />
                )}
              </Field>
            ))}
            <h3>{t("admin-themes-dark-contrast")}</h3>
            <FieldErrors id="dark-error" errors={form.error("dark")} />
            <ContrastList pairs={pairs} minimum={minimum_contrast} colours={darkColour} />
          </>
        )}
        <h2>{t("admin-themes-fonts")}</h2>
        {fontTokens.map((token) => (
          <Field key={token.name} id={`token-${token.name}`} label={tokenLabel(token.name, t)} errors={form.error(`tokens.${token.name}`)}>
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
        {options.length > 0 && <h2>{t("admin-themes-options")}</h2>}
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
        <h2>{t("admin-themes-logo")}</h2>
        <Field id="logo" label={t("admin-themes-logo")} description={t("admin-themes-logo-help")} errors={form.error("logo")}>
          {(control) => (
            <Select
              {...control}
              value={form.data.logo ?? ""}
              placeholder={t("admin-themes-no-logo")}
              options={images.map((image) => ({ value: image.id, label: image.filename }))}
              onValueChange={(next) => {
                form.set("logo", next === "" ? null : next);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing}>
            {t("admin-plugins-settings-save")}
          </Button>
        </div>
      </form>
    </>
  );
}
