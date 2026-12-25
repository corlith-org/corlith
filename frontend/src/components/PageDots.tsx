/** A list of the boxes at the top of a designed page, a dot each at the side of the window: where one is, and the way to the others. */
import { useEffect, useRef, useState } from "react";
import { useT } from "../hooks/useMessages";

interface Stop {
  id: string;
  name: string;
}

const BOXES = "main .composition--designed:not(.composition *) > .part-box";

/** The boxes of the page in `doc` that say what they are: by their label, or by the first title in them. One without a name to lead to gets one. */
function stopsOf(doc: Document): Stop[] {
  return Array.from(doc.querySelectorAll(BOXES)).flatMap((box, index) => {
    const name = (box.getAttribute("aria-label") ?? box.querySelector("h1, h2, h3, h4, h5, h6, [data-level]")?.textContent ?? "").trim();
    if (name === "") {
      return [];
    }
    // `part-` begins no name an owner can give.
    box.id ||= `part-stop-${index + 1}`;
    return [{ id: box.id, name }];
  });
}

export default function PageDots() {
  const t = useT();
  const list = useRef<HTMLElement>(null);
  const [stops, setStops] = useState<Stop[]>([]);
  const [now, setNow] = useState<string>();

  useEffect(() => {
    const doc = list.current?.ownerDocument;
    const view = doc?.defaultView;
    if (!doc || !view) {
      return;
    }
    const found = stopsOf(doc);
    setStops(found);
    if (!("IntersectionObserver" in view)) {
      return;
    }
    // The one that crosses the middle of the window.
    const watch = new view.IntersectionObserver(
      (entries) => {
        const entered = entries.find((entry) => entry.isIntersecting);
        if (entered !== undefined) {
          setNow(entered.target.id);
        }
      },
      { rootMargin: "-50% 0px -50% 0px" },
    );
    for (const { id } of found) {
      const box = doc.getElementById(id);
      if (box !== null) {
        watch.observe(box);
      }
    }
    return () => {
      watch.disconnect();
    };
  }, []);

  return (
    <nav ref={list} aria-label={t("ui-shell-sections")} hidden={stops.length < 2} className="page-dots">
      <ul>
        {stops.map(({ id, name }) => (
          <li key={id}>
            <a href={`#${id}`} aria-current={id === now ? "true" : undefined}>
              <span>{name}</span>
            </a>
          </li>
        ))}
      </ul>
    </nav>
  );
}
