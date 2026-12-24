//! What the window keeps between runs, expressed in the settings file format.
//!
//! The file describes cards as "card -> region -> source". The pilot finds regions by itself, so
//! every slot has a card with a stand-in region (`slot-N`); regions drawn by hand are `mark-N`.

use crate::people::MAX_PEOPLE;
use crate::pilot::FRIEND;
use crate::spots::{Area, SIZE};
use together_core::RegionRect;
use together_overlay::CardBounds;
use together_system::settings::{
    Card, CardAppearance, CardPlacement, Decor, Filter, Frame, Rect, Region, Settings, Shape,
    Source, SourceKind, SourceMatch,
};

const CALL: &str = "call";
const MARK: &str = "mark-";
/// `placement.monitor` of a card the user has not placed.
const NOWHERE: &str = "none";
const PLACED: &str = "desktop";

/// True until this version showed the cameras once: nothing about cards is stored before that.
pub fn is_new(s: &Settings) -> bool {
    !s.sources.iter().any(|x| x.id == CALL)
}

/// Makes sure there is one card per possible person, and one for the user's own camera. Unknown leftovers are dropped.
pub fn complete(s: &mut Settings) {
    if !s.sources.iter().any(|x| x.id == CALL) {
        s.sources = vec![Source {
            id: CALL.into(),
            kind: SourceKind::Discord,
            matcher: SourceMatch {
                process_name: "Discord.exe".into(),
                window_class: "Chrome_WidgetWin_1".into(),
            },
        }];
        s.regions.clear();
        s.cards.clear();
        s.layouts.clear();
    }
    for n in 1..=FRIEND + 1 {
        let region = format!("slot-{n}");
        if !s.regions.iter().any(|r| r.id == region) {
            s.regions.push(Region {
                id: region.clone(),
                source_id: CALL.into(),
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
            });
        }
        let id = format!("card-{n}");
        if !s.cards.iter().any(|c| c.id == id) {
            s.cards.push(Card {
                id,
                region_id: region,
                label: String::new(),
                visible: true,
                appearance: CardAppearance {
                    version: 1,
                    shape: Shape::Rounded,
                    frame: Frame::None,
                    border_color: "#FFFFFF".into(),
                    border_width: 0.0,
                    radius: 22.0,
                    padding: 0.0,
                    decor_opacity: 1.0,
                    decor_scale: 1.0,
                    shadow: true,
                    filter: Filter::None,
                    intensity: 0.0,
                    preset_id: None,
                },
                placement: CardPlacement {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                    monitor: NOWHERE.into(),
                    window_opacity: 1.0,
                    click_through: false,
                    z_order: 0,
                    locked: false,
                },
                decor: Decor::default(),
            });
        }
    }
    s.cards.retain(|c| c.id.starts_with("card-"));
    s.cards.sort_by(|a, b| a.id.cmp(&b.id));
    s.cards.truncate(FRIEND + 1);
}

/// The settings without cards, for a user who has not shown the cameras yet.
pub fn without_cards(s: &Settings) -> Settings {
    let mut s = s.clone();
    s.layouts.clear();
    s.cards.clear();
    s.regions.clear();
    s.sources.clear();
    s
}

pub fn spots(s: &Settings) -> Vec<Option<CardBounds>> {
    let one = |c: &Card| {
        let p = &c.placement;
        (p.monitor != NOWHERE).then_some(CardBounds {
            x: p.x as i32,
            y: p.y as i32,
            width: p.width as u32,
            height: p.height as u32,
        })
    };
    s.cards.iter().map(one).collect()
}

pub fn put_spots(s: &mut Settings, spots: &[Option<CardBounds>]) {
    for (c, b) in s.cards.iter_mut().zip(spots) {
        let p = &mut c.placement;
        match b {
            Some(b) => {
                p.x = b.x.into();
                p.y = b.y.into();
                p.width = b.width.max(1).into();
                p.height = b.height.max(1).into();
                p.monitor = PLACED.into();
            }
            None => p.monitor = NOWHERE.into(),
        }
    }
}

/// Shapes that are as wide as high get 1.2 of the height, see [`crate::spots::size`].
pub fn is_even(shape: Shape) -> bool {
    matches!(shape, Shape::Circle | Shape::Heart | Shape::Square)
}

/// Card height as a fraction of the screen.
pub fn fraction(shape: Shape, height: u32, area: Area) -> f32 {
    let k = if is_even(shape) { 1.2 } else { 1.0 };
    (height as f32 / area.h.max(1) as f32 / k).clamp(*SIZE.start(), *SIZE.end())
}

/// The size of the first placed card.
pub fn size(s: &Settings, area: Area) -> Option<f32> {
    let i = spots(s).iter().position(Option::is_some)?;
    let height = spots(s)[i]?.height;
    Some(fraction(s.cards[i].appearance.shape, height, area))
}

pub fn marks(s: &Settings) -> Vec<RegionRect> {
    s.regions
        .iter()
        .filter(|r| r.id.starts_with(MARK))
        .filter_map(|r| {
            let r = r.rect;
            RegionRect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32).ok()
        })
        .take(MAX_PEOPLE)
        .collect()
}

pub fn put_marks(s: &mut Settings, marks: &[RegionRect]) {
    s.regions.retain(|r| !r.id.starts_with(MARK));
    for (n, m) in marks.iter().enumerate() {
        // f32 sums may exceed 1 by a rounding error; the file format does not allow that.
        let (x, y) = (f64::from(m.x), f64::from(m.y));
        s.regions.push(Region {
            id: format!("{MARK}{}", n + 1),
            source_id: CALL.into(),
            rect: Rect {
                x,
                y,
                w: f64::from(m.w).min(1.0 - x),
                h: f64::from(m.h).min(1.0 - y),
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = Area {
        x: 0,
        y: 0,
        w: 1920,
        h: 1040,
    };

    #[test]
    fn everything_survives_the_file() {
        let mut s = Settings::default();
        assert!(is_new(&s));
        complete(&mut s);
        assert_eq!(s.cards.len(), FRIEND + 1);
        assert_eq!(size(&s, SCREEN), None);
        let at = CardBounds {
            x: -1200,
            y: 40,
            width: 370,
            height: 208,
        };
        let places = vec![None, Some(at), None, None, None, None, None, None];
        put_spots(&mut s, &places);
        s.cards[1].decor.mask = Some("cat".into());
        let drawn = [
            RegionRect::new(0.1, 0.2, 0.3, 0.4).unwrap(),
            RegionRect::new(0.7, 0.6, 0.3, 0.4).unwrap(),
        ];
        put_marks(&mut s, &drawn);
        let mut back = Settings::from_json(&s.to_json().unwrap()).expect("valid file");
        complete(&mut back);
        assert_eq!(back, s, "nothing to add the second time");
        assert_eq!(spots(&back), places);
        assert_eq!(marks(&back).len(), 2);
        assert!((size(&back, SCREEN).unwrap() - 0.2).abs() < 0.001);
        put_marks(&mut back, &[]);
        assert!(marks(&back).is_empty());
        assert!(back.validate().is_ok());
    }

    #[test]
    fn cards_of_the_first_versions_are_replaced() {
        let mut s = Settings::default();
        complete(&mut s);
        s.sources[0].id = "src-1".into();
        for r in &mut s.regions {
            r.source_id = "src-1".into();
        }
        s.cards.truncate(2);
        complete(&mut s);
        assert_eq!(s.cards.len(), FRIEND + 1);
        assert!(s.validate().is_ok());
        assert!(is_new(&without_cards(&s)) && without_cards(&s).validate().is_ok());
    }
}
