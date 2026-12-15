//! Image styles: named derivative pipelines (scale, resize, crop, format, quality).
//!
//! Only styles the site defines can be rendered, and only through signed URLs (see
//! [`derivatives`](crate::derivatives)), so a visitor cannot request arbitrary sizes.

use corlith_core::{Error, MachineName, Result, ValidationErrors};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::image::RasterFormat;

/// Largest target side, in pixels.
pub const MAX_SIDE: u32 = 4096;
/// Most operations in one style.
pub const MAX_OPERATIONS: usize = 8;

/// Names Windows reserves for devices in every directory: a style is a directory of the
/// local backend (`styles/<style>/…`), so a style with one of these names would address a
/// device there (eighth review, part C, storage-path confinement).
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Where a crop keeps the image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    #[default]
    Center,
    TopLeft,
    Top,
    Bottom,
}

/// One step of a style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    /// Fit inside the box, keeping the aspect ratio; never enlarges unless `upscale`.
    Scale {
        width: Option<u32>,
        height: Option<u32>,
        #[serde(default)]
        upscale: bool,
    },
    /// Exactly this size (may distort).
    Resize { width: u32, height: u32 },
    /// Cover the box keeping the aspect ratio, then crop the overflow (centred).
    ScaleAndCrop { width: u32, height: u32 },
    /// Cut out at most this size.
    Crop {
        width: u32,
        height: u32,
        #[serde(default)]
        anchor: Anchor,
    },
}

/// A named derivative pipeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageStyle {
    pub name: MachineName,
    #[serde(default)]
    pub label: String,
    pub operations: Vec<Operation>,
    /// Output format; `None` keeps the source format.
    #[serde(default)]
    pub format: Option<RasterFormat>,
    /// JPEG quality, 1–100.
    #[serde(default = "ImageStyle::default_quality")]
    pub quality: u8,
}

impl ImageStyle {
    fn default_quality() -> u8 {
        82
    }

    pub fn new(name: MachineName, operations: Vec<Operation>) -> Self {
        Self {
            label: name.to_string(),
            name,
            operations,
            format: None,
            quality: Self::default_quality(),
        }
    }

    pub fn with_format(mut self, format: RasterFormat) -> Self {
        self.format = Some(format);
        self
    }

    /// Check the bounds that keep one derivative cheap.
    pub fn validate(&self) -> Result<()> {
        let mut errors = ValidationErrors::new();
        if DEVICE_NAMES.contains(&self.name.as_str()) {
            errors.add("name", "is a device name on Windows; choose another");
        }
        if self.operations.is_empty() || self.operations.len() > MAX_OPERATIONS {
            errors.add(
                "operations",
                format!("a style has 1 to {MAX_OPERATIONS} operations"),
            );
        }
        if !(1..=100).contains(&self.quality) {
            errors.add("quality", "must be between 1 and 100");
        }
        let side_ok = |side: u32| (1..=MAX_SIDE).contains(&side);
        for (index, operation) in self.operations.iter().enumerate() {
            let ok = match *operation {
                Operation::Scale { width, height, .. } => {
                    (width.is_some() || height.is_some())
                        && width.is_none_or(side_ok)
                        && height.is_none_or(side_ok)
                }
                Operation::Resize { width, height }
                | Operation::ScaleAndCrop { width, height }
                | Operation::Crop { width, height, .. } => side_ok(width) && side_ok(height),
            };
            if !ok {
                errors.add(
                    format!("operations.{index}"),
                    format!("sides must be between 1 and {MAX_SIDE} pixels"),
                );
            }
        }
        errors.into_result()
    }

    /// A short hash of what the style renders (not its name or label): part of every
    /// derivative's storage key and signature, so changing a style never serves an old
    /// rendering and invalidates old URLs.
    pub fn digest(&self) -> Result<String> {
        let rendering = serde_json::to_vec(&(&self.operations, self.format, self.quality))
            .map_err(Error::internal)?;
        Ok(hex::encode(&Sha256::digest(rendering)[..8]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> MachineName {
        MachineName::new(value).expect("valid")
    }

    #[test]
    fn windows_device_names_are_not_styles() {
        let scale = vec![Operation::Scale {
            width: Some(10),
            height: None,
            upscale: false,
        }];
        for device in ["con", "nul", "aux", "prn", "com1", "lpt9"] {
            let style = ImageStyle::new(name(device), scale.clone());
            assert!(style.validate().is_err(), "{device}");
        }
        assert!(ImageStyle::new(name("console"), scale).validate().is_ok());
    }

    #[test]
    fn styles_are_bounded() {
        let ok = ImageStyle::new(
            name("thumb"),
            vec![Operation::ScaleAndCrop {
                width: 100,
                height: 100,
            }],
        );
        assert!(ok.validate().is_ok());
        for bad in [
            vec![],
            vec![Operation::Scale {
                width: None,
                height: None,
                upscale: false,
            }],
            vec![Operation::Resize {
                width: 0,
                height: 10,
            }],
            vec![Operation::Crop {
                width: 10,
                height: MAX_SIDE + 1,
                anchor: Anchor::Top,
            }],
            vec![Operation::Scale {
                width: Some(MAX_SIDE + 1),
                height: None,
                upscale: true,
            }],
            vec![
                Operation::Resize {
                    width: 1,
                    height: 1
                };
                MAX_OPERATIONS + 1
            ],
        ] {
            assert!(ImageStyle::new(name("x"), bad).validate().is_err());
        }
        let quality = ImageStyle {
            quality: 0,
            ..ok.clone()
        };
        assert!(quality.validate().is_err());
    }

    #[test]
    fn the_digest_follows_the_rendering_only() {
        let a = ImageStyle::new(
            name("a"),
            vec![Operation::Resize {
                width: 10,
                height: 10,
            }],
        );
        let renamed = ImageStyle {
            name: name("b"),
            label: "B".into(),
            ..a.clone()
        };
        assert_eq!(
            a.digest().expect("digest"),
            renamed.digest().expect("digest")
        );
        let webp = a.clone().with_format(RasterFormat::Webp);
        assert_ne!(a.digest().expect("digest"), webp.digest().expect("digest"));
        assert_eq!(a.digest().expect("digest").len(), 16);
        let parsed: ImageStyle = serde_json::from_value(serde_json::json!({
            "name": "card",
            "operations": [{"op": "scale", "width": 300}, {"op": "crop", "width": 300, "height": 200}],
            "format": "webp",
        }))
        .expect("parses");
        assert_eq!(parsed.quality, 82);
        assert!(parsed.validate().is_ok());
        assert!(
            serde_json::from_value::<ImageStyle>(serde_json::json!({
                "name": "card", "operations": [{"op": "shell", "cmd": "rm"}],
            }))
            .is_err()
        );
    }
}
