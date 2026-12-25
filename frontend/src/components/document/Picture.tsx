import { isRecord, sitePath, text } from "./values";

/** A picture of this site as a document names it; nothing for one from elsewhere. */
export function Picture({ picture, eager = false }: { picture: unknown; eager?: boolean }) {
  const src = isRecord(picture) ? sitePath(picture.src) : null;
  return src === null || !isRecord(picture) ? null : <img src={src} alt={text(picture.alt)} loading={eager ? undefined : "lazy"} decoding="async" />;
}
