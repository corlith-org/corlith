import { PluginLink } from "./PluginLink";
import { RatingView } from "./small";
import { isRecord, number, sitePath, text, type Untrusted } from "./values";

/**
 * What a person said and who they are. The words are alone in the `blockquote`; the name, the
 * portrait and the stars are its caption. Every text is text: nothing here is markup.
 */
export function QuoteView({ node }: { node: Untrusted }) {
  const picture = isRecord(node.picture) ? node.picture : undefined;
  const src = picture === undefined ? null : sitePath(picture.src);
  const name = text(node.name);
  const [first = "", ...rest] = text(node.detail).split("\n");
  const source = text(node.source);
  const rating = number(node.rating);
  // The link is on the first line of the detail; without a detail, on the name.
  const linked = (words: string, here: boolean) => (here && node.href !== undefined ? <PluginLink href={node.href}>{words}</PluginLink> : words);
  return (
    <figure className="ui-card ui-quote">
      {text(node.title) !== "" && (
        <p className="ui-quote__title" dir="auto">
          {text(node.title)}
        </p>
      )}
      <blockquote dir="auto">
        <p className="prewrap">{text(node.text)}</p>
      </blockquote>
      <figcaption>
        <div className="ui-quote__who">
          {src !== null && <img src={src} alt={text(picture?.alt)} width={56} height={56} loading="lazy" decoding="async" />}
          <div>
            {name !== "" && (
              <p className="ui-quote__name" dir="auto">
                {linked(name, first === "")}
              </p>
            )}
            {first !== "" && <p dir="auto">{linked(first, true)}</p>}
            {rest.length > 0 && (
              <p className="prewrap" dir="auto">
                {rest.join("\n")}
              </p>
            )}
            {source !== "" && (
              <p className="ui-quote__source" dir="auto">
                {source}
              </p>
            )}
          </div>
        </div>
        {rating !== undefined && <RatingView node={{ value: rating, max: 5 }} />}
      </figcaption>
    </figure>
  );
}
