use super::*;

const WA: Rect = Rect::new(0, 0, 1920, 1080);

fn mon(id: u32, rect: Rect, dpi: f32, primary: bool) -> Monitor {
    Monitor {
        id,
        rect,
        dpi_scale: dpi,
        primary,
    }
}

fn card(id: u64, w: i32, h: i32) -> CardRect {
    CardRect {
        id: CardId(id),
        rect: Rect::new(0, 0, w, h),
        monitor: 1,
        visible: true,
        own: id == 1,
    }
}

fn two() -> Vec<CardRect> {
    vec![card(1, 640, 360), card(2, 640, 360)]
}

fn rects(v: &[CardRect]) -> Vec<Rect> {
    v.iter().map(|c| c.rect).collect()
}

fn aspect_ok(a: Rect, b: Rect) {
    let (x, y) = (a.w as f32 / a.h as f32, b.w as f32 / b.h as f32);
    assert!((x - y).abs() / x < 0.03, "{a:?} vs {b:?}");
}

#[test]
fn vertical_matches_spec() {
    let out = apply_preset(Preset::Vertical, &two(), &[mon(1, WA, 1.0, true)]);
    assert_eq!(
        rects(&out),
        vec![
            Rect::new(1584, 16, 320, 180),
            Rect::new(1584, 204, 320, 180)
        ]
    );
}

#[test]
fn horizontal_matches_spec() {
    let out = apply_preset(Preset::Horizontal, &two(), &[mon(1, WA, 1.0, true)]);
    assert_eq!(
        rects(&out),
        vec![Rect::new(16, 16, 320, 180), Rect::new(344, 16, 320, 180)]
    );
}

#[test]
fn compact_matches_spec() {
    let out = apply_preset(Preset::Compact, &two(), &[mon(1, WA, 1.0, true)]);
    assert_eq!(
        rects(&out),
        vec![Rect::new(1720, 8, 192, 108), Rect::new(1720, 120, 192, 108)]
    );
}

#[test]
fn compact_wraps_into_next_column() {
    let cards: Vec<_> = (1..=12).map(|i| card(i, 160, 90)).collect();
    let out = apply_preset(Preset::Compact, &cards, &[mon(1, WA, 1.0, true)]);
    assert!(out.iter().all(|c| WA.contains(&c.rect)));
    assert!(out.iter().any(|c| c.rect.x < 1720));
}

#[test]
fn only_other_shows_one_centered() {
    let out = apply_preset(Preset::OnlyOther, &two(), &[mon(1, WA, 1.0, true)]);
    assert!(!out[0].visible);
    assert!(out[1].visible);
    assert_eq!(out[1].rect, Rect::new(800, 450, 320, 180));
}

#[test]
fn free_keeps_rects_and_hidden_untouched() {
    let mut cards = two();
    cards[0].rect = Rect::new(100, 100, 400, 225);
    cards[1].visible = false;
    cards[1].rect = Rect::new(5000, 5000, 10, 10);
    let out = apply_preset(Preset::Free, &cards, &[mon(1, WA, 1.0, true)]);
    assert_eq!(out[0].rect, Rect::new(100, 100, 400, 225));
    assert_eq!(out[1].rect, Rect::new(5000, 5000, 10, 10));
}

#[test]
fn dpi_150_scales_everything() {
    let out = apply_preset(Preset::Vertical, &two(), &[mon(1, WA, 1.5, true)]);
    // margin 24, width 480, height 270, gap 12
    assert_eq!(
        rects(&out),
        vec![
            Rect::new(1416, 24, 480, 270),
            Rect::new(1416, 306, 480, 270)
        ]
    );
    assert_eq!(snap_threshold(1.0), 12);
    assert_eq!(snap_threshold(1.5), 18);
}

#[test]
fn preset_on_negative_secondary_primary_uses_primary_only() {
    let left = Rect::new(-1920, 0, 1920, 1080);
    let out = apply_preset(
        Preset::Horizontal,
        &two(),
        &[mon(2, left, 1.0, false), mon(1, WA, 1.0, true)],
    );
    assert!(out.iter().all(|c| WA.contains(&c.rect) && c.monitor == 1));
}

#[test]
fn tiny_work_area_still_fits_and_keeps_aspect() {
    let tiny = Rect::new(0, 0, 100, 60);
    let cards = vec![card(1, 640, 360), card(2, 640, 360), card(3, 640, 360)];
    for p in [
        Preset::Vertical,
        Preset::Horizontal,
        Preset::Compact,
        Preset::OnlyOther,
        Preset::Free,
    ] {
        let out = apply_preset(p, &cards, &[mon(1, tiny, 1.0, true)]);
        for c in out.iter().filter(|c| c.visible) {
            assert!(tiny.contains(&c.rect), "{p:?} {:?}", c.rect);
            assert!(c.rect.w >= 1 && c.rect.h >= 1);
        }
    }
}

#[test]
fn many_cards_shrink_uniformly_within_area() {
    let cards: Vec<_> = (1..=10).map(|i| card(i, 640, 360)).collect();
    let out = apply_preset(Preset::Vertical, &cards, &[mon(1, WA, 1.0, true)]);
    for c in &out {
        assert!(WA.contains(&c.rect));
        aspect_ok(c.rect, Rect::new(0, 0, 16, 9));
    }
    assert!(out[0].rect.w < 320);
}

#[test]
fn no_monitors_returns_input() {
    let cards = two();
    assert_eq!(apply_preset(Preset::Vertical, &cards, &[]), cards);
    assert_eq!(restore(&cards, &[]), cards);
}

// --- snap ---

#[test]
fn snaps_to_work_area_edges_within_threshold() {
    let r = snap(Rect::new(10, 8, 300, 200), &[], WA, 12);
    assert_eq!((r.x, r.y), (0, 0));
    let r = snap(
        Rect::new(1920 - 300 - 11, 1080 - 200 - 12, 300, 200),
        &[],
        WA,
        12,
    );
    assert_eq!((r.right(), r.bottom()), (1920, 1080));
}

#[test]
fn does_not_snap_beyond_threshold() {
    let input = Rect::new(13, 13, 300, 200);
    assert_eq!(snap(input, &[], WA, 12), input);
}

#[test]
fn snaps_to_neighbour_edges() {
    let other = Rect::new(500, 400, 300, 200);
    // left edge 10 px right of neighbour's right edge, aligned top 5 px off
    let r = snap(Rect::new(810, 405, 200, 100), &[other], WA, 12);
    assert_eq!((r.x, r.y), (800, 400));
    // right edge near neighbour's left edge
    let r = snap(Rect::new(295, 410, 200, 100), &[other], WA, 12);
    assert_eq!(r.right(), 500);
}

#[test]
fn far_neighbour_does_not_attract() {
    let other = Rect::new(500, 900, 300, 100);
    let input = Rect::new(505, 100, 100, 100);
    assert_eq!(snap(input, &[other], WA, 12), input);
}

#[test]
fn snap_threshold_scales_with_dpi() {
    let input = Rect::new(15, 100, 100, 100);
    assert_eq!(snap(input, &[], WA, snap_threshold(1.0)).x, 15);
    assert_eq!(snap(input, &[], WA, snap_threshold(1.5)).x, 0);
}

#[test]
fn snap_on_negative_monitor() {
    let left = Rect::new(-1920, 0, 1920, 1080);
    let r = snap(Rect::new(-1915, 5, 100, 100), &[], left, 12);
    assert_eq!((r.x, r.y), (-1920, 0));
}

// --- restore ---

#[test]
fn missing_monitor_moves_to_primary_fully_visible() {
    let saved = CardRect {
        rect: Rect::new(-1700, 300, 320, 180),
        monitor: 2,
        ..card(1, 320, 180)
    };
    let out = restore(&[saved], &[mon(1, WA, 1.0, true)]);
    assert_eq!(out[0].monitor, 1);
    assert!(WA.contains(&out[0].rect));
    assert_eq!((out[0].rect.w, out[0].rect.h), (320, 180));
}

#[test]
fn present_monitor_keeps_inside_card() {
    let left = Rect::new(-1920, 0, 1920, 1080);
    let saved = CardRect {
        rect: Rect::new(-1500, 100, 320, 180),
        monitor: 2,
        ..card(1, 320, 180)
    };
    let out = restore(&[saved], &[mon(1, WA, 1.0, true), mon(2, left, 1.0, false)]);
    assert_eq!(out[0], saved);
}

#[test]
fn partially_offscreen_card_is_clamped() {
    let saved = CardRect {
        rect: Rect::new(1800, -50, 320, 180),
        monitor: 1,
        ..card(1, 320, 180)
    };
    let out = restore(&[saved], &[mon(1, WA, 1.0, true)]);
    assert_eq!(out[0].rect, Rect::new(1600, 0, 320, 180));
}

#[test]
fn oversized_card_shrinks_keeping_aspect() {
    let small = Rect::new(0, 0, 200, 100);
    let saved = CardRect {
        rect: Rect::new(50, 50, 640, 360),
        monitor: 1,
        ..card(1, 640, 360)
    };
    let out = restore(&[saved], &[mon(1, small, 1.0, true)]);
    assert!(small.contains(&out[0].rect));
    aspect_ok(out[0].rect, saved.rect);
}

#[test]
fn no_primary_flag_uses_first_monitor() {
    let saved = CardRect {
        monitor: 9,
        rect: Rect::new(5000, 5000, 320, 180),
        ..card(1, 320, 180)
    };
    let out = restore(&[saved], &[mon(3, WA, 1.0, false)]);
    assert_eq!(out[0].monitor, 3);
    assert!(WA.contains(&out[0].rect));
}

#[test]
fn restore_150_dpi_monitor_clamps_in_physical_pixels() {
    let wa = Rect::new(0, 0, 2560, 1440);
    let saved = CardRect {
        rect: Rect::new(2400, 1300, 480, 270),
        monitor: 1,
        ..card(1, 480, 270)
    };
    let out = restore(&[saved], &[mon(1, wa, 1.5, true)]);
    assert_eq!(out[0].rect, Rect::new(2080, 1170, 480, 270));
}

/// All visible cards lie inside `area` and no two overlap.
fn assert_clean(out: &[CardRect], area: Rect, what: &str) {
    let vis: Vec<_> = out.iter().filter(|c| c.visible).collect();
    for c in &vis {
        assert!(area.contains(&c.rect), "{what}: outside {:?}", c.rect);
        assert!(c.rect.w >= 1 && c.rect.h >= 1, "{what}: empty");
    }
    for (i, a) in vis.iter().enumerate() {
        for b in &vis[i + 1..] {
            let (p, q) = (a.rect, b.rect);
            let overlap =
                p.x < q.right() && q.x < p.right() && p.y < q.bottom() && q.y < p.bottom();
            assert!(!overlap, "{what}: {p:?} overlaps {q:?}");
        }
    }
}

#[test]
fn presets_never_overlap_or_leave_the_work_area() {
    for dpi in [1.0, 1.5] {
        for n in [1u64, 2, 4, 10, 30] {
            let cards: Vec<_> = (1..=n).map(|i| card(i, 640, 360)).collect();
            for p in [
                Preset::Vertical,
                Preset::Horizontal,
                Preset::Compact,
                Preset::OnlyOther,
            ] {
                let out = apply_preset(p, &cards, &[mon(1, WA, dpi, true)]);
                assert_eq!(out.len(), cards.len());
                assert_clean(&out, WA, &format!("{p:?} n={n} dpi={dpi}"));
            }
        }
    }
}

#[test]
fn mixed_aspects_do_not_overlap() {
    let cards = vec![
        card(1, 640, 360),
        card(2, 400, 400),
        card(3, 300, 500),
        card(4, 800, 300),
        card(5, 640, 360),
        card(6, 400, 400),
    ];
    for dpi in [1.0, 1.5] {
        for p in [Preset::Vertical, Preset::Horizontal, Preset::Compact] {
            let out = apply_preset(p, &cards, &[mon(1, WA, dpi, true)]);
            assert_clean(&out, WA, &format!("{p:?} dpi={dpi}"));
        }
    }
}

#[test]
fn ten_vertical_cards_fit_one_column_with_gaps() {
    let cards: Vec<_> = (1..=10).map(|i| card(i, 640, 360)).collect();
    let out = apply_preset(Preset::Vertical, &cards, &[mon(1, WA, 1.0, true)]);
    assert!(out.iter().all(|c| c.rect.x == out[0].rect.x));
    assert!(out[9].rect.bottom() <= 1080 - 16);
    assert!(out[0].rect.w >= 96);
}

#[test]
fn thirty_vertical_cards_wrap_instead_of_collapsing() {
    let cards: Vec<_> = (1..=30).map(|i| card(i, 640, 360)).collect();
    let out = apply_preset(Preset::Vertical, &cards, &[mon(1, WA, 1.0, true)]);
    assert!(out.iter().all(|c| c.rect.w >= 96));
    assert!(out.iter().any(|c| c.rect.x < out[0].rect.x));
}

#[test]
fn free_keeps_card_on_its_own_monitor() {
    let left = Rect::new(-1920, 0, 1920, 1080);
    let mut c = card(1, 320, 180);
    c.monitor = 2;
    c.rect = Rect::new(-1500, 100, 320, 180);
    let mut gone = card(2, 320, 180);
    gone.monitor = 7;
    gone.rect = Rect::new(-5000, 100, 320, 180);
    let out = apply_preset(
        Preset::Free,
        &[c, gone],
        &[mon(1, WA, 1.0, true), mon(2, left, 1.0, false)],
    );
    assert_eq!((out[0].monitor, out[0].rect), (2, c.rect));
    assert_eq!(out[1].monitor, 1);
    assert!(WA.contains(&out[1].rect));
}

#[test]
fn rect_edges_saturate() {
    let r = Rect::new(i32::MAX, i32::MAX, 10, 10);
    assert_eq!((r.right(), r.bottom()), (i32::MAX, i32::MAX));
}

#[test]
fn huge_card_counts_on_small_work_areas_fit_without_overlap() {
    for area in [Rect::new(0, 0, 800, 600), Rect::new(0, 0, 320, 240)] {
        for n in [30u64, 100] {
            let cards: Vec<_> = (1..=n).map(|i| card(i, 640, 360)).collect();
            for dpi in [1.0, 1.5] {
                for p in [
                    Preset::Vertical,
                    Preset::Horizontal,
                    Preset::Compact,
                    Preset::OnlyOther,
                ] {
                    let out = apply_preset(p, &cards, &[mon(1, area, dpi, true)]);
                    assert_clean(&out, area, &format!("{p:?} n={n} dpi={dpi} {area:?}"));
                }
            }
        }
    }
}

#[test]
fn degenerate_source_rects_do_not_panic() {
    let mut cards = two();
    cards[0].rect = Rect::new(0, 0, 0, 0);
    cards[1].rect = Rect::new(0, 0, 5, 0);
    cards.push(CardRect {
        rect: Rect::new(0, 0, -3, 7),
        ..card(3, 1, 1)
    });
    for p in [
        Preset::Vertical,
        Preset::Horizontal,
        Preset::Compact,
        Preset::OnlyOther,
        Preset::Free,
    ] {
        let out = apply_preset(p, &cards, &[mon(1, WA, 1.0, true)]);
        assert_eq!(out.len(), 3);
        if p != Preset::Free {
            assert_clean(&out, WA, &format!("{p:?}"));
        }
    }
}
