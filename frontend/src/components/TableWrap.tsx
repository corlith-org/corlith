import { useEffect, useRef, useState, type ReactNode } from "react";

/**
 * The box a table scrolls in where it is wider than its place. Then, and only then, the keyboard
 * reaches the box, so that the arrow keys scroll it, and it has the table's name.
 */
export function TableWrap({ name, children }: { name: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const [scrolls, setScrolls] = useState(false);
  useEffect(() => {
    const box = ref.current;
    if (box === null || typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(() => {
      setScrolls(box.scrollWidth > box.clientWidth);
    });
    // The table too: other rows make it wider while the box stays as it is.
    for (const watched of [box, ...box.children]) {
      observer.observe(watched);
    }
    return () => {
      observer.disconnect();
    };
  }, []);
  return (
    <div ref={ref} className="table-wrap" {...(scrolls ? { tabIndex: 0, role: "group", "aria-label": name } : {})}>
      {children}
    </div>
  );
}
