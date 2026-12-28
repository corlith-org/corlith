import { Link } from "@inertiajs/react";
import { useRef, useState, type SubmitEvent } from "react";
import { flushSync } from "react-dom";
import { Button } from "../../../components/Button";
import { CheckboxField, Field, FieldErrors, Fieldset } from "../../../components/Field";
import { NumberInput, Select, TextInput } from "../../../components/inputs";
import { PageHeader } from "../../../components/PageHeader";
import { ReorderControls } from "../../../components/ReorderControls";
import { useAppForm } from "../../../hooks/useAppForm";
import { useT } from "../../../hooks/useMessages";
import { messageId } from "../../../lib/messages";
import { RENDITIONS_URL, renditionUrl } from "../../../lib/routes";
import type { MediaRenditionProps, RasterFormat, RenditionStep } from "../../../types/contract";
import { OPERATION_LABELS } from "./Renditions";

type Operation = RenditionStep["op"];
type Anchor = "center" | "top_left" | "top" | "bottom";

const ANCHORS: { value: Anchor; label: string }[] = [
  { value: "center", label: messageId("admin-renditions-anchor-center") },
  { value: "top_left", label: messageId("admin-renditions-anchor-top-left") },
  { value: "top", label: messageId("admin-renditions-anchor-top") },
  { value: "bottom", label: messageId("admin-renditions-anchor-bottom") },
];

/** A step as the form holds it: every member, whichever the operation takes. `key` keeps its controls. */
interface Step {
  key: number;
  op: Operation;
  width: number | null;
  height: number | null;
  upscale: boolean;
  anchor: Anchor;
}

interface Data {
  name: string;
  label: string;
  operations: Step[];
  format: RasterFormat | "";
  quality: number | null;
}

const blank = (key: number): Step => ({ key, op: "scale", width: 800, height: null, upscale: false, anchor: "center" });

function step(of: RenditionStep, key: number): Step {
  return {
    ...blank(key),
    op: of.op,
    width: of.width,
    height: of.height,
    upscale: of.op === "scale" && of.upscale,
    anchor: of.op === "crop" ? of.anchor : "center",
  };
}

/** Only what the operation takes: the server refuses anything else. */
function sent({ op, width, height, upscale, anchor }: Step): Record<string, string | number | boolean | null> {
  return {
    op,
    width,
    height,
    ...(op === "scale" ? { upscale } : {}),
    ...(op === "crop" ? { anchor } : {}),
  };
}

export default function MediaRendition({ rendition, sample, sample_file, fixed, formats, max_side, max_operations, max_label }: MediaRenditionProps) {
  const t = useT();
  const form = useAppForm<Data>({
    name: rendition?.name ?? "",
    label: rendition?.label ?? "",
    operations: rendition === null ? [blank(0)] : rendition.operations.map(step),
    format: rendition?.format ?? "",
    quality: rendition?.quality ?? 82,
  });
  const [announcement, setAnnouncement] = useState("");
  const add = useRef<HTMLDivElement>(null);
  const steps = form.data.operations;
  const change = (operations: Step[]) => {
    form.set("operations", operations);
  };
  const onSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    form.transform((data) => ({
      name: data.name,
      label: data.label,
      operations: data.operations.map(sent),
      format: data.format === "" ? null : data.format,
      quality: data.quality,
    }));
    if (rendition === null) {
      form.submit("post", RENDITIONS_URL);
    } else {
      form.submit("put", renditionUrl(rendition.name));
    }
  };
  return (
    <>
      <PageHeader
        title={rendition === null ? t("admin-renditions-new-title") : t("admin-renditions-edit-title", { name: rendition.name })}
        actions={<Link href={RENDITIONS_URL}>{t("admin-renditions-all")}</Link>}
      />
      <p className="visually-hidden" aria-live="polite">
        {announcement}
      </p>
      <form className="form" onSubmit={onSubmit}>
        {form.error("rendition").length > 0 && <p className="field__errors">{form.error("rendition").join(" ")}</p>}
        {rendition === null && (
          <Field id="rendition-name" label={t("admin-renditions-name")} description={t("admin-renditions-name-help")} errors={form.error("name")} required>
            {(control) => (
              <TextInput
                {...control}
                pattern="[a-z][a-z0-9_]*"
                maxLength={64}
                autoCapitalize="none"
                spellCheck={false}
                value={form.data.name}
                onValueChange={(name) => {
                  form.set("name", name);
                }}
              />
            )}
          </Field>
        )}
        <Field id="rendition-label" label={t("admin-renditions-label")} errors={form.error("label")}>
          {(control) => (
            <TextInput
              {...control}
              maxLength={max_label}
              value={form.data.label}
              onValueChange={(label) => {
                form.set("label", label);
              }}
            />
          )}
        </Field>
        <h2>{t("admin-renditions-steps")}</h2>
        <FieldErrors id={undefined} errors={form.error("operations")} />
        {steps.map((one, index) => {
          const number = index + 1;
          const title = t("admin-renditions-step", { number });
          const id = `step-${one.key}`;
          const put = (next: Partial<Step>) => {
            change(steps.map((other) => (other.key === one.key ? { ...one, ...next } : other)));
          };
          const scales = one.op === "scale";
          const side = (member: "width" | "height") => (
            <Field
              id={`${id}-${member}`}
              label={member === "width" ? t("admin-renditions-width") : t("admin-renditions-height")}
              description={scales ? t("admin-renditions-scale-help", { max: max_side }) : t("admin-renditions-side-help", { max: max_side })}
              required={!scales}
            >
              {(control) => (
                <NumberInput
                  {...control}
                  integer
                  min={1}
                  max={max_side}
                  value={one[member]}
                  onValueChange={(value) => {
                    put({ [member]: value });
                  }}
                />
              )}
            </Field>
          );
          return (
            <Fieldset key={one.key} id={id} legend={title} errors={form.error(`operations.${index}`)}>
              <Field id={`${id}-op`} label={t("admin-renditions-operation")}>
                {(control) => (
                  <Select
                    {...control}
                    value={one.op}
                    options={Object.entries(OPERATION_LABELS).map(([value, label]) => ({ value, label: t(label) }))}
                    onValueChange={(op) => {
                      put({ op: op as Operation });
                    }}
                  />
                )}
              </Field>
              {side("width")}
              {side("height")}
              {scales && (
                <CheckboxField
                  id={`${id}-upscale`}
                  label={t("admin-renditions-upscale")}
                  checked={one.upscale}
                  onCheckedChange={(upscale) => {
                    put({ upscale });
                  }}
                />
              )}
              {one.op === "crop" && (
                <Field id={`${id}-anchor`} label={t("admin-renditions-anchor")}>
                  {(control) => (
                    <Select
                      {...control}
                      value={one.anchor}
                      options={ANCHORS.map((anchor) => ({ value: anchor.value, label: t(anchor.label) }))}
                      onValueChange={(anchor) => {
                        put({ anchor: anchor as Anchor });
                      }}
                    />
                  )}
                </Field>
              )}
              <ReorderControls
                index={index}
                count={steps.length}
                itemLabel={title}
                onMove={(from, to) => {
                  const next = [...steps];
                  const [moved] = next.splice(from, 1);
                  if (moved !== undefined) {
                    next.splice(to, 0, moved);
                    change(next);
                  }
                }}
                onRemove={() => {
                  // Drawn at once: the button to add a step is disabled while there are the most.
                  flushSync(() => {
                    change(steps.filter((other) => other.key !== one.key));
                  });
                  setAnnouncement(t("admin-renditions-step-removed", { number }));
                  // Its buttons are gone: the focus goes to where a step is added.
                  add.current?.querySelector("button")?.focus();
                }}
              />
            </Fieldset>
          );
        })}
        <div ref={add}>
          <Button
            disabled={steps.length >= max_operations}
            onClick={() => {
              change([...steps, blank(Math.max(-1, ...steps.map((one) => one.key)) + 1)]);
              setAnnouncement(t("admin-renditions-step-added", { number: steps.length + 1 }));
            }}
          >
            {t("admin-renditions-add-step")}
          </Button>
        </div>
        <Field id="rendition-format" label={t("admin-renditions-format")}>
          {(control) => (
            <Select
              {...control}
              value={form.data.format}
              placeholder={t("admin-renditions-format-keep")}
              options={formats.map((format) => ({ value: format, label: format.toUpperCase() }))}
              onValueChange={(format) => {
                form.set("format", format as RasterFormat | "");
              }}
            />
          )}
        </Field>
        <Field id="rendition-quality" label={t("admin-renditions-quality")} description={t("admin-renditions-quality-help")} errors={form.error("quality")} required>
          {(control) => (
            <NumberInput
              {...control}
              integer
              min={1}
              max={100}
              value={form.data.quality}
              onValueChange={(quality) => {
                form.set("quality", quality);
              }}
            />
          )}
        </Field>
        <div className="form__actions">
          <Button type="submit" variant="primary" disabled={form.processing || fixed}>
            {t("common-save")}
          </Button>
          <Link href={RENDITIONS_URL}>{t("common-cancel")}</Link>
        </div>
      </form>
      {sample !== null && sample_file !== null && rendition !== null && (
        <>
          <h2>{t("admin-renditions-sample")}</h2>
          <figure>
            <img
              className="media-preview"
              src={sample.url}
              width={sample.width}
              height={sample.height}
              alt={t("admin-renditions-sample-alt", { file: sample_file, rendition: rendition.name })}
            />
            <figcaption>{t("admin-renditions-sample-size", { width: sample.width, height: sample.height })}</figcaption>
          </figure>
        </>
      )}
    </>
  );
}
