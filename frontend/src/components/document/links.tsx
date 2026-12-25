import { cx } from "../../lib/cx";
import { Icon } from "./icon";
import { PluginLink } from "./PluginLink";
import { records, text, type Untrusted } from "./values";

const BUTTONS = ["primary", "secondary", "danger"] as const;

/** Links and buttons side by side. The icon is decoration: the words are there, seen or read out. */
export function RowOfLinks({ links, label, stacked = false }: { links: unknown; label: string; stacked?: boolean }) {
  const shown = records(links).filter((link) => text(link.text) !== "");
  return shown.length === 0 ? null : (
    <ul className={cx("ui-links", stacked && "ui-links--stacked")} aria-label={label === "" ? undefined : label}>
      {shown.map((link, index) => {
        const button = BUTTONS.find((style) => style === link.button);
        const alone = link.icon_only === true && text(link.lines) !== "";
        return (
          <li key={index}>
            <PluginLink href={link.href} current={link.current === true} className={cx("ui-links__link", button !== undefined && `btn btn--${button}`)}>
              <Icon lines={link.lines} className="" />
              <span className={alone ? "visually-hidden" : undefined} dir="auto">
                {text(link.text)}
              </span>
            </PluginLink>
          </li>
        );
      })}
    </ul>
  );
}

export function LinksView({ node }: { node: Untrusted }) {
  return <RowOfLinks links={node.links} label={text(node.label)} stacked={node.stacked === true} />;
}
