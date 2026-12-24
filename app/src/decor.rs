//! The catalogue of decorations (pictures around a card) and masks (models worn on the head).
//! Both are unpacked when first worn and then shared by all cards.

use std::collections::HashMap;
use std::sync::Arc;
use together_overlay::{Anchor, Costume, Decor, DecorLayer, Hold, Model, Piece, SpriteImage};

/// A picture, compiled into the program.
#[derive(Debug, Clone, Copy)]
pub struct Art {
    name: &'static str,
    png: &'static [u8],
}

macro_rules! art {
    ($($id:ident, $name:literal;)*) => {
        $(const $id: Art = Art {
            name: $name,
            png: include_bytes!(concat!("../../design/v3/art/", $name, ".png")),
        };)*
    };
}
art! {
    BOW, "bow";
    CAT, "cat";
    CHERRY, "cherry";
    HEART, "heart";
    MOON, "moon";
    STAR, "star";
}

/// Offsets and widths are shares of the short side of the card.
#[derive(Debug, Clone, Copy)]
pub struct Layer {
    art: Art,
    anchor: Anchor,
    offset: (f32, f32),
    width: f32,
    turn: f32,
    behind: bool,
}

pub struct Item {
    /// Stable id stored in the settings file.
    pub id: &'static str,
    /// Key of the label in the `Tr` table.
    pub label: &'static str,
    pub layers: &'static [Layer],
    pub worn: &'static [Worn],
}

/// A model at its place on the head; lengths in centimetres of the head.
#[derive(Debug, Clone, Copy)]
pub struct Worn {
    mesh: &'static [u8],
    hold: Hold,
    at: [f32; 3],
    scale: f32,
    tilt: f32,
}

macro_rules! worn {
    ($name:literal, $hold:ident, $at:expr, $scale:expr, $tilt:expr) => {
        Worn {
            mesh: include_bytes!(concat!("../../design/v3/models/", $name, ".mesh")),
            hold: Hold::$hold,
            at: $at,
            scale: $scale,
            tilt: $tilt,
        }
    };
}

const fn card(art: Art, u: f32, v: f32, offset: (f32, f32), width: f32, turn: f32) -> Layer {
    Layer {
        art,
        anchor: Anchor::Card { u, v },
        offset,
        width,
        turn,
        behind: false,
    }
}

const fn behind(l: Layer) -> Layer {
    Layer { behind: true, ..l }
}

const fn mask(id: &'static str, label: &'static str, worn: &'static [Worn]) -> Item {
    Item {
        id,
        label,
        layers: &[],
        worn,
    }
}

const NONE: Item = Item {
    id: "none",
    label: "none",
    layers: &[],
    worn: &[],
};

/// Decorations. Index 0 is "nothing".
pub static FRAMES: &[Item] = &[
    NONE,
    Item {
        id: "bow",
        label: "frame-bow",
        layers: &[card(BOW, 0.5, 0.0, (0.0, 0.02), 0.52, 0.0)],
        worn: &[],
    },
    Item {
        id: "cherry",
        label: "frame-cherry",
        layers: &[card(CHERRY, 1.0, 1.0, (-0.1, -0.1), 0.36, 8.0)],
        worn: &[],
    },
    Item {
        id: "hearts",
        label: "frame-hearts",
        layers: &[
            card(HEART, 0.0, 0.0, (0.07, 0.08), 0.32, -14.0),
            card(HEART, 1.0, 1.0, (-0.08, -0.07), 0.38, 12.0),
            card(HEART, 1.0, 1.0, (-0.34, 0.0), 0.18, -10.0),
        ],
        worn: &[],
    },
    Item {
        id: "night",
        label: "frame-night",
        layers: &[
            card(MOON, 1.0, 0.0, (-0.08, 0.09), 0.36, 0.0),
            card(STAR, 0.0, 1.0, (0.08, -0.08), 0.3, -8.0),
            card(STAR, 0.0, 1.0, (0.3, 0.0), 0.16, 14.0),
        ],
        worn: &[],
    },
    Item {
        id: "cat",
        label: "frame-cat",
        layers: &[behind(card(CAT, 0.5, 0.0, (0.0, -0.11), 0.9, 0.0))],
        worn: &[],
    },
];

/// Masks. Index 0 is "no mask".
pub static MASKS: &[Item] = &[
    NONE,
    mask(
        "cat",
        "mask-cat",
        &[
            worn!("cat", Head, [0.0, 9.1, -0.6], 8.8, 0.0),
            worn!("catface", Nose, [0.0, -1.1, 7.9], 6.4, 0.0),
        ],
    ),
    mask(
        "bunny",
        "mask-bunny",
        &[worn!("bunny", Head, [-0.6, 12.5, -0.6], 7.6, 0.0)],
    ),
    mask(
        "glasses",
        "mask-glasses",
        &[worn!("glasses", Bridge, [0.0, 2.5, 6.1], 6.6, 0.0)],
    ),
    mask(
        "stache",
        "mask-stache",
        &[worn!("stache", Lip, [0.0, -2.7, 6.7], 4.0, 0.0)],
    ),
    mask(
        "crown",
        "mask-crown",
        &[worn!("crown", Head, [0.0, 14.0, -1.0], 8.4, 7.0)],
    ),
];

/// Position of `id` in `items`; unknown or missing ids mean "none".
pub fn index_of(items: &[Item], id: Option<&str>) -> usize {
    id.and_then(|id| items.iter().position(|i| i.id == id))
        .unwrap_or(0)
}

/// The id to store for `index` (`None` for "none").
pub fn id_of(items: &[Item], index: usize) -> Option<&'static str> {
    items.get(index).filter(|_| index > 0).map(|i| i.id)
}

fn decode(png: &[u8]) -> Option<SpriteImage> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().ok()?;
    let mut rgba = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut rgba).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    rgba.truncate(info.buffer_size());
    Some(SpriteImage {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Decoded pictures and the decor made from them.
#[derive(Default)]
pub struct Wardrobe {
    images: HashMap<&'static str, Arc<SpriteImage>>,
    made: HashMap<usize, Arc<Decor>>,
    costumes: HashMap<usize, Arc<Costume>>,
}

impl Wardrobe {
    pub fn mask(&mut self, index: usize) -> Option<Arc<Costume>> {
        let worn = MASKS.get(index)?.worn;
        if worn.is_empty() {
            return None;
        }
        if let Some(c) = self.costumes.get(&index) {
            return Some(c.clone());
        }
        let mut pieces = Vec::new();
        for w in worn {
            pieces.push(Piece {
                model: Arc::new(Model::parse(w.mesh)?),
                hold: w.hold,
                at: w.at,
                scale: w.scale,
                tilt: w.tilt,
            });
        }
        let c = Arc::new(Costume { pieces });
        self.costumes.insert(index, c.clone());
        Some(c)
    }

    pub fn frame(&mut self, index: usize) -> Option<Arc<Decor>> {
        let item = FRAMES.get(index)?;
        if item.layers.is_empty() {
            return None;
        }
        if let Some(d) = self.made.get(&index) {
            return Some(d.clone());
        }
        let mut layers = Vec::new();
        for l in item.layers {
            let image = match self.images.get(l.art.name) {
                Some(i) => i.clone(),
                None => {
                    let i = Arc::new(decode(l.art.png)?);
                    self.images.insert(l.art.name, i.clone());
                    i
                }
            };
            layers.push(DecorLayer {
                image,
                anchor: l.anchor,
                offset: l.offset,
                width: l.width,
                rotation_deg: l.turn,
                behind: l.behind,
                clip: false,
            });
        }
        let d = Arc::new(Decor { layers });
        self.made.insert(index, d.clone());
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_follow_the_settings_contract() {
        for items in [FRAMES, MASKS] {
            for (n, i) in items.iter().enumerate() {
                assert!(i.id.len() <= 32 && i.id.starts_with(|c: char| c.is_ascii_lowercase()));
                assert!(i.id.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
                assert_eq!(index_of(items, Some(i.id)), n);
                assert_eq!(i.layers.is_empty() && i.worn.is_empty(), n == 0);
            }
            assert_eq!(index_of(items, Some("gone")), 0);
            assert_eq!(id_of(items, 0), None);
            assert_eq!(id_of(items, 1), Some(items[1].id));
        }
    }

    #[test]
    fn every_picture_decodes_once_and_is_shared() {
        let mut w = Wardrobe::default();
        assert!(w.frame(0).is_none() && w.mask(0).is_none() && w.frame(99).is_none());
        for (i, item) in FRAMES.iter().enumerate().skip(1) {
            assert_eq!(w.frame(i).expect("frame").layers.len(), item.layers.len());
        }
        for (i, item) in MASKS.iter().enumerate().skip(1) {
            assert_eq!(w.mask(i).expect("mask").pieces.len(), item.worn.len());
        }
        let twice = [w.mask(1).unwrap(), w.mask(1).unwrap()];
        assert!(Arc::ptr_eq(&twice[0], &twice[1]));
        let hearts = w.frame(3).unwrap();
        assert!(Arc::ptr_eq(
            &hearts.layers[0].image,
            &hearts.layers[1].image
        ));
    }
}
