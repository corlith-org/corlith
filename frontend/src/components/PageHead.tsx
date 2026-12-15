import { Head } from "@inertiajs/react";
import type { Layout } from "../types/contract";

export interface PageHeadProps {
  /** The server's layout data; `undefined`: use the fallbacks. */
  layout: Layout | undefined;
  fallback: { title: string; description: string; ogTitle: string; ogType: "website" | "article" };
}

/**
 * The head of a public page: title, canonical address, description, robots and Open Graph
 * tags from `layout.meta`. Every value is text that the renderer escapes, never markup.
 */
export function PageHead({ layout, fallback }: PageHeadProps) {
  if (layout === undefined) {
    return (
      <Head title={fallback.title}>
        <meta name="description" content={fallback.description} />
        <meta property="og:title" content={fallback.ogTitle} />
        <meta property="og:type" content={fallback.ogType} />
      </Head>
    );
  }
  const { meta } = layout;
  return (
    <Head title={meta.title}>
      <link rel="canonical" href={layout.canonical_url} />
      {(layout.alternates ?? []).map((alternate) => (
        <link key={alternate.hreflang} rel="alternate" hrefLang={alternate.hreflang} href={alternate.href} />
      ))}
      {meta.description !== "" && <meta name="description" content={meta.description} />}
      {meta.noindex && <meta name="robots" content="noindex" />}
      <meta property="og:title" content={meta.og.title} />
      {meta.og.description !== "" && <meta property="og:description" content={meta.og.description} />}
      <meta property="og:type" content={meta.og.type} />
      <meta property="og:url" content={meta.og.url} />
      <meta property="og:site_name" content={meta.og.site_name} />
    </Head>
  );
}
