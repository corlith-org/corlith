import { RowOfLinks } from "./links";
import { PluginLink } from "./PluginLink";
import { isRecord, sitePath, text, type Untrusted } from "./values";

/** Who somebody is. Every text is text: nothing here is markup, and nothing is a quotation. */
export function PersonView({ node }: { node: Untrusted }) {
  const picture = isRecord(node.picture) ? node.picture : undefined;
  const src = picture === undefined ? null : sitePath(picture.src);
  const name = text(node.name);
  return (
    <div className="ui-card ui-person">
      <div className="ui-person__who">
        {src !== null && <img src={src} alt={text(picture?.alt)} width={56} height={56} loading="lazy" decoding="async" />}
        <div>
          <p className="ui-person__name" dir="auto">
            {node.href === undefined ? name : <PluginLink href={node.href}>{name}</PluginLink>}
          </p>
          {text(node.role) !== "" && <p dir="auto">{text(node.role)}</p>}
        </div>
      </div>
      {text(node.text) !== "" && (
        <p className="prewrap" dir="auto">
          {text(node.text)}
        </p>
      )}
      <RowOfLinks links={node.links} label={name} />
    </div>
  );
}
