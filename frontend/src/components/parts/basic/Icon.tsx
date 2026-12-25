/** An icon beside words, for the parts and for what packages show: small, since both load it. */
import { Suspense } from "react";
import { cx } from "../../../lib/cx";
import type { IconChoice } from "../../../types/design";
import { icons, useChunk } from "./chunk";

function IconDrawing(props: { icon: IconChoice; drawn?: boolean }) {
  const { Drawing: Drawn } = useChunk(icons);
  return <Drawn {...props} />;
}

/** An icon of the core's set beside words; nothing for one that is not there. Its place is kept while it is fetched. */
export function Icon({ icon, className, drawn }: { icon: IconChoice; className?: string; drawn?: boolean }) {
  return (
    <span className={cx("part-drawing", className)} aria-hidden="true">
      <Suspense fallback={null}>
        <IconDrawing icon={icon} drawn={drawn} />
      </Suspense>
    </span>
  );
}
