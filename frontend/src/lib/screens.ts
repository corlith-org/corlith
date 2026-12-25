/**
 * The class by which a part changes on the site's device `device` and narrower ones: the site's sheet
 * has the rules of each (`screens` in `properties.json`), so no script is needed for it.
 */
export const onScreen = (part: string, device: string): string => `${part}--on-${device.replaceAll("_", "-")}`;
