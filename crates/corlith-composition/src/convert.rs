//! Between designed and ordinary, both ways (docs/design/page-designer.md, section 3.4).
//!
//! | From → to | Function | Loss |
//! |---|---|---|
//! | ordinary → designed | [`add_design`] ([`remove_design`] undoes it) | none |
//! | designed → shown without design, and back | [`show_without_design`], [`show_design`] | none |
//! | designed → ordinary | [`simplify`] | listed first, part by part |
//!
//! The lossless ones work on the stored value and touch the design's own key alone, so every
//! other byte of it stays.

use corlith_core::{Message, Text, msg};
use serde_json::{Map, Value, json};

use crate::MAX_DEPTH;
use crate::check::{DesignedRules, check};
use crate::design::{Design, OwnDesign, PartDesign};
use crate::model::Composition;
use crate::plain::{self, Loss};
use crate::settings::CompositionSettings;
use crate::versions::CURRENT;

fn not_a_composition() -> Text {
    msg!("composition-not-object").into()
}

/// `value` with an empty design. A value that has a design already is refused.
pub fn add_design(value: &Value) -> Result<Value, Text> {
    let mut out = value.clone();
    let map = match out.as_object_mut() {
        Some(map) if map.get("parts").is_some_and(Value::is_array) => map,
        _ => return Err(not_a_composition()),
    };
    if map.contains_key("design") {
        return Err(msg!("composition-convert-has-design").into());
    }
    map.insert("design".to_owned(), json!({ "version": CURRENT }));
    Ok(out)
}

/// `value` without its design, when that loses nothing: the design says nothing, and no part
/// needs one. Otherwise [`simplify`] is the way, which says what is lost.
pub fn remove_design(value: &Value) -> Result<Value, Text> {
    let composition = Composition::from_value(value).ok_or_else(not_a_composition)?;
    let says_nothing = match &composition.design {
        None => return Ok(value.clone()),
        Some(Design::Own(own)) => *own == OwnDesign::empty(),
        Some(_) => false,
    };
    if !says_nothing
        || !plain::with_losses(&composition.parts, None, u8::MAX)
            .1
            .is_empty()
    {
        return Err(msg!("composition-convert-not-empty").into());
    }
    let mut out = value.clone();
    if let Some(map) = out.as_object_mut() {
        map.remove("design");
    }
    Ok(out)
}

/// The design's object, when it is the composition's own and of a version this Corlith knows.
fn own_design(value: &mut Value) -> Result<&mut Map<String, Value>, Text> {
    let composition = Composition::from_value(value).ok_or_else(not_a_composition)?;
    match composition.design {
        Some(Design::Own(_)) => value
            .get_mut("design")
            .and_then(Value::as_object_mut)
            .ok_or_else(not_a_composition),
        Some(Design::Newer(_)) => Err(msg!("composition-design-newer").into()),
        Some(Design::Followed(_)) => Err(msg!("composition-convert-follows").into()),
        None => Err(msg!("composition-convert-no-design").into()),
    }
}

/// `value` with its design kept and not shown. Conditions still apply.
pub fn show_without_design(value: &Value) -> Result<Value, Text> {
    let mut out = value.clone();
    own_design(&mut out)?.insert("off".to_owned(), Value::Bool(true));
    Ok(out)
}

/// `value` with its design shown again.
pub fn show_design(value: &Value) -> Result<Value, Text> {
    let mut out = value.clone();
    own_design(&mut out)?.remove("off");
    Ok(out)
}

/// What [`simplify`] would do. The simplified composition is only given by
/// [`accept`](Self::accept), so nobody gets it without having had the losses.
#[derive(Debug, Clone, PartialEq)]
pub struct Simplification {
    losses: Vec<Loss>,
    composition: Composition,
}

impl Simplification {
    /// Everything that is lost or becomes something else, in the order of the page.
    pub fn losses(&self) -> &[Loss] {
        &self.losses
    }

    /// The simplified composition, once a person has agreed to the losses.
    pub fn accept(self) -> Composition {
        self.composition
    }
}

/// `composition` without its design and with every kind only designs have in its plain form:
/// what is lost, and the result, which holds nothing an ordinary field would not know and is
/// valid under `settings`. `original` is the design a translation follows.
///
/// Refused while a part has conditions (its words would be shown to everyone), for a design of
/// a newer version, and when the result would break a limit.
pub fn simplify(
    composition: &Composition,
    settings: &CompositionSettings,
    original: Option<&OwnDesign>,
) -> Result<Simplification, Vec<Text>> {
    let nothing = OwnDesign::empty();
    let follows = matches!(composition.design, Some(Design::Followed(_)));
    let design = match (&composition.design, original) {
        (None, _) => &nothing,
        (Some(Design::Own(own)), _) | (Some(Design::Followed(_)), Some(own)) => own,
        (Some(Design::Followed(_)), None) => {
            return Err(vec![msg!("composition-convert-original-needed").into()]);
        }
        (Some(Design::Newer(_)), _) => {
            return Err(vec![msg!("composition-design-newer").into()]);
        }
    };
    let walked = composition.walk();
    let entries = || {
        walked.iter().enumerate().filter_map(|(index, (part, _))| {
            let say = move |what: Message| -> Text {
                what.arg("index", index + 1).arg("kind", part.kind()).into()
            };
            Some((part.id(), design.part(part.id())?, say))
        })
    };
    let conditions: Vec<Text> = entries()
        .filter(|(_, entry, _)| entry.conditions.is_some())
        .map(|(_, _, say)| say(msg!("composition-simplify-condition")))
        .collect();
    if !conditions.is_empty() {
        return Err(conditions);
    }

    let mut losses = Vec::new();
    if design.page.is_some() {
        losses.push(Loss {
            part: None,
            what: msg!("composition-simplify-page").into(),
        });
    }
    if follows {
        losses.push(Loss {
            part: None,
            what: msg!("composition-simplify-follow").into(),
        });
    }
    let depth = settings.max_depth.min(MAX_DEPTH);
    let (parts, content) = plain::with_losses(&composition.parts, Some(settings), depth);
    // Both lists by the order of the parts.
    let mut by_part: Vec<(usize, Loss)> = Vec::new();
    let position = |id: &str| walked.iter().position(|(part, _)| part.id() == id);
    for (id, entry, say) in entries() {
        by_part.extend(entry_losses(entry).into_iter().map(|what| {
            let loss = Loss {
                part: Some(id.to_owned()),
                what: say(what),
            };
            (position(id).unwrap_or(usize::MAX), loss)
        }));
    }
    for loss in content {
        let at = loss.part.as_deref().and_then(position);
        by_part.push((at.unwrap_or(usize::MAX), loss));
    }
    by_part.sort_by_key(|(at, _)| *at);
    losses.extend(by_part.into_iter().map(|(_, loss)| loss));

    let simplified = Composition::plain(parts);
    let value = serde_json::to_value(&simplified).map_err(|_| vec![not_a_composition()])?;
    check(&value, settings, DesignedRules::all())?;
    Ok(Simplification {
        losses,
        composition: simplified,
    })
}

/// What goes with a part's entry.
fn entry_losses(entry: &PartDesign) -> Vec<Message> {
    let mut out = Vec::new();
    let mut lose = |set: bool, what: Message| {
        if set {
            out.push(what);
        }
    };
    lose(
        entry.styles.is_some()
            || entry.shared.is_some()
            || entry.pattern.is_some()
            || entry.edges.is_some(),
        msg!("composition-simplify-look"),
    );
    lose(entry.anchor.is_some(), msg!("composition-simplify-anchor"));
    lose(entry.hide_on.is_some(), msg!("composition-simplify-hide"));
    lose(
        entry.motion.is_some() || entry.scroll.is_some(),
        msg!("composition-simplify-motion"),
    );
    lose(
        entry.name.is_some() || entry.label.is_some() || entry.element.is_some(),
        msg!("composition-simplify-names"),
    );
    out
}
