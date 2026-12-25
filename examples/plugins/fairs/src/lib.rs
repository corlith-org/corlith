//! A programme of events: what a plugin may show to visitors.
//!
//! * `/events` and `/events/{slug}`: pages of the site, each with the metadata search engines
//!   read (`page.head`);
//! * a booking form that works without scripts, and whose answers the host checks before the
//!   plugin sees them;
//! * a piece for a zone or inside content, a calendar, a feed and a payment service's webhook;
//! * `showcase` and `larger`: every node and input there is;
//! * `looks`: one form drawn in several ways, and the piece `place`, which is given its look;
//! * `inputs`: what an input can be beside its kind;
//! * `message`: what helps while typing, and a confirmation in place;
//! * `desk`, and `office` in the administration: a list with filters, sections and actions;
//! * `bad/{how}`: replies the host must refuse, for its tests.

#![recursion_limit = "512"]

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::serde_json;
use corlith_plugin_sdk::services::{Calendar, CalendarEvent, Feed, FeedEntry, FileReply};
use corlith_plugin_sdk::ui::{Action, FormField};
use corlith_plugin_sdk::visitors::PieceAsked;

mod desk;
mod showcase;
mod signing;

#[derive(Default)]
struct Events;

struct Event {
    slug: &'static str,
    title: &'static str,
    day: &'static str,
    about: &'static str,
}

const EVENTS: [Event; 3] = [
    Event {
        slug: "spring-fair",
        title: "Spring fair",
        day: "2027-04-17",
        about: "Stalls, music and seedlings to take home.",
    },
    Event {
        slug: "bread-course",
        title: "Bread course",
        day: "2027-05-08",
        about: "From flour to loaf in one morning. **Bring an apron.**",
    },
    Event {
        slug: "night-walk",
        title: "Night walk",
        day: "2027-06-19",
        about: "Two hours through the wood, with bats.",
    },
];

fn text(name: &str, label: &str) -> FormField {
    FormField::new(
        name,
        label,
        Input::Text {
            value: String::new(),
            max_length: Some(80),
        },
    )
}

fn booking(slug: &str) -> Form {
    let option = |value: &str, label: &str| SelectOption {
        value: value.into(),
        label: label.into(),
    };
    Form::new("book", "Book")
        .field("event", "", Input::Hidden { value: slug.into() })
        .with(text("name", "Your name").required())
        .with(
            FormField::new(
                "email",
                "Your email",
                Input::Email {
                    value: String::new(),
                },
            )
            .required(),
        )
        .with(
            FormField::new(
                "seats",
                "Seats",
                Input::Number {
                    value: Some(1.0),
                    min: Some(1.0),
                    max: Some(6.0),
                },
            )
            .required(),
        )
        .with(
            FormField::new(
                "lunch",
                "Lunch",
                Input::Radio {
                    options: vec![option("no", "No, thank you"), option("yes", "Yes")],
                    value: Some("no".into()),
                },
            )
            .required(),
        )
        .with(
            text("diet", "What do you not eat?")
                .required()
                .show_if("lunch", "yes"),
        )
}

fn event_page(event: &Event) -> UiDocument {
    UiDocument::new(event.title)
        .push(UiNode::key_value([("Date", event.day)]))
        .push(UiNode::rich_text(event.about))
        .push(UiNode::heading(1, "Book your seats"))
        .push(UiNode::Form(booking(event.slug)))
        .push(UiNode::link("All events", "/plugins/fairs/"))
}

fn programme() -> UiDocument {
    let mut document = UiDocument::new("Events");
    for event in &EVENTS {
        document = document.push(UiNode::Section {
            title: Some(event.title.into()),
            children: vec![
                UiNode::text(event.day),
                UiNode::link("Details and booking", format!("event/{}", event.slug)),
            ],
        });
    }
    document.push(UiNode::link("As a calendar", "calendar"))
}

/// For a stall: a form with a file and the question that keeps programs out.
fn applying() -> UiDocument {
    UiDocument::new("Apply for a stall")
        .push(UiNode::Form(
            Form::new("apply", "Apply")
                .with(text("trade", "What do you sell?").required())
                .with(
                    FormField::new(
                        "plan",
                        "Plan of your stall",
                        Input::File {
                            accept: ["pdf", "txt", "png", "jpg"].map(str::to_owned).to_vec(),
                            max_bytes: 8 * 1024 * 1024,
                            max_files: 1,
                        },
                    )
                    .required(),
                ),
        ))
        .push(UiNode::Table {
            columns: vec!["Stall".into()],
            rows: vec![vec!["Pears".into()]],
            sortable: false,
            filterable: false,
            actions: vec![vec![Action {
                label: "Withdraw".into(),
                action: "withdraw".into(),
                danger: true,
                ..Action::default()
            }]],
            bulk: None,
        })
}

fn document(body: Value) -> Response {
    Response::new(
        200,
        UI_CONTENT_TYPE,
        json!({ "version": 1, "title": "Bad", "body": body }).to_string(),
    )
}

/// Replies no plugin may give.
fn bad(how: &str) -> Response {
    let posts = |action: &str| {
        document(json!([{ "type": "form", "action": action, "submit_label": "Go", "fields": [] }]))
    };
    match how {
        "script" => {
            document(json!([{ "type": "link", "text": "x", "href": "javascript:alert(1)" }]))
        }
        "elsewhere" => posts("https://evil.example/steal"),
        "logout" => posts("/logout"),
        "other-plugin" => posts("/plugins/other/x"),
        "secret" => document(json!([{
            "type": "form", "action": "book", "submit_label": "Go",
            "fields": [{ "name": "a", "label": "Your password", "input": { "kind": "text" } }],
        }])),
        "node" => document(json!([{ "type": "html", "html": "<script>alert(1)</script>" }])),
        "ticket" => document(json!([{
            "type": "form", "action": "book", "submit_label": "Go", "fields": [], "ticket": "mine",
        }])),
        "confirm" => document(json!([{
            "type": "confirm", "text": "Sure?", "label": "Go", "action": "/logout", "ticket": "x", "values": [],
        }])),
        "html" => Response::new(200, "text/html", "<script>alert(1)</script>"),
        "redirect" => Response::redirect("https://pay.example.com/checkout"),
        "cookie" => Response::text("x").with_header("set-cookie", "session=stolen"),
        _ => Response::not_found(),
    }
}

fn form_value(form: &[(String, String)], name: &str) -> String {
    form.iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.clone())
        .unwrap_or_default()
}

impl Plugin for Events {
    fn on_hook(&self, hook: &str, payload: Value) -> Result<Value> {
        match hook {
            _ if hook.ends_with(".piece") && payload["name"] == "clock" => {
                let asked = kv::get_json::<u64>("asked")?.unwrap_or(0) + 1;
                kv::set_json("asked", &asked)?;
                Ok(json!(
                    UiDocument::new("").push(UiNode::text(format!("Asked {asked} times")))
                ))
            }
            _ if hook.ends_with(".piece") && payload["name"] == "here" => {
                let mut page = payload["page"].clone();
                page["note"] = json!(kv::get("note")?);
                page["knows"] = json!(visitor::is_remembered("fair").is_ok());
                Ok(json!(
                    UiDocument::new("").push(UiNode::text(page.to_string()))
                ))
            }
            _ if hook.ends_with(".piece") && payload["name"] == "contents" => {
                let asked: PieceAsked = serde_json::from_value(payload)?;
                let mut document = UiDocument::new("");
                for heading in asked.page.outline {
                    let text = format!("{} {}", heading.level, heading.text);
                    document = document.push(UiNode::link(text, format!("#{}", heading.anchor)));
                }
                Ok(json!(document))
            }
            _ if hook.ends_with(".piece") && payload["name"] == "again" => {
                let known = if visitor::is_remembered("fair")? {
                    "remembered"
                } else {
                    "new"
                };
                let account = payload["visitor"]["account"]
                    .as_str()
                    .unwrap_or("no account");
                Ok(json!(
                    UiDocument::new("").push(UiNode::text(format!("{known}, {account}")))
                ))
            }
            _ if hook.ends_with(".piece") && payload["name"] == "apply" => Ok(json!(applying())),
            _ if hook.ends_with(".piece") && payload["name"] == "place" => {
                Ok(json!(signing::piece(&payload["settings"])))
            }
            _ if hook.ends_with(".piece") => {
                let count = payload["settings"]["count"].as_u64().unwrap_or(2) as usize;
                let news = kv::get("news")?.unwrap_or_else(|| "No news.".to_owned());
                let mut document = UiDocument::new("").push(UiNode::text(news));
                if let Some(sale) = store::get::<Value>("sales", "latest")? {
                    let text = sale.value["text"].as_str().unwrap_or_default();
                    document = document.push(UiNode::text(text));
                }
                for event in EVENTS.iter().take(count) {
                    document = document.push(UiNode::link(
                        format!("{} ({})", event.title, event.day),
                        format!("/plugins/fairs/event/{}", event.slug),
                    ));
                }
                Ok(json!(document))
            }
            "page.head" => {
                let path = payload["path"].as_str().unwrap_or_default();
                let shown = EVENTS.iter().find(|event| path.ends_with(event.slug));
                Ok(match shown {
                    Some(event) => json!({
                        "description": event.about,
                        "json_ld": [{
                            "@context": "https://schema.org",
                            "@type": "Event",
                            "name": event.title,
                            "startDate": event.day,
                        }],
                    }),
                    None => match kv::get("news")? {
                        Some(news) => json!({
                            "json_ld": [{ "@context": "https://schema.org", "@type": "Thing", "name": news }],
                        }),
                        None => json!({}),
                    },
                })
            }
            _ => Ok(payload),
        }
    }

    fn on_request(&self, request: Request) -> Result<Response> {
        let path = request.path.as_str();
        match (request.method.as_str(), path) {
            ("GET", "") => Response::ui(programme()),
            ("GET", "showcase") => Ok(Response::new(
                200,
                UI_CONTENT_TYPE,
                showcase::document().to_string(),
            )),
            ("GET", "looks") => Response::ui(signing::looks()),
            ("GET", "inputs") => Response::ui(signing::inputs()),
            ("GET", "message") => Response::ui(signing::message()),
            ("POST", "message") => {
                visitor::remember("fair", 30)?;
                Response::ui(signing::thanks(&request.form()))
            }
            ("GET", "apply") => Response::ui(applying()),
            ("POST", "apply") => {
                let form = request.form();
                let plan = form_value(&form, "plan");
                if plan.is_empty() {
                    // Without the capability `uploads` the file is in the request. PostgreSQL keeps
                    // no NUL in a text.
                    let sent = String::from_utf8_lossy(&request.body).replace('\0', " ");
                    kv::set("last", &sent)?;
                    return Response::ui(UiDocument::new("Applied"));
                }
                let held = uploads::info(&plan)?;
                kv::set("last", &format!("{}: {plan}", form_value(&form, "trade")))?;
                Response::ui(UiDocument::new("Applied").push(UiNode::notice(
                    NoticeLevel::Success,
                    format!("We have {} ({} bytes).", held.name, held.bytes),
                )))
            }
            ("POST", "withdraw") => {
                kv::set("last", "withdrawn")?;
                Response::ui(UiDocument::new("Withdrawn"))
            }
            ("GET", _) if path.starts_with("plans/") => Response::file(&FileReply {
                media: path[6..].to_owned(),
                name: None,
            }),
            // One route that answers with a picture, and now and then with something else.
            ("GET", _) if path.starts_with("picture/") => {
                let picture = |how: &str| {
                    Response::new(200, "image/png", b"\x89PNG\r\n\x1a\n".to_vec())
                        .with_header("cache-control", how)
                };
                match &path[8..] {
                    "stall" => Ok(Response::new(
                        200,
                        "image/png",
                        b"\x89PNG\r\n\x1a\nstall".to_vec(),
                    )),
                    "hall" => Ok(picture("max-age=600")),
                    "today" => Ok(picture("no-store")),
                    "slow" => {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        Ok(picture("max-age=600"))
                    }
                    "page" => Response::ui(UiDocument::new("A page")),
                    // The id of a file of the library.
                    id if id.len() == 36 => Response::file(&FileReply {
                        media: id.to_owned(),
                        name: None,
                    }),
                    _ => Ok(Response::not_found()),
                }
            }
            ("GET", "larger") => Ok(Response::new(
                200,
                UI_CONTENT_TYPE,
                showcase::larger().to_string(),
            )),
            ("GET", "desk" | "office") => {
                Response::ui(desk::page(path, &request.query_pairs(), &[], "")?)
            }
            ("POST", _) if path.starts_with("desk/") || path.starts_with("office/") => {
                let (place, what) = path.split_once('/').unwrap_or_default();
                if kv::get("slow")?.is_some() {
                    // Longer than any call may take.
                    std::thread::sleep(std::time::Duration::from_secs(600));
                }
                Response::ui(desk::done(place, what, &request)?)
            }
            ("GET", "seats") => {
                let asked = kv::get_json::<u64>("seats")?.unwrap_or(0) + 1;
                kv::set_json("seats", &asked)?;
                Response::ui(UiDocument::new("Seats").push(UiNode::text(format!(
                    "{} seats left, asked {asked} times.",
                    27 + asked
                ))))
            }
            ("POST", "stock" | "move" | "find") => {
                let sent: Vec<String> = request
                    .form()
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect();
                let sent = sent.join("&");
                kv::set("last", &sent)?;
                Response::ui(
                    UiDocument::new("Saved").push(UiNode::notice(NoticeLevel::Success, sent)),
                )
            }
            ("GET", "calendar") => Response::calendar(&Calendar {
                name: "Events".into(),
                events: EVENTS
                    .iter()
                    .map(|event| CalendarEvent {
                        id: event.slug.into(),
                        title: event.title.into(),
                        starts: event.day.into(),
                        href: Some(format!("/events/{}", event.slug)),
                        ..CalendarEvent::default()
                    })
                    .collect(),
            }),
            ("GET", "feed") => Response::feed(&Feed {
                title: "Events".into(),
                description: String::new(),
                entries: EVENTS
                    .iter()
                    .map(|event| FeedEntry {
                        id: event.slug.into(),
                        title: event.title.into(),
                        href: format!("/events/{}", event.slug),
                        published: "2027-01-01T08:00:00Z".into(),
                        summary: event.about.into(),
                        enclosure: None,
                    })
                    .collect(),
                podcast: None,
            }),
            ("GET", "bookings") => Response::ui(
                UiDocument::new("Bookings").push(UiNode::table(
                    vec!["Booking".into()],
                    kv::get("last")?
                        .map(|last| vec![last])
                        .into_iter()
                        .collect(),
                )),
            ),
            ("POST", "book") => {
                let form = request.form();
                let booked: Vec<String> = form
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect();
                kv::set("last", &booked.join("&"))?;
                // As a call that asks a slow service half way does.
                if form_value(&form, "name") == "Slow" {
                    std::thread::sleep(std::time::Duration::from_millis(1_500));
                }
                kv::set("drawn", request.drawn().unwrap_or("none"))?;
                if form_value(&form, "email").ends_with("@blocked.example") {
                    return Err(Error::invalid("We cannot write to this address."));
                }
                Response::ui(
                    UiDocument::new("You are booked")
                        .push(UiNode::notice(
                            NoticeLevel::Success,
                            format!(
                                "Thank you, {}: {} seats.",
                                form_value(&form, "name"),
                                form_value(&form, "seats")
                            ),
                        ))
                        .push(UiNode::link("All events", "/plugins/fairs/")),
                )
            }
            ("POST", "cancel") => {
                kv::set("last", "cancelled")?;
                Response::ui(UiDocument::new("Cancelled").push(UiNode::notice(
                    NoticeLevel::Info,
                    "The booking is cancelled.",
                )))
            }
            ("POST", "pay") => Ok(Response::redirect(
                "https://pay.example.com/checkout?order=1",
            )),
            ("POST", "paid") => {
                if request.header("x-pay-signature") != Some("right") {
                    return Ok(Response::text("wrong signature").with_status(401));
                }
                let said = String::from_utf8_lossy(&request.body);
                match said.strip_prefix("sold: ") {
                    // How a shop would keep it: a record of its own.
                    Some(sold) => {
                        store::put("sales", "latest", &json!({ "text": sold }))?;
                    }
                    None => kv::set("news", &said)?,
                }
                Ok(Response::text("ok"))
            }
            ("GET", _) if path.starts_with("bad/") => Ok(bad(&path[4..])),
            ("GET", _) => match path
                .strip_prefix("event/")
                .and_then(|slug| EVENTS.iter().find(|event| event.slug == slug))
            {
                Some(event) => Response::ui(event_page(event)),
                None => Response::ui(
                    UiDocument::new("No such event")
                        .push(UiNode::link("All events", "/plugins/fairs/")),
                )
                .map(|response| response.with_status(404)),
            },
            _ => Ok(Response::not_found()),
        }
    }
}

register_plugin!(Events);
