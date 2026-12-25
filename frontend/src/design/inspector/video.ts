/** Videos on other sites, by the address people copy from their browser. */
import type { DesignedPart } from "../../types/design";

type Outside = Extract<Extract<DesignedPart, { kind: "video" }>["source"], { outside: string }>;

const CODE = /^[A-Za-z0-9_-]{1,64}$/;

/** The site and the code of the video at `address`; `null` when it is none of theirs. */
export function outsideOf(address: string): Outside | null {
  let url: URL;
  try {
    url = new URL(address.trim());
  } catch {
    return null;
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") {
    return null;
  }
  const host = url.hostname.replace(/^(?:www|m|player)\./, "");
  const [first = "", second = "", third = ""] = url.pathname.split("/").slice(1);
  const made = (outside: Outside["outside"], code: string): Outside | null => (CODE.test(code) ? { outside, code } : null);
  switch (host) {
    case "youtube.com":
    case "youtube-nocookie.com":
      return made("youtube", first === "watch" ? (url.searchParams.get("v") ?? "") : ["embed", "shorts", "live"].includes(first) ? second : "");
    case "youtu.be":
      return made("youtube", first);
    case "vimeo.com": {
      const code = first === "video" ? second : first;
      return /^\d+$/.test(code) ? made("vimeo", code) : null;
    }
    case "dailymotion.com":
      return made("dailymotion", first === "video" ? second : first === "embed" ? third : "");
    case "dai.ly":
      return made("dailymotion", first);
    default:
      return null;
  }
}

/** The address of a video, as its site has it. */
export function outsideAddress({ outside, code }: Outside): string {
  return { youtube: `https://www.youtube.com/watch?v=${code}`, vimeo: `https://vimeo.com/${code}`, dailymotion: `https://www.dailymotion.com/video/${code}` }[outside];
}
