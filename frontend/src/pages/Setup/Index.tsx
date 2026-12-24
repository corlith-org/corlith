import { Link, router } from "@inertiajs/react";
import { useEffect, useRef, useState, type HTMLInputAutoCompleteAttribute, type ReactNode, type SubmitEvent } from "react";
import { Button } from "../../components/Button";
import { Notice } from "../../components/display";
import { CheckboxField, Field, Fieldset } from "../../components/Field";
import { Select, TextInput } from "../../components/inputs";
import { PageHeader } from "../../components/PageHeader";
import { useBrowserZone } from "../../components/TimeZoneForm";
import { useAppForm, type AppForm } from "../../hooks/useAppForm";
import { useT, type Translate } from "../../hooks/useMessages";
import { useShared } from "../../hooks/useShared";
import { errorList } from "../../lib/errors";
import { LOGIN_URL, SETUP_STATE_URL, SETUP_TAKE_OVER_URL, SETUP_URL, setupStepUrl } from "../../lib/routes";
import type {
  SetupAdministrator,
  SetupDatabase,
  SetupLanguage,
  SetupMail,
  SetupProps,
  SetupSite,
  SetupStart,
  SetupStepName,
} from "../../types/contract";

function stepName(step: SetupStepName, t: Translate): string {
  switch (step) {
    case "language":
      return t("setup-language");
    case "database":
      return t("setup-database");
    case "site":
      return t("setup-site");
    case "mail":
      return t("setup-mail");
    case "start":
      return t("setup-start");
    case "administrator":
      return t("setup-administrator");
  }
}

/** The keys of `T` whose values are text. */
type TextKey<T> = { [K in keyof T]-?: T[K] extends string ? K : never }[keyof T] & string;

interface TextProps<T extends object> {
  form: AppForm<T>;
  step: SetupStepName;
  name: TextKey<T>;
  label: string;
  description?: string;
  required?: boolean;
  type?: "text" | "email" | "url" | "password";
  autoComplete?: HTMLInputAutoCompleteAttribute;
  list?: string;
  numeric?: boolean;
}

/** One line of text of a step; the server's problems with it have the key `step.name`. */
function TextField<T extends object>({ form, step, name, label, description, required = false, type = "text", autoComplete = "off", list, numeric = false }: TextProps<T>) {
  return (
    <Field id={name} label={label} description={description} errors={form.error(`${step}.${name}`)} required={required}>
      {(control) => (
        <TextInput
          {...control}
          type={type}
          list={list}
          autoComplete={autoComplete}
          autoCapitalize="none"
          spellCheck={false}
          inputMode={numeric ? "numeric" : undefined}
          value={form.data[name] as string}
          onValueChange={(value) => {
            form.set(name, value as T[typeof name]);
          }}
        />
      )}
    </Field>
  );
}

/** Two or three answers to choose one from, all in sight. */
function Choice({ id, legend, value, onChange, errors, options }: {
  id: string;
  legend: string;
  value: string;
  onChange: (value: string) => void;
  errors: readonly string[];
  options: readonly { value: string; label: string; description?: string }[];
}) {
  return (
    <Fieldset id={id} legend={legend} errors={errors} required>
      <div className="radio-list">
        {options.map((option) => (
          <div key={option.value}>
            <label className="radio-list__item">
              <input
                type="radio"
                name={id}
                value={option.value}
                checked={value === option.value}
                aria-describedby={option.description === undefined ? undefined : `${id}-${option.value}-description`}
                onChange={() => {
                  onChange(option.value);
                }}
              />{" "}
              {option.label}
            </label>
            {option.description !== undefined && (
              <p id={`${id}-${option.value}-description`} className="field__description setup__option">
                {option.description}
              </p>
            )}
          </div>
        ))}
      </div>
    </Fieldset>
  );
}

/** Put the keyboard on the first answer that has a problem, else on what says so. */
function focusFirstProblem(form: HTMLFormElement | null): void {
  const problem = form?.querySelector<HTMLElement>('[aria-invalid="true"], .field--invalid input, .field--invalid select, [data-problem]');
  problem?.focus();
}

/** The form around one step, its button, and what is wrong with no answer of its own. */
function StepForm<T extends object>({ form, step, last = false, children }: { form: AppForm<T>; step: SetupStepName; last?: boolean; children: ReactNode }) {
  const t = useT();
  const { errors } = useShared();
  const element = useRef<HTMLFormElement>(null);
  const others = Object.keys(errors).filter((key) => key !== step && !key.startsWith(`${step}.`));
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.submit("post", setupStepUrl(step), {
      onError: () => {
        // Once the page with the problems is drawn.
        requestAnimationFrame(() => {
          focusFirstProblem(element.current);
        });
      },
    });
  };
  return (
    <form ref={element} className="form" onSubmit={onSubmit}>
      {others.length > 0 && (
        <div data-problem tabIndex={-1}>
          <Notice level="error" title={t("setup-problem")}>
            {others.map((key) => {
              const [of = ""] = key.split(".");
              return (
                <p key={key}>
                  {errorList(errors, key).join(" ")} {of !== "form" && <Link href={`${SETUP_URL}?step=${of}`}>{t("setup-problem-change")}</Link>}
                </p>
              );
            })}
          </Notice>
        </div>
      )}
      {children}
      {last && form.processing && <p role="status">{t("setup-working")}</p>}
      <div className="form__actions">
        <Button type="submit" variant="primary" disabled={form.processing}>
          {last ? t("setup-finish") : t("setup-continue")}
        </Button>
      </div>
    </form>
  );
}

function LanguageStep({ answers }: { answers: SetupLanguage }) {
  const t = useT();
  const { language } = useShared();
  const form = useAppForm(answers);
  return (
    <StepForm form={form} step="language">
      <Choice
        id="language"
        legend={t("setup-language-label")}
        value={form.data.language}
        onChange={(value) => {
          form.set("language", value);
        }}
        errors={form.error("language")}
        options={(language?.enabled ?? []).map(({ code, name }) => ({ value: code, label: name }))}
      />
    </StepForm>
  );
}

/** Names of products: the same in every language. */
const PRODUCTS = { sqlite: "SQLite", postgres: "PostgreSQL", mysql: "MySQL", mariadb: "MariaDB" } as const;

function DatabaseStep({ answers: { has_password, ...answers } }: { answers: SetupDatabase }) {
  const t = useT();
  const form = useAppForm({ ...answers, password: "" });
  const field = { form, step: "database" } as const;
  return (
    <StepForm form={form} step="database">
      <Choice
        id="kind"
        legend={t("setup-database-kind")}
        value={form.data.kind}
        onChange={(value) => {
          form.set("kind", value);
        }}
        errors={form.error("database.kind")}
        options={[
          { value: "sqlite", label: PRODUCTS.sqlite, description: t("setup-database-sqlite") },
          { value: "postgres", label: PRODUCTS.postgres },
          { value: "mysql", label: PRODUCTS.mysql },
          { value: "mariadb", label: PRODUCTS.mariadb },
        ]}
      />
      {form.data.kind === "sqlite" ? (
        <TextField {...field} name="path" label={t("setup-database-path")} description={t("setup-database-path-description")} required />
      ) : (
        <>
          <TextField {...field} name="host" label={t("setup-host")} required />
          <TextField {...field} name="port" label={t("setup-port")} description={t("setup-port-description")} numeric />
          <TextField {...field} name="name" label={t("setup-database-name")} description={t("setup-database-name-description")} required />
          <TextField {...field} name="user" label={t("setup-username")} required />
          <TextField {...field} name="password" label={t("setup-password")} description={has_password ? t("setup-password-kept") : undefined} type="password" />
        </>
      )}
    </StepForm>
  );
}

function SiteStep({ answers: { asks, ...answers } }: { answers: SetupSite }) {
  const t = useT();
  const form = useAppForm(answers);
  const field = { form, step: "site" } as const;
  const own = useBrowserZone();
  const [chosen, choose] = useState(answers.time_zone !== "");
  const zone = chosen ? form.data.time_zone : form.data.time_zone || own;
  form.transform((data) => ({ ...data, time_zone: zone }));
  const plain = form.data.address.trim().toLowerCase().startsWith("http://");
  return (
    <StepForm form={form} step="site">
      {asks.name && <TextField {...field} name="name" label={t("setup-site-name")} required />}
      {asks.address && (
        <>
          <TextField {...field} name="address" label={t("setup-site-address")} description={t("setup-site-address-description")} type="url" required />
          {plain && (
            <CheckboxField
              id="insecure"
              label={t("setup-site-insecure")}
              description={t("setup-site-insecure-description")}
              checked={form.data.insecure}
              onCheckedChange={(checked) => {
                form.set("insecure", checked);
              }}
              errors={form.error("site.insecure")}
            />
          )}
        </>
      )}
      <Field id="time_zone" label={t("setup-site-zone")} description={t("setup-site-zone-description")} errors={form.error("site.time_zone")} required>
        {(control) => (
          <TextInput
            {...control}
            list="time-zones"
            autoComplete="off"
            value={zone}
            onValueChange={(value) => {
              choose(true);
              form.set("time_zone", value);
            }}
          />
        )}
      </Field>
      <datalist id="time-zones">
        {own !== "" && Intl.supportedValuesOf("timeZone").map((value) => <option key={value} value={value} />)}
      </datalist>
      {asks.proxy && (
        <>
          <Choice
            id="reached"
            legend={t("setup-site-reached")}
            value={form.data.reached}
            onChange={(value) => {
              form.set("reached", value);
            }}
            errors={form.error("site.reached")}
            options={[
              { value: "direct", label: t("setup-site-direct") },
              { value: "proxy", label: t("setup-site-proxy"), description: t("setup-site-proxy-description") },
            ]}
          />
          {form.data.reached === "proxy" && (
            <TextField {...field} name="proxy" label={t("setup-site-proxy-address")} description={t("setup-site-proxy-address-description")} required />
          )}
        </>
      )}
    </StepForm>
  );
}

function MailStep({ answers: { has_password, ...answers } }: { answers: SetupMail }) {
  const t = useT();
  const form = useAppForm({ ...answers, password: "" });
  const field = { form, step: "mail" } as const;
  return (
    <StepForm form={form} step="mail">
      <Choice
        id="transport"
        legend={t("setup-mail-how")}
        value={form.data.transport}
        onChange={(value) => {
          form.set("transport", value);
        }}
        errors={form.error("mail.transport")}
        options={[
          { value: "later", label: t("setup-mail-later"), description: t("setup-mail-later-description") },
          { value: "smtp", label: t("setup-mail-smtp") },
        ]}
      />
      {form.data.transport === "smtp" && (
        <>
          <TextField {...field} name="host" label={t("setup-host")} required />
          <Field id="tls" label={t("setup-mail-tls")} errors={form.error("mail.tls")} required>
            {(control) => (
              <Select
                {...control}
                value={form.data.tls}
                onValueChange={(value) => {
                  form.set("tls", value);
                }}
                options={[
                  { value: "start_tls", label: t("setup-mail-start-tls") },
                  { value: "implicit", label: t("setup-mail-implicit") },
                ]}
              />
            )}
          </Field>
          <TextField {...field} name="port" label={t("setup-port")} description={t("setup-port-description")} numeric />
          <TextField {...field} name="username" label={t("setup-username")} />
          <TextField {...field} name="password" label={t("setup-password")} description={has_password ? t("setup-password-kept") : undefined} type="password" />
          <TextField {...field} name="from" label={t("setup-mail-from")} description={t("setup-mail-from-description")} type="email" required />
        </>
      )}
    </StepForm>
  );
}

function StartStep({ answers }: { answers: SetupStart }) {
  const t = useT();
  const form = useAppForm(answers);
  return (
    <StepForm form={form} step="start">
      <Choice
        id="start"
        legend={t("setup-start-label")}
        value={form.data.start}
        onChange={(value) => {
          form.set("start", value);
        }}
        errors={form.error("start")}
        options={[
          { value: "empty", label: t("setup-start-empty"), description: t("setup-start-empty-description") },
          { value: "example", label: t("setup-start-example"), description: t("setup-start-example-description") },
        ]}
      />
    </StepForm>
  );
}

function AdministratorStep({ answers }: { answers: SetupAdministrator }) {
  const t = useT();
  const form = useAppForm({ ...answers, password: "" });
  const field = { form, step: "administrator" } as const;
  const [shown, show] = useState(false);
  return (
    <StepForm form={form} step="administrator" last>
      <TextField {...field} name="username" label={t("setup-username")} autoComplete="username" required />
      <TextField {...field} name="email" label={t("setup-administrator-email")} type="email" autoComplete="email" required />
      <TextField
        {...field}
        name="password"
        label={t("setup-password")}
        description={t("setup-administrator-password-description")}
        type={shown ? "text" : "password"}
        autoComplete="new-password"
        required
      />
      <CheckboxField id="show-password" label={t("setup-administrator-show")} checked={shown} onCheckedChange={show} />
      <p>{t("setup-administrator-two-step")}</p>
    </StepForm>
  );
}

/** Milliseconds between two looks at whether the site is there. */
const LOOK_EVERY = 2000;

/** The site is being set up, for a page that was opened or loaded again meanwhile. */
function Working() {
  const t = useT();
  useEffect(() => {
    const look = async () => {
      const response = await fetch(SETUP_STATE_URL).catch(() => null);
      if (response === null) {
        return;
      }
      if (!response.ok) {
        // The setup is gone: the site is there.
        window.location.assign(LOGIN_URL);
      } else if (!((await response.json()) as { busy: boolean }).busy) {
        router.visit(SETUP_URL);
      }
    };
    const timer = setInterval(() => void look(), LOOK_EVERY);
    return () => {
      clearInterval(timer);
    };
  }, []);
  return (
    <p role="status">
      {t("setup-working")} {t("setup-working-elsewhere")}
    </p>
  );
}

function StepBody(props: SetupProps) {
  switch (props.step) {
    case "language":
      return <LanguageStep answers={props.answers} />;
    case "database":
      return <DatabaseStep answers={props.answers} />;
    case "site":
      return <SiteStep answers={props.answers} />;
    case "mail":
      return <MailStep answers={props.answers} />;
    case "start":
      return <StartStep answers={props.answers} />;
    case "administrator":
      return <AdministratorStep answers={props.answers} />;
  }
}

/** Leave the setup to another browser: the server writes a code for it where the first one was. */
function TakeOver({ ready }: { ready: boolean }) {
  const t = useT();
  return (
    <>
      <div role="status">
        {ready && (
          <Notice level="info" title={t("setup-take-over-title")}>
            <p>{t("setup-take-over-ready")}</p>
          </Notice>
        )}
      </div>
      {!ready && (
        <div className="form__actions">
          <Button
            aria-describedby="take-over-description"
            onClick={() => {
              // What is typed already stays.
              router.post(SETUP_TAKE_OVER_URL, {}, { preserveState: true, preserveScroll: true });
            }}
          >
            {t("setup-take-over")}
          </Button>
          <p id="take-over-description" className="field__description">
            {t("setup-take-over-description")}
          </p>
        </div>
      )}
    </>
  );
}

/** `corlith setup` in the browser: one step at a time. */
export default function SetupIndex(props: SetupProps) {
  const t = useT();
  const { step, steps, busy, exposed, take_over } = props;
  const number = steps.findIndex(({ name }) => name === step) + 1;
  const top = useRef<HTMLDivElement>(null);
  const before = useRef(step);
  useEffect(() => {
    // The next step is another page to whoever hears it: begin at its heading.
    if (before.current !== step) {
      before.current = step;
      top.current?.focus();
    }
  }, [step]);
  if (busy) {
    return (
      <>
        <PageHeader title={t("setup-title")} />
        <Working />
      </>
    );
  }
  return (
    <>
      <nav aria-label={t("setup-steps")}>
        <ol className="setup__steps">
          {steps.map(({ name, done }) => (
            <li key={name} aria-current={name === step ? "step" : undefined}>
              {done && name !== step ? <Link href={`${SETUP_URL}?step=${name}`}>{stepName(name, t)}</Link> : stepName(name, t)}
            </li>
          ))}
        </ol>
      </nav>
      <div ref={top} tabIndex={-1} className="setup__top">
        <PageHeader title={stepName(step, t)} description={t("setup-step", { number, count: steps.length })} />
      </div>
      {exposed && (
        <Notice level="warning" title={t("setup-exposed-title")}>
          <p>{t("setup-exposed")}</p>
        </Notice>
      )}
      <StepBody key={step} {...props} />
      <TakeOver ready={take_over} />
    </>
  );
}
