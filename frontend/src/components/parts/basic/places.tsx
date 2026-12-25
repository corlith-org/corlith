/** Places, with the links that lead there. */
import { useT } from "../../../hooks/useMessages";
import { Icon, LinkTo, type Of, type PartProps } from ".";

const degrees = (millionths: number): string => String(millionths / 1_000_000);

/** The places as a list, each with a link to a map: the site has no map tiles of its own yet. */
function Places({ part, root, behind }: PartProps<Of<"map">>) {
  const t = useT();
  return (
    <div {...root}>
      {behind}
      <ul>
        {part.places.map((place, index) => {
          const [latitude, longitude] = [degrees(place.latitude), degrees(place.longitude)];
          return (
            <li key={index}>
              <Icon icon={{ name: "pin" }} />
              <div>
                <strong>{place.name}</strong>
                {place.text !== undefined && <p className="prewrap">{place.text}</p>}
                <LinkTo link={{ href: `https://www.openstreetmap.org/?mlat=${latitude}&mlon=${longitude}#map=${part.zoom}/${latitude}/${longitude}`, new_tab: true }}>
                  {t("parts-map")}
                  <span className="visually-hidden">: {place.name}</span>
                </LinkTo>
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

export const parts = { map: Places };
