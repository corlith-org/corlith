//! Forms as a package may have them drawn: how much room a field takes, what is seen of its label,
//! and one form in several looks. A piece of the same form takes its look from its settings.

use corlith_plugin_sdk::prelude::*;
use corlith_plugin_sdk::ui::{Arrange, Extent, FormField, FormLook, Mark, Width};

fn words(name: &str, label: &str) -> FormField {
    FormField::new(
        name,
        label,
        Input::Text {
            value: String::new(),
            max_length: Some(80),
        },
    )
}

fn one_of(names: &[&str]) -> Vec<SelectOption> {
    names
        .iter()
        .map(|name| SelectOption {
            value: name.to_lowercase(),
            label: (*name).into(),
        })
        .collect()
}

/// A place at the table: what a stall holder fills in.
pub fn place() -> Form {
    let mut street = words("street", "Street and number").hide_label();
    street.placeholder = "Street and number".into();
    let mut code = words("code", "Post code").width(Width::Third);
    code.layout.size = Extent::Medium;
    let mut days = FormField::new(
        "days",
        "Which days?",
        Input::Checkboxes {
            options: one_of(&["Friday", "Saturday", "Sunday"]),
            values: vec!["saturday".into()],
        },
    );
    days.layout.arrange = Arrange::Three;
    let mut paid = FormField::new(
        "paid",
        "How will you pay?",
        Input::Radio {
            options: one_of(&["Card", "Cash", "Invoice"]),
            value: None,
        },
    )
    .required();
    paid.layout.arrange = Arrange::Inline;
    let email = Input::Email {
        value: String::new(),
    };
    let mut email = FormField::new("email", "Your email", email)
        .width(Width::Half)
        .required();
    email.description = "For the confirmation only.".into();
    Form::new("find", "Keep a place")
        .with(words("name", "Your name").width(Width::Half).required())
        .with(email)
        .with(street)
        .with(code)
        .with(words("town", "Town").width(Width::TwoThirds))
        .with(days)
        .with(paid)
        .field(
            "rules",
            "I have read the rules",
            Input::Checkbox { checked: false },
        )
}

/// The page that has the form in each of `looks`.
pub fn looks() -> UiDocument {
    let looks = [
        ("As the theme has it", ""),
        (
            "Modern",
            "boxes=filled;corners=rounded;spacing=loose;controls=large",
        ),
        (
            "Classic",
            "corners=square;spacing=tight;controls=small;frame=line",
        ),
        (
            "On the accent",
            "colours=accent;corners=round;button_place=whole",
        ),
        (
            "Changed over",
            "colours=reversed;boxes=underlined;labels=beside",
        ),
        (
            "On the surface",
            "colours=surface;boxes=filled;button=outlined;button_place=end",
        ),
    ];
    let mut page = UiDocument::new("One form in six looks");
    for (title, code) in looks {
        let form = place().look(FormLook::from_code(code).unwrap_or_default());
        page = page.push(UiNode::section(
            Some(title.into()),
            vec![UiNode::Form(form)],
        ));
    }
    page
}

/// The piece `place`, in the look that was chosen where it was placed.
pub fn piece(settings: &Value) -> UiDocument {
    let code = settings["look"].as_str().unwrap_or_default();
    let look = FormLook::from_code(code).unwrap_or_default();
    UiDocument::new("").push(UiNode::Form(place().look(look)))
}

const COUNTRIES: [&str; 12] = [
    "Austria",
    "Belgium",
    "Denmark",
    "France",
    "Germany",
    "Ireland",
    "Italy",
    "Luxembourg",
    "Netherlands",
    "Österreich",
    "Portugal",
    "Spain",
];

/// The page that has what an input can be beside its kind.
pub fn inputs() -> UiDocument {
    let number = Input::Number {
        value: Some(2.0),
        min: Some(1.0),
        max: Some(6.0),
    };
    let mut metres = FormField::new("metres", "Metres of stall", number)
        .width(Width::Half)
        .required();
    metres.step = Some(0.5);
    metres.description = "Half metres are fine.".into();
    let holder = Input::Email {
        value: "ada@example.org".into(),
    };
    let country = Input::Select {
        options: one_of(&COUNTRIES),
        value: None,
    };
    let mut country = FormField::new("country", "Country", country).required();
    country.searchable = true;
    let mark = |picture: &str, icon: &str| Mark {
        picture: picture.into(),
        icon: icon.into(),
    };
    let choice = |names: &[&str]| Input::Radio {
        options: one_of(names),
        value: None,
    };
    let mut travel = FormField::new(
        "travel",
        "How do you bring your goods?",
        choice(&["Van", "Post"]),
    );
    travel.layout.arrange = Arrange::Inline;
    travel.marks.insert("van".into(), mark("", "truck"));
    travel.marks.insert("post".into(), mark("", "mail"));
    let mut hall = FormField::new("hall", "Which hall?", choice(&["North", "South"]));
    hall.layout.arrange = Arrange::Two;
    hall.marks.insert("north".into(), mark("/files/north", ""));
    hall.marks.insert("south".into(), mark("/files/south", ""));
    let helpers = Input::Repeat {
        fields: vec![
            words("name", "Helper"),
            FormField::new("fee", "", Input::Hidden { value: "5".into() }),
        ],
        min: 0,
        max: 3,
    };
    let rules = Input::Checkbox { checked: false };
    let form = Form::new("find", "Send")
        .with(
            FormField::note(
                "about",
                "You can change all this until the day before. See the rules.",
            )
            .link("the rules", "/events"),
        )
        .with(metres)
        .with(
            FormField::new("holder", "Your address", holder)
                .width(Width::Half)
                .readonly(),
        )
        .with(country)
        .with(travel)
        .with(hall)
        .field("helpers", "Who helps you?", helpers)
        .with(
            FormField::new("rules", "I have read the terms of the hall", rules)
                .link("the terms of the hall", "https://example.org/terms")
                .required(),
        );
    UiDocument::new("What an input can be").push(UiNode::Form(form))
}

/// A message to the fair: counted and corrected while it is typed, answered in place.
pub fn message() -> UiDocument {
    let email = Input::Email {
        value: String::new(),
    };
    let mut email = FormField::new("email", "Your email", email).required();
    email.suggest = true;
    let mut subject = words("subject", "What is it about?");
    subject.count = true;
    let text = Input::Textarea {
        value: String::new(),
    };
    let mut text = FormField::new("text", "Your message", text).required();
    text.count = true;
    let form = Form::new("message", "Send the message")
        .with(email)
        .with(subject)
        .with(text);
    UiDocument::new("Write to the fair")
        .push(UiNode::Updates {
            region: "said".into(),
            children: vec![UiNode::Form(form)],
        })
        .push(UiNode::Region {
            id: "said".into(),
            children: vec![UiNode::text("We answer within two days.")],
            refresh: None,
        })
}

/// What the message is answered with.
pub fn thanks(fields: &[(String, String)]) -> UiDocument {
    let email = fields.iter().find(|(name, _)| name == "email");
    let email = email.map(|(_, value)| value.as_str()).unwrap_or_default();
    UiDocument::new("Thank you").push(UiNode::Answer {
        focus: true,
        children: vec![UiNode::notice(
            NoticeLevel::Success,
            format!("Thank you. We write to {email}."),
        )],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_would_draw_it() {
        let wrong = json!({ "look": "colours=red" });
        let round = json!({ "look": "corners=round" });
        for shown in [
            looks(),
            inputs(),
            message(),
            thanks(&[]),
            piece(&wrong),
            piece(&round),
        ] {
            shown.validate("/plugins/fairs/").expect("nothing wrong");
        }
        assert_ne!(piece(&wrong), piece(&round));
    }
}
