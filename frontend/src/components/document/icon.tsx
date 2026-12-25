import { text, type Untrusted } from "./values";

/** Lines of the host's own drawings: the commands and numbers of a path, nothing else. */
const LINES = /^[MmLlHhVvCcSsAaZz\d .-]{1,2000}$/;

/** An icon of the site beside words, which say what it is: never read out. */
export function Icon({ lines, className }: { lines: unknown; className: string }) {
  return LINES.test(text(lines)) ? (
    <svg className={`ui-icon ${className}`} viewBox="0 0 24 24" aria-hidden="true" focusable="false">
      <path d={text(lines)} />
    </svg>
  ) : null;
}

const SIZES = ["medium", "large"] as const;

export function IconView({ node }: { node: Untrusted }) {
  const size = SIZES.find((known) => known === node.size) ?? "small";
  const label = text(node.label);
  return (
    <p className="ui-icon-line">
      <Icon lines={node.lines} className={`ui-icon--${size}`} />
      {text(node.text) !== "" && <span dir="auto">{text(node.text)}</span>}
      {label !== "" && <span className="visually-hidden">{label}</span>}
    </p>
  );
}
