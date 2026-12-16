import { useT } from "../hooks/useMessages";

const QUIET_ZONE = 4;

export interface QrCodeProps {
  /** The rows of the symbol: "1" is a dark module, anything else light. */
  modules: readonly string[];
  /** The accessible name (the page's own text when omitted). */
  label?: string;
}

/**
 * The path of every dark module, as horizontal runs (`M x y h n v1 h-n z`). Coordinates are
 * in modules, shifted by the quiet zone.
 */
export function qrPath(modules: readonly string[]): string {
  const runs: string[] = [];
  modules.forEach((row, y) => {
    for (const run of row.matchAll(/1+/g)) {
      runs.push(`M${String(run.index + QUIET_ZONE)} ${String(y + QUIET_ZONE)}h${String(run[0].length)}v1h-${String(run[0].length)}z`);
    }
  });
  return runs.join("");
}

/**
 * A QR code drawn inline as one SVG path: no image, no request, no style attribute (the
 * content security policy allows none). Dark modules on white, with the four-module quiet
 * zone scanners need, so it reads in both colour themes.
 */
export function QrCode({ modules, label }: QrCodeProps) {
  const t = useT();
  const size = Math.max(modules.length, ...modules.map((row) => row.length)) + QUIET_ZONE * 2;
  return (
    <svg className="qr" viewBox={`0 0 ${String(size)} ${String(size)}`} role="img" aria-label={label ?? t("ui-qr-code")} shapeRendering="crispEdges">
      <rect width={size} height={size} fill="#ffffff" />
      <path d={qrPath(modules)} fill="#000000" />
    </svg>
  );
}
