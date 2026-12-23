//! A list as packages have them: its sections, its filters, and what is done to one row or to
//! the ticked ones. The same for visitors (`desk`) and in the administration (`office`).

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::ui::{Action, Bulk, FormField, FormMethod, SelectOption};

use crate::form_value;

const STALLS: [(&str, &str, &str); 3] = [
    ("pears", "Pears", "food"),
    ("bread", "Bread", "food"),
    ("lamps", "Lamps", "craft"),
];

/// The page at `place`, with the rows `chosen` still ticked and `said` above them.
pub fn page(
    place: &str,
    asked: &[(String, String)],
    chosen: &[String],
    said: &str,
) -> Result<UiDocument> {
    let order = order()?;
    let (text, kind) = (form_value(asked, "text"), form_value(asked, "kind"));
    let shown: Vec<_> = order
        .iter()
        .filter_map(|id| STALLS.iter().find(|stall| stall.0 == id))
        .filter(|stall| stall.1.to_lowercase().contains(&text.to_lowercase()))
        .filter(|stall| kind.is_empty() || stall.2 == kind)
        .collect();
    let to = |what: &str| format!("{place}/{what}");
    let actions = |id: &str, name: &str| {
        vec![
            Action::new("Open", format!("{}?id={id}", to("open"))),
            Action {
                more: true,
                ..Action::new("Copy", format!("{}?id={id}", to("copy")))
            },
            Action {
                confirm: Some(format!("Remove {name}? This cannot be undone.")),
                danger: true,
                more: true,
                ..Action::new("Remove", format!("{}?id={id}", to("remove")))
            },
        ]
    };
    let mut document = UiDocument::new("Stalls").push(UiNode::sections(
        "Events",
        place,
        [
            (place, "Stalls"),
            ("/events", "Programme"),
            ("apply", "Apply"),
            ("showcase", "Everything"),
        ]
        .map(|(href, text)| (text, href)),
    ));
    if !said.is_empty() {
        document = document.push(UiNode::notice(NoticeLevel::Success, said));
    }
    Ok(document
        .push(UiNode::Form(filters(place, asked)))
        .push(UiNode::Table {
            columns: vec!["Stall".into(), "Kind".into()],
            rows: shown
                .iter()
                .map(|stall| vec![stall.1.to_owned(), stall.2.to_owned()])
                .collect(),
            sortable: false,
            filterable: false,
            actions: shown
                .iter()
                .map(|stall| actions(stall.0, stall.1))
                .collect(),
            bulk: Some(Bulk {
                field: "ids".into(),
                ids: shown.iter().map(|stall| stall.0.to_owned()).collect(),
                actions: vec![
                    Action::new("Up", to("up")),
                    Action::new("Down", to("down")),
                    Action {
                        danger: true,
                        ..Action::new("Remove", to("remove"))
                    },
                ],
                chosen: shown
                    .iter()
                    .filter(|stall| chosen.iter().any(|id| id == stall.0))
                    .map(|stall| stall.0.to_owned())
                    .collect(),
            }),
        }))
}

/// What is done to the row in the address or to the ticked ones, and the page after it.
pub fn done(place: &str, what: &str, request: &Request) -> Result<UiDocument> {
    let form = request.form();
    let ids: Vec<String> = form
        .iter()
        .chain(&request.query_pairs())
        .filter(|(name, _)| name == "ids" || name == "id")
        .map(|(_, value)| value.clone())
        .collect();
    let said = format!("{what} {}", ids.join(" "));
    kv::set("last", &said)?;
    let mut order = order()?;
    let ticked = |order: &[String], at: usize| ids.contains(&order[at]);
    match what {
        "up" => {
            for at in 1..order.len() {
                if ticked(&order, at) && !ticked(&order, at - 1) {
                    order.swap(at, at - 1);
                }
            }
        }
        "down" => {
            for at in (1..order.len()).rev() {
                if ticked(&order, at - 1) && !ticked(&order, at) {
                    order.swap(at, at - 1);
                }
            }
        }
        _ => {}
    }
    kv::set("order", &order.join(","))?;
    page(place, &[], &ids, &said)
}

fn order() -> Result<Vec<String>> {
    Ok(match kv::get("order")? {
        Some(order) => order.split(',').map(str::to_owned).collect(),
        None => STALLS.iter().map(|stall| stall.0.to_owned()).collect(),
    })
}

fn filters(place: &str, asked: &[(String, String)]) -> Form {
    let value = |name: &str| form_value(asked, name);
    let option = |value: &str, label: &str| SelectOption {
        value: value.into(),
        label: label.into(),
    };
    let kind = value("kind");
    let date = |name: &str| Input::Date {
        value: value(name),
        min: None,
        max: None,
    };
    Form {
        method: FormMethod::Get,
        compact: true,
        more_after: Some(2),
        ..Form::new(place, "Show")
    }
    .field(
        "text",
        "Name",
        Input::Text {
            value: value("text"),
            max_length: None,
        },
    )
    .with(FormField::new(
        "kind",
        "Kind",
        Input::Select {
            options: vec![option("food", "Food"), option("craft", "Craft")],
            value: Some(kind).filter(|kind| kind == "food" || kind == "craft"),
        },
    ))
    .field("since", "Since", date("since"))
    .field("until", "Until", date("until"))
    .field(
        "paid",
        "Paid only",
        Input::Checkbox {
            checked: value("paid") == "true",
        },
    )
}
