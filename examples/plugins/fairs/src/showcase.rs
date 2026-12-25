//! Every node and input of the interface, as a plugin might use them.

use corlith_plugin_sdk::prelude::*;

/// The page that has them all.
pub fn document() -> Value {
    let options = json!([{ "value": "bike", "label": "By bicycle" }, { "value": "train", "label": "By train" }]);
    json!({
        "version": 1,
        "title": "Everything a plugin can show",
        "body": [
            { "type": "bar", "id": "news", "dismissible": true, "frequency": { "every": "session" }, "children": [
                { "type": "text", "text": "The hall is closed on Monday." },
                { "type": "link", "text": "Opening hours", "href": "/events" },
            ] },
            { "type": "rich_text", "text": "<p>Text with <strong>strong words</strong>, a <a href=\"/events\">link</a> and a list:</p><ul><li>one</li><li>two</li></ul>" },
            { "type": "section", "title": "Actions", "children": [
                { "type": "button", "text": "Book a seat", "href": "/events" },
                { "type": "button", "text": "Read more", "href": "/events", "style": "secondary" },
                { "type": "popup", "id": "terms", "title": "Terms", "trigger": { "on": "click", "text": "Show the terms" },
                  "children": [{ "type": "text", "text": "Seats can be cancelled until the day before." }] },
                { "type": "copy", "label": "Your code", "text": "SPRING-2027" },
            ] },
            { "type": "section", "title": "At a glance", "children": [
                { "type": "columns", "columns": [
                    [{ "type": "badge", "text": "Seats left", "level": "success" },
                     { "type": "rating", "value": 4.5, "max": 5, "count": 128 }],
                    [{ "type": "progress", "label": "Seats sold", "value": 63, "max": 90 },
                     { "type": "countdown", "until": "2099-04-17T08:00:00Z", "after": "It has begun." }],
                ] },
                { "type": "key_value", "items": [{ "key": "Where", "value": "Village hall" }, { "key": "When", "value": "17 April" }] },
                { "type": "notice", "level": "warning", "text": "Bring cash: there is no card reader." },
                { "type": "map_link", "text": "Village hall", "address": "1 Main Street\nNorthwick", "href": "https://maps.example.com/?q=hall" },
            ] },
            { "type": "section", "title": "Numbers", "children": [
                { "type": "chart", "kind": "bar", "title": "Seats sold by month", "labels": ["Jan", "Feb", "Mar", "Apr", "May", "Jun"],
                  "series": [{ "name": "Fair", "values": [12, 19, 31, 48, 40, 22] }, { "name": "Course", "values": [6, 8, 14, 12, 18, 20] }] },
                { "type": "chart", "kind": "line", "title": "Visitors by week", "labels": ["1", "2", "3", "4", "5", "6", "7", "8"],
                  "series": [{ "name": "Visitors", "values": [120, 180, 150, 240, 310, 290, 360, 420] }] },
                { "type": "chart", "kind": "share", "title": "How visitors travel", "labels": ["Bicycle", "Train", "Car", "On foot"],
                  "series": [{ "name": "Visitors", "values": [40, 25, 20, 15] }] },
                { "type": "table", "columns": ["Event", "Date", "Seats"], "sortable": true, "filterable": true,
                  "rows": [["Spring fair", "2027-04-17", "90"], ["Bread course", "2027-05-08", "12"], ["Night walk", "2027-06-19", "25"]],
                  "actions": [[{ "label": "Cancel", "action": "cancel", "confirm": "Cancel the spring fair?", "danger": true }], [], []],
                  "bulk": { "field": "ids", "ids": ["1", "2", "3"], "actions": [{ "label": "Cancel all", "action": "cancel" }] } },
            ] },
            { "type": "section", "title": "Pictures", "children": [
                { "type": "gallery", "viewer": true, "images": [
                    { "src": "/files/none-1", "alt": "Stalls in the hall", "caption": "The hall" },
                    { "src": "/files/none-2", "alt": "A loaf of bread" },
                ] },
                { "type": "image", "src": "/files/none-3", "alt": "The wood at night", "caption": "The wood" },
                { "type": "video", "title": "Last year", "src": "https://video.example.com/last-year" },
            ] },
            { "type": "section", "title": "People and ways to reach them", "children": [
                { "type": "icon", "icon": "truck", "text": "Free delivery" },
                { "type": "links", "label": "Share this page", "links": [
                    { "text": "By mail", "href": "mailto:?subject=Spring%20fair", "icon": "mail" },
                    { "text": "Elsewhere", "href": "https://share.example.com/?u=fair", "icon": "share", "icon_only": true },
                    { "text": "All events", "href": "/events", "button": "secondary" },
                ] },
                { "type": "person", "name": "Ann Bakker", "href": "/events", "role": "Baker", "text": "Bakes since 1998.",
                  "links": [{ "text": "Call", "href": "tel:+31-20-1234567", "icon": "phone" }] },
            ] },
            { "type": "section", "title": "Panels", "children": [
                { "type": "tabs", "tabs": [
                    { "title": "Programme", "children": [{ "type": "list", "ordered": true, "items": [{ "text": "Doors open" }, { "text": "Music", "href": "/events" }] }] },
                    { "title": "Getting here", "children": [{ "type": "text", "text": "Bus 12 stops at the door." }] },
                ] },
                { "type": "accordion", "items": [
                    { "title": "May I bring a dog?", "children": [{ "type": "text", "text": "Yes, on a lead." }] },
                    { "title": "Is there parking?", "children": [{ "type": "text", "text": "Behind the hall." }] },
                ] },
                { "type": "steps", "steps": [
                    { "title": "Choose an event", "children": [{ "type": "text", "text": "All of them are listed." }] },
                    { "title": "Book your seats", "children": [] },
                ] },
                { "type": "calendar", "from": "2027-04-01", "entries": [
                    { "title": "Spring fair", "starts": "2027-04-17T08:00:00Z", "ends": "2027-04-17T16:00:00Z", "href": "/events/spring-fair" },
                    { "title": "Holidays", "starts": "2027-04-05", "ends": "2027-04-09" },
                ] },
                { "type": "empty", "title": "No past events", "text": "The first one is in April.", "link": { "text": "All events", "href": "/events" } },
                { "type": "pagination", "page": 2, "pages": 3, "previous": "/events?page=1", "next": "/events?page=3" },
            ] },
            { "type": "section", "title": "A form with everything", "children": [{
                "type": "form", "action": "book", "submit_label": "Send",
                "fields": [
                    { "name": "name", "label": "Name", "required": true, "input": { "kind": "text", "max_length": 80 } },
                    { "name": "email", "label": "Email", "required": true, "input": { "kind": "email" }, "description": "For the confirmation only." },
                    { "name": "phone", "label": "Phone", "input": { "kind": "tel" } },
                    { "name": "site", "label": "Website", "input": { "kind": "url" } },
                    { "name": "seats", "label": "Seats", "required": true, "input": { "kind": "number", "value": 2, "min": 1, "max": 6 } },
                    { "name": "lunch", "label": "With lunch", "input": { "kind": "checkbox" } },
                    { "name": "diet", "label": "What do you not eat?", "required": true, "input": { "kind": "text" }, "show_if": [{ "field": "lunch", "is": "equal", "value": "true" }] },
                    { "name": "travel", "label": "How will you come?", "required": true, "input": { "kind": "radio", "options": options.clone() } },
                    { "name": "help", "label": "How can you help?", "input": { "kind": "checkboxes", "options": [{ "value": "bar", "label": "At the bar" }, { "value": "door", "label": "At the door" }] } },
                    { "name": "back", "label": "And back?", "input": { "kind": "select", "options": options } },
                    { "name": "day", "label": "Day", "input": { "kind": "date", "min": "2027-04-01" } },
                    { "name": "hour", "label": "Arrival", "input": { "kind": "time" } },
                    { "name": "call", "label": "When may we call?", "input": { "kind": "datetime" } },
                    { "name": "stars", "label": "How was last year?", "input": { "kind": "rating", "max": 5 } },
                    { "name": "paper", "label": "Entry form", "input": { "kind": "file", "accept": ["pdf", "png"], "max_bytes": 1048576, "max_files": 2 } },
                    { "name": "guests", "label": "Who comes along?", "input": { "kind": "repeat", "max": 4, "fields": [
                        { "name": "name", "label": "Guest", "required": true, "input": { "kind": "text" } },
                        { "name": "child", "label": "Under 12", "input": { "kind": "checkbox" } },
                    ] } },
                    { "name": "article", "label": "Which page did you read?", "input": { "kind": "item", "entity_type": "content" } },
                    { "name": "message", "label": "Message", "input": { "kind": "textarea" } },
                    { "name": "signed", "label": "Signature", "input": { "kind": "signature" } },
                ],
                "steps": [
                    { "title": "You", "fields": ["name", "email", "phone", "site"] },
                    { "title": "Your visit", "fields": ["seats", "lunch", "diet", "travel", "help", "back", "day", "hour", "call", "guests"] },
                    { "title": "Anything else", "fields": ["stars", "paper", "article", "message", "signed"] },
                ],
                "totals": [{ "label": "To pay", "currency": "EUR", "base": 0, "terms": [
                    { "field": "seats", "each": 1250 }, { "field": "travel", "prices": { "bike": 0, "train": 900 } },
                ] }],
            }] },
        ],
    })
}

/// The page that has the larger nodes and the newer inputs.
pub fn larger() -> Value {
    let picture = |file: &str, alt: &str| json!({ "src": format!("/files/{file}"), "alt": alt });
    let words = |text: &str| json!([{ "type": "text", "text": text }]);
    json!({
        "version": 1,
        "title": "The larger things a plugin can show",
        "body": [
            { "type": "floating", "corner": "bottom_right", "button": { "text": "Ask us", "icon": "chat", "round": true }, "children": [
                { "type": "text", "text": "We answer until six in the evening." },
                { "type": "link", "text": "All events", "href": "/events" },
            ] },
            { "type": "slides", "label": "The fair in pictures", "autoplay_seconds": 8, "transition": "fade", "thumbnails": true, "words_below": true, "slides": [
                { "picture": picture("slide-1", "Stalls in the hall"), "href": "/events",
                  "layers": [{ "place": "bottom_left", "narrow": "bottom", "children": words("Forty stalls") }] },
                { "picture": picture("slide-2", "A band on the stage"),
                  "layers": [{ "place": "centre", "children": [
                      { "type": "heading", "level": 1, "text": "Music all day" },
                      { "type": "button", "text": "Programme", "href": "/events" },
                  ] }] },
                { "layers": [{ "place": "top_right", "children": words("See you in April") }], "seconds": 4 },
            ] },
            { "type": "countdown", "until": "2099-04-17T08:00:00Z", "after": "The fair is open." },
            { "type": "slides", "label": "Stalls to look forward to", "across": 3, "stops": true, "slides": [
                { "picture": picture("p1", "Seedlings") }, { "picture": picture("p2", "Bread") },
                { "picture": picture("p3", "A bat") }, { "picture": picture("slide-1", "Stalls in the hall") },
            ] },
            { "type": "section", "title": "Seats", "children": [
                { "type": "region", "id": "seats", "children": words("28 seats left."), "refresh": { "href": "seats", "seconds": 60 } },
                { "type": "updates", "region": "seats", "children": [
                    { "type": "button", "text": "Look again", "href": "seats", "style": "secondary" },
                    { "type": "form", "action": "find", "submit_label": "Find seats", "fields": [
                        { "name": "row", "label": "Row", "required": true, "input": { "kind": "text" }, "placeholder": "C" },
                    ] },
                ] },
                { "type": "piece", "package": "stalls", "piece": "next", "settings": { "count": 1 } },
            ] },
            { "type": "section", "title": "To read and hear", "children": [
                { "type": "pdf", "title": "Plan of the hall", "src": "/files/plan", "download": true },
                { "type": "audio", "title": "Last year in sound", "src": "/files/sound", "artwork": picture("cover", "The band"),
                  "chapters": [{ "title": "Welcome", "seconds": 0 }, { "title": "Music", "seconds": 95 }], "transcript": "Welcome to the fair." },
                { "type": "video", "title": "The film", "src": "/files/film",
                  "captions": [{ "language": "en", "label": "English", "src": "/files/film-en" }] },
                { "type": "compare", "label": "The hall before and after", "before": picture("before", "An empty hall"), "after": picture("after", "A full hall"), "start": 40 },
                { "type": "pictures", "layout": "grid", "columns": 3, "shape": "square", "caption_place": "over", "viewer": true, "links": ["/events"], "pictures": [
                    { "src": "/files/p1", "alt": "Seedlings", "caption": "Seedlings" }, { "src": "/files/p2", "alt": "Bread", "caption": "Bread" }, picture("p3", "A bat"),
                ] },
                { "type": "pictures", "layout": "masonry", "viewer": true, "per_page": 2, "pictures": [
                    picture("p1", "Seedlings"), picture("p2", "Bread"), picture("p3", "A bat"),
                ] },
            ] },
            { "type": "section", "title": "Where", "children": [
                { "type": "map", "title": "The fair and its car parks", "markers": [
                    { "title": "Village hall", "latitude": 51.5, "longitude": -0.12, "text": "The fair", "href": "/events" },
                    { "title": "North car park", "latitude": 51.504, "longitude": -0.117 },
                    { "title": "Bus stop", "latitude": 51.4985, "longitude": -0.125, "text": "Line 12" },
                ], "shapes": [
                    { "title": "Closed to cars", "outline": [[51.499, -0.123], [51.501, -0.123], [51.501, -0.118], [51.499, -0.118]], "closed": true },
                    { "title": "The way from the bus", "outline": [[51.4985, -0.125], [51.5, -0.12]] },
                ] },
            ] },
            { "type": "section", "title": "Who helps when", "children": [
                { "type": "schedule", "view": "week", "from": "2027-04-12", "moves": "move", "entries": [
                    { "id": "setup", "title": "Build the stalls", "starts": "2027-04-16T14:00:00Z", "ends": "2027-04-16T18:00:00Z", "level": "warning" },
                    { "id": "fair", "title": "Spring fair", "starts": "2027-04-17T08:00:00Z", "ends": "2027-04-17T16:00:00Z", "level": "success", "href": "/events/spring-fair" },
                    { "id": "rest", "title": "Holidays", "starts": "2027-04-12", "ends": "2027-04-13" },
                ] },
                { "type": "schedule", "view": "timeline", "from": "2027-04-17", "lanes": ["Hall", "Stage"], "moves": "move", "entries": [
                    { "id": "choir", "title": "Choir", "starts": "2027-04-17T09:00:00Z", "ends": "2027-04-17T10:00:00Z", "lane": "Stage" },
                    { "id": "bread", "title": "Bread", "starts": "2027-04-17T09:30:00Z", "lane": "Hall" },
                ] },
                { "type": "grid", "action": "stock", "submit_label": "Save the stock", "cards": true, "columns": [
                    { "name": "count", "label": "Count", "required": true, "input": { "kind": "number", "min": 0.0 } },
                    { "name": "state", "label": "State", "input": { "kind": "select", "options": [{ "value": "new", "label": "New" }, { "value": "old", "label": "Old" }] } },
                    { "name": "checked", "label": "Checked", "input": { "kind": "checkbox" } },
                ], "rows": [
                    { "id": "chairs", "label": "Chairs", "values": { "count": "90", "state": "old" } },
                    { "id": "tables", "label": "Tables", "values": { "count": "12", "checked": "true" } },
                ] },
            ] },
            { "type": "section", "title": "Your stall", "children": [{
                "type": "form", "action": "find", "submit_label": "Send",
                "fields": [
                    { "name": "width", "label": "Width in metres", "required": true, "input": { "kind": "range", "min": 1.0, "max": 6.0, "step": 0.5, "value": 2.0 } },
                    { "name": "colour", "label": "Colour of the cloth", "input": { "kind": "colour", "value": "#2f6f4f" } },
                    { "name": "plate", "label": "Number plate", "input": { "kind": "masked", "mask": "aa-999" }, "placeholder": "AB-123" },
                ],
            }] },
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_would_draw_it() {
        for shown in [document(), larger()] {
            let document: UiDocument =
                corlith_plugin_sdk::serde_json::from_value(shown).expect("a document");
            document.validate("/plugins/fairs/").expect("nothing wrong");
        }
    }
}
