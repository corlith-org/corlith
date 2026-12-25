import address from "../../../styles/parts-basic.css?url";
import sharedAddress from "../../../styles/parts-shared.css?url";
import activeAddress from "../../../styles/parts-active.css?url";
import valuesAddress from "../../../styles/parts-values.css?url";
import liveAddress from "../../../styles/parts-live.css?url";
import motionAddress from "../../../styles/motion.css?url";

/** All of them, in their order: the designer's canvas has them at hand. */
export const PART_SHEETS: readonly string[] = [address, sharedAddress, activeAddress, valuesAddress, liveAddress, motionAddress];

/**
 * Links the stylesheet of designed parts, on pages that have one only. React writes it once,
 * before the page's first element, however many parts ask for it: it is there without scripts,
 * and on a visit within the site the parts wait for it.
 */
export function PartsSheet() {
  return <link rel="stylesheet" href={address} precedence="parts" />;
}

/** That of the kinds in `active/holders.tsx`, asked for by each of them. */
export const ActiveSheet = () => <link rel="stylesheet" href={activeAddress} precedence="parts" />;

/** What parts and packages both show: slides, the large view, two pictures compared, a countdown. */
export const SharedSheet = () => <link rel="stylesheet" href={sharedAddress} precedence="parts" />;

/** That of the kinds in `active/values.tsx`. */
export const ValuesSheet = () => <link rel="stylesheet" href={valuesAddress} precedence="parts" />;

/** That of the kinds in `live/`. */
export const LiveSheet = () => <link rel="stylesheet" href={liveAddress} precedence="parts" />;

/** That of parts that move as they arrive. */
export const MotionSheet = () => <link rel="stylesheet" href={motionAddress} precedence="parts" />;
