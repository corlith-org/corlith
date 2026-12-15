import { Link } from "@inertiajs/react";
import { cx } from "../lib/cx";
import type { NavLink } from "../types/contract";

function NavItem({ link }: { link: NavLink }) {
  const className = cx("nav-tree__link", link.in_trail && "nav-tree__link--trail");
  return (
    <li className={cx("nav-tree__item", link.in_trail && "nav-tree__item--trail")}>
      {link.external ? (
        <a href={link.href} className={className} rel="noopener noreferrer">
          {link.title}
        </a>
      ) : (
        <Link href={link.href} className={className} aria-current={link.active ? "page" : undefined}>
          {link.title}
        </Link>
      )}
      {link.children.length > 0 && <NavList links={link.children} nested />}
    </li>
  );
}

function NavList({ links, nested = false }: { links: readonly NavLink[]; nested?: boolean }) {
  return (
    <ul className={cx("nav-tree", nested && "nav-tree--nested")}>
      {links.map((link) => (
        <NavItem key={link.id} link={link} />
      ))}
    </ul>
  );
}

/**
 * A navigation menu as a nested list inside a labelled `nav`. Titles are text (React escapes
 * them); the page shown is marked `aria-current="page"`, the links leading to it with a class.
 */
export function NavTree({ label, links, className }: { label: string; links: readonly NavLink[]; className?: string }) {
  if (links.length === 0) {
    return null;
  }
  return (
    <nav aria-label={label} className={className}>
      <NavList links={links} />
    </nav>
  );
}
