import type { ReactNode } from "react";
import { useWord } from "./context";
import { PluginLink } from "./PluginLink";

/**
 * `text` with each of `links` where its words first stand. It opens beside the page: what is typed
 * in the form around it would be lost.
 */
export function Linked({ text, links }: { text: string; links: readonly { text: string; href: unknown }[] }): ReactNode {
  const word = useWord();
  const [link, ...rest] = links;
  const at = link === undefined || link.text === "" ? -1 : text.indexOf(link.text);
  if (link === undefined) {
    return text;
  }
  if (at < 0) {
    return <Linked text={text} links={rest} />;
  }
  return (
    <>
      <Linked text={text.slice(0, at)} links={rest} />
      <PluginLink href={link.href} beside={word("opens-beside")}>
        {link.text}
      </PluginLink>
      <Linked text={text.slice(at + link.text.length)} links={rest} />
    </>
  );
}
