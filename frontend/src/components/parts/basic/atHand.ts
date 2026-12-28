/**
 * Imported by the render service, which cannot wait for a chunk while it draws a page, and by the
 * designer's canvas, where any part may be added at any time: all of them are at hand there. The
 * script of public pages must never import this, or every page would carry every part.
 */
import * as arriving from "../active/arrive";
import * as tilting from "../active/tilt";
import * as accordionParts from "../active/accordion";
import * as asideParts from "../active/asides";
import * as holderParts from "../active/holders";
import * as chartParts from "../active/chart";
import * as momentParts from "../active/moments";
import * as valueParts from "../active/values";
import * as designedParts from ".";
import * as documentParts from "../../UiDocumentView";
import * as compareViews from "../../document/CompareView";
import * as countdownViews from "../../document/CountdownView";
import * as floatingViews from "../../document/FloatingView";
import { compare, countdown, floating, slides } from "../../document/late";
import * as slidesViews from "../../document/SlidesView";
import * as groupParts from "../../ListingGroups";
import * as liveParts from "../live";
import * as listingParts from "../live/listing";
import { accordion, arrive, asides, chart, details, documents, film, gallery, holders, icons, lines, listing, live, moments, moreIcons, moving, places, signs, tilt, values, viewer } from "./chunk";
import * as iconParts from "./icons";
import * as moreIconParts from "./more-icons";
import { late } from "./late";
import * as detailParts from "./details";
import * as filmParts from "./film";
import * as galleryParts from "./gallery";
import * as lineParts from "./lines";
import * as placeParts from "./places";
import * as signParts from "./signs";
import * as movingParts from "./Moving";
import * as pictures from "./Picture";
import * as viewerParts from "./Viewer";

late.designed = designedParts;
late.pictures = pictures;
late.groups = groupParts;
arrive.loaded = arriving;
tilt.loaded = tilting;
accordion.loaded = accordionParts;
asides.loaded = asideParts;
holders.loaded = holderParts;
values.loaded = valueParts;
icons.loaded = iconParts;
moreIcons.loaded = moreIconParts;
film.loaded = filmParts;
gallery.loaded = galleryParts;
lines.loaded = lineParts;
places.loaded = placeParts;
signs.loaded = signParts;
details.loaded = detailParts;
chart.loaded = chartParts;
moments.loaded = momentParts;
moving.loaded = movingParts;
viewer.loaded = viewerParts;
live.loaded = liveParts;
listing.loaded = listingParts;
documents.loaded = documentParts;
slides.loaded = slidesViews;
compare.loaded = compareViews;
countdown.loaded = countdownViews;
floating.loaded = floatingViews;
