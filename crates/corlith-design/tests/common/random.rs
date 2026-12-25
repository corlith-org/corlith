//! Random designs made from the table, some with values it does not allow.

use serde_json::{Map, Value, json};

const TABLE: &str = include_str!("../../properties.json");

/// `CORLITH_DESIGN_SEED`, or one of this run's own.
pub fn seed() -> u64 {
    std::env::var("CORLITH_DESIGN_SEED").map_or_else(
        |_| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock after 1970")
                .as_secs()
        },
        |seed| seed.parse().expect("a number"),
    )
}

/// SplitMix64: enough for choosing test values, and the same on every machine.
pub struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit.max(1) as u64) as usize
    }

    fn one_in(&mut self, many: usize) -> bool {
        self.below(many) == 0
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn between(&mut self, min: i64, max: i64) -> i64 {
        match self.below(6) {
            0 => min,
            1 => max,
            2 => 0_i64.clamp(min, max),
            _ => min + (self.next() % (max - min + 1).unsigned_abs()) as i64,
        }
    }

    fn name(&mut self) -> String {
        const NAMES: [&str; 5] = ["l", "brand", "brand_dark", "a1_b2__c", "z9"];
        (*self.pick(&NAMES)).to_owned()
    }
}

pub struct Maker {
    table: Value,
    random: Random,
    /// One value in this many is replaced by one that may be refused.
    hostile: usize,
}

impl Maker {
    pub fn new(seed: u64) -> Self {
        Self {
            table: serde_json::from_str(TABLE).expect("json"),
            random: Random(seed),
            hostile: 1,
        }
    }

    /// `count` designs, each with the devices of its site: `{ design, devices }`.
    pub fn cases(&mut self, count: usize) -> Vec<Value> {
        (0..count)
            .map(|index| {
                // Most designs are valid throughout, so that much is compiled and not only refused.
                self.hostile = if index % 4 == 0 { 60 } else { usize::MAX };
                let design = self.design();
                json!({ "design": design, "devices": self.devices() })
            })
            .collect()
    }

    fn hostile(&mut self) -> Value {
        const TEXT: [&str; 8] = [
            "red;}body{",
            "url(x)",
            "",
            "constructor",
            "__proto__",
            "&",
            "{0}",
            "\u{e9}\u{1f600}",
        ];
        match self.random.below(11) {
            0 => Value::Null,
            1 => json!(1.5),
            2 => json!(-1),
            3 => json!(9_007_199_254_740_991_i64),
            4 => json!([]),
            5 => json!({}),
            6 => json!({ "token": "text", "size": "l" }),
            // Whole numbers spelled as fractions, which JavaScript cannot tell from others.
            7 => json!(2000.0),
            8 => json!(-0.0),
            9 => json!(1e3),
            _ => json!(self.random.pick(&TEXT)),
        }
    }

    fn whole(&mut self, of: &Value) -> Value {
        let limit = |key: &str| of[key].as_i64().expect("a limit");
        json!(self.random.between(limit("min"), limit("max")))
    }

    fn length(&mut self, of: &Value) -> Value {
        if of.get("scale").is_some() && self.random.one_in(2) {
            return json!({ "size": self.random.name() });
        }
        let units = of["units"].as_array().expect("units");
        let unit = self.random.pick(units).clone();
        json!({ "length": self.whole(of), "unit": unit })
    }

    fn value(&mut self, of: &Value) -> Value {
        if self.random.one_in(self.hostile) {
            return self.hostile();
        }
        let named;
        let of = if let Some(name) = of.as_str() {
            named = self.table["types"][name].clone();
            &named
        } else {
            of
        };
        let keys = |value: &Value| -> Vec<String> {
            value.as_object().expect("a map").keys().cloned().collect()
        };
        match of["type"].as_str().expect("a type") {
            "choice" => json!(self.random.pick(&keys(&of["choices"]))),
            "colour" => {
                let mut colour = match self.random.below(3) {
                    0 => return json!({ "hex": format!("#{:06x}", self.random.below(1 << 24)) }),
                    1 => json!({ "site": self.random.name() }),
                    _ => json!({ "token": self.random.pick(&keys(&self.table["colours"])) }),
                };
                if self.random.one_in(2) {
                    colour["opacity"] = json!(self.random.between(0, 1000));
                }
                colour
            }
            "font" if self.random.one_in(2) => json!({ "site": self.random.name() }),
            "font" => json!({ "token": self.random.pick(&keys(&self.table["fonts"])) }),
            "file" => json!(format!(
                "0190a000-0000-7000-8000-{:012x}",
                self.random.below(1 << 40)
            )),
            "name" => json!(self.random.name()),
            "length" => match self.random.below(6) {
                0 if of["auto"] == true => json!({ "auto": true }),
                1 => json!({ "between": [self.length(of), self.length(of), self.length(of)] }),
                _ => self.length(of),
            },
            "number" | "whole" => self.whole(of),
            "list" => {
                let count: usize = self
                    .random
                    .pick(&keys(&of["css"]))
                    .parse()
                    .expect("a count");
                (0..count).map(|_| self.value(&of["of"])).collect()
            }
            "layers" => {
                let least = of["min"].as_i64().unwrap_or(1);
                let count = self.random.between(least, of["max"].as_i64().expect("max"));
                (0..count).map(|_| self.value(&of["of"])).collect()
            }
            "record" => {
                let mut record = Map::new();
                for (name, field) in of["fields"].as_object().expect("fields") {
                    if field.get("default").is_none() || self.random.one_in(2) {
                        record.insert(name.clone(), self.value(&field["value"]));
                    }
                }
                Value::Object(record)
            }
            "one_of" => {
                let name = self.random.pick(&keys(&of["variants"])).clone();
                let value = self.value(&of["variants"][&name]);
                json!({ name: value })
            }
            other => panic!("the generator does not know the type {other}"),
        }
    }

    fn look(&mut self, state: Option<&str>) -> Value {
        let properties = self.table["properties"].as_array().expect("rows").clone();
        let mut look = Map::new();
        for _ in 0..self.random.below(6) {
            let property = self.random.pick(&properties);
            let allowed = (state.is_none() || property["states"] != false)
                && (state != Some("focus") || property["focus"] != false);
            if allowed || self.random.one_in(self.hostile) {
                let name = property["name"].as_str().expect("a name").to_owned();
                let value = self.value(&property["value"]);
                look.insert(name, value);
            }
        }
        Value::Object(look)
    }

    fn at(&mut self, state: Option<&str>) -> Value {
        let mut at = Map::new();
        for name in ["phone", "tablet", "large", "gone"] {
            if self.random.one_in(3) {
                at.insert(name.to_owned(), self.look(state));
            }
        }
        Value::Object(at)
    }

    fn styles(&mut self) -> Value {
        let mut styles = json!({ "base": self.look(None), "at": self.at(None) });
        for state in ["hover", "focus", "active", "selected"] {
            if self.random.one_in(3) {
                styles[state] = self.look(Some(state));
                if self.random.one_in(2) {
                    styles[state]["at"] = self.at(Some(state));
                }
            }
        }
        styles
    }

    /// An id: now and then one that every JavaScript object inherits something by.
    fn id(&mut self, index: usize) -> String {
        match self.random.below(12) {
            0 => "__proto__".to_owned(),
            1 => "constructor".to_owned(),
            _ => format!("p{index}"),
        }
    }

    /// `null` in the place of something in `part`, which is not the same as leaving it out.
    fn spoil(&mut self, part: &mut Value) {
        const PLACES: [&str; 7] = [
            "/styles",
            "/shared",
            "/hide_on",
            "/styles/self",
            "/styles/self/base",
            "/styles/self/at",
            "/styles/self/hover",
        ];
        if let Some(place) = part.pointer_mut(self.random.pick(&PLACES)) {
            *place = Value::Null;
        }
    }

    fn design(&mut self) -> Value {
        let mut parts = Map::new();
        for index in 0..self.random.below(5) {
            let mut part = json!({ "styles": { "self": self.styles() } });
            if self.random.one_in(3) {
                let area = *self.random.pick(&["title", "first_letter", "constructor"]);
                part["styles"][area] = self.styles();
            }
            if self.random.one_in(3) {
                part["shared"] = json!([self.random.name()]);
            }
            if self.random.one_in(3) {
                let devices = ["wide", "phone", "tablet", "large", "gone"];
                part["hide_on"] = json!([self.random.pick(&devices), self.random.pick(&devices)]);
            }
            if self.random.one_in(self.hostile.div_ceil(4)) {
                self.spoil(&mut part);
            }
            if self.random.one_in(self.hostile) {
                part = json!(self.random.pick(&["part", ""]));
            }
            parts.insert(self.id(index), part);
        }
        json!({ "version": 1, "page": { "styles": self.styles() }, "parts": parts })
    }

    fn devices(&mut self) -> Value {
        match self.random.below(4) {
            0 => json!([]),
            1 => json!([{ "name": "large", "min": 1600 }, { "name": "phone", "max": 600 }]),
            2 => {
                json!([{ "name": "phone", "max": 700 }, { "name": "tablet", "max": 700 }, { "name": "large", "min": 701 }])
            }
            _ => self.table["devices"].clone(),
        }
    }
}
