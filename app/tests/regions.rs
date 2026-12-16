use together::regions::*;
use together_core::{ContentSize, RegionRect};

const HD: ContentSize = ContentSize::new(1920, 1080);

#[test]
fn drag_corners_in_any_order_give_the_same_normalized_rect() {
    let a = region_from_drag(0.2, 0.3, 0.6, 0.7, HD).expect("a");
    let b = region_from_drag(0.6, 0.7, 0.2, 0.3, HD).expect("b");
    let c = region_from_drag(0.6, 0.3, 0.2, 0.7, HD).expect("c");
    for r in [b, c] {
        assert!((r.x - a.x).abs() < 1e-6 && (r.y - a.y).abs() < 1e-6);
        assert!((r.w - a.w).abs() < 1e-6 && (r.h - a.h).abs() < 1e-6);
    }
    assert!((a.x - 0.2).abs() < 1e-6 && (a.y - 0.3).abs() < 1e-6);
    assert!((a.w - 0.4).abs() < 1e-6 && (a.h - 0.4).abs() < 1e-6);
}

#[test]
fn drag_outside_the_frame_is_clamped_to_unit_square() {
    let r = region_from_drag(-0.5, 0.5, 0.5, 1.7, HD).expect("clamped");
    assert_eq!(r.x, 0.0);
    assert!((r.w - 0.5).abs() < 1e-6);
    assert!((r.y - 0.5).abs() < 1e-6);
    assert!((r.y + r.h - 1.0).abs() < 1e-6);
}

#[test]
fn too_small_or_invalid_rects_are_rejected() {
    // 15 px wide on a 1920 px source.
    let w = 15.0 / 1920.0;
    assert_eq!(
        region_from_drag(0.1, 0.1, 0.1 + w, 0.5, HD),
        Err(RegionRejected::TooSmall)
    );
    let h = 15.0 / 1080.0;
    assert_eq!(
        region_from_drag(0.1, 0.1, 0.5, 0.1 + h, HD),
        Err(RegionRejected::TooSmall)
    );
    // Exactly the minimum is accepted.
    let ok = MIN_REGION_PX as f32 / 1920.0;
    assert!(region_from_drag(0.1, 0.1, 0.1 + ok, 0.5, HD).is_ok());
    // Fully outside collapses to nothing.
    assert!(region_from_drag(1.2, 1.3, 1.8, 1.9, HD).is_err());
    assert!(region_from_drag(f32::NAN, 0.0, 0.5, 0.5, HD).is_err());
    assert!(region_from_drag(0.0, 0.0, 0.5, 0.5, ContentSize::new(0, 0)).is_err());
}

#[test]
fn normalized_region_maps_to_source_pixels() {
    let r = RegionRect::new(0.25, 0.5, 0.5, 0.25).unwrap();
    let p = region_pixels(r, HD).expect("pixels");
    assert_eq!((p.x, p.y, p.width, p.height), (480, 540, 960, 270));
    assert!(region_pixels(r, ContentSize::new(0, 10)).is_none());
}

#[test]
fn at_most_eight_regions() {
    assert_eq!(MAX_REGIONS, 8);
    let mut list = Vec::new();
    for i in 0..MAX_REGIONS {
        let r = region_from_drag(0.0, 0.0, 0.1 + i as f32 * 0.01, 0.2, HD).unwrap();
        try_add(&mut list, r).expect("fits");
    }
    let r = region_from_drag(0.0, 0.0, 0.3, 0.3, HD).unwrap();
    assert_eq!(try_add(&mut list, r), Err(RegionRejected::TooMany));
    assert_eq!(list.len(), MAX_REGIONS);
}

#[test]
fn initial_card_size_keeps_aspect_and_stays_within_bounds() {
    let min = together_overlay::MIN_CARD_SIZE as u32;
    // Small region is raised to the minimum, aspect kept.
    let (w, h) = initial_card_size((32, 32));
    assert!(w >= min && h >= min);
    assert_eq!(w, h);
    // Wide region is capped at 640 px, aspect kept (within rounding).
    let (w, h) = initial_card_size((1600, 900));
    assert_eq!(w, MAX_CARD_WIDTH);
    assert_eq!(MAX_CARD_WIDTH, 640);
    assert!((w as f32 / h as f32 - 1600.0 / 900.0).abs() < 0.02);
    // Mid-size region is used as is.
    assert_eq!(initial_card_size((320, 180)), (320, 180));
    // Extreme aspect never goes below the minimum on either side.
    let (w, h) = initial_card_size((2000, 20));
    assert!(w >= min && h >= min && w <= MAX_CARD_WIDTH.max(min));
}
