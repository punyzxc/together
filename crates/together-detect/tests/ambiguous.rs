//! R-05 variant series: ambiguous interfaces, layout changes, resizes, degenerate sizes, gaps.

mod support;

use support::*;
use together_detect::{Detection, Detector, FrameRef, RegionState};

const SEEDS: std::ops::Range<u32> = 0..30;

fn push(det: &mut Detector, c: &Canvas, t: u32) -> Detection {
    let f = c.to_frame();
    det.push(f.frame(), ts(t))
}

fn propose_rects(d: &Detection) -> Vec<Rect> {
    proposals(d).iter().map(|r| region_rect(r)).collect()
}

fn has_rect(rects: &[Rect], want: Rect) -> bool {
    rects.iter().any(|r| iou(*r, want) >= 0.9)
}

#[test]
fn side_panel_with_list_rows_is_never_proposed() {
    for seed in SEEDS {
        let (tile, panel) = panel_truth(seed);
        let mut det = Detector::new();
        for t in 0..30 {
            let out = push(&mut det, &side_panel(seed, t), t);
            let props = propose_rects(&out);
            assert!(
                props.iter().all(|r| iou(*r, panel) < 0.5),
                "seed {seed} t {t}: panel proposed {props:?}"
            );
            if t >= 3 {
                let hint = out
                    .regions
                    .iter()
                    .find(|r| iou(region_rect(r), panel) >= 0.85);
                let hint =
                    hint.unwrap_or_else(|| panic!("seed {seed} t {t}: panel candidate missing"));
                assert_eq!(hint.state, RegionState::Manual);
                assert_eq!(
                    props.len(),
                    1,
                    "seed {seed} t {t}: expected only the first tile, got {props:?}"
                );
                assert!(
                    has_rect(&props, tile),
                    "seed {seed} t {t}: first tile missing {props:?}"
                );
            }
        }
    }
}

#[test]
fn static_dark_buttons_are_not_tiles() {
    for seed in SEEDS {
        let mut det = Detector::new();
        for t in 0..30 {
            let out = push(&mut det, &static_buttons(seed), t);
            assert!(proposals(&out).is_empty(), "seed {seed} t {t}");
            assert!(out.manual_required);
        }
    }
}

#[test]
fn static_camera_circle_is_present_but_manual() {
    for seed in SEEDS {
        let [moving, still] = [truth(Scene::Grid2, seed)[0], truth(Scene::Grid2, seed)[1]];
        let mut det = Detector::new();
        for t in 0..30 {
            let out = push(&mut det, &static_camera(seed, t), t);
            if t < 3 {
                continue;
            }
            let props = propose_rects(&out);
            assert!(
                has_rect(&props, moving),
                "seed {seed} t {t}: moving tile not proposed"
            );
            assert!(
                !props.iter().any(|r| iou(*r, still) >= 0.5),
                "seed {seed} t {t}: static camera proposed"
            );
            let hint = out
                .regions
                .iter()
                .find(|r| iou(region_rect(r), still) >= 0.9);
            let hint =
                hint.unwrap_or_else(|| panic!("seed {seed} t {t}: static camera region missing"));
            assert_eq!(hint.state, RegionState::Manual);
            assert_eq!(hint.features.m, 0.0);
        }
    }
}

#[test]
fn identical_static_series_never_propose() {
    for seed in SEEDS {
        let tile = truth(Scene::Grid1, seed)[0];
        // Camera off and interface panel are bit-identical, so one detector run each must agree.
        let (mut cam_off, mut panel) = (Detector::new(), Detector::new());
        for t in 0..30 {
            let a = push(&mut cam_off, &static_tile(seed), t);
            let b = push(&mut panel, &static_tile(seed), t);
            assert_eq!(
                a, b,
                "seed {seed} t {t}: identical input must give identical output"
            );
            assert!(
                proposals(&a).is_empty(),
                "seed {seed} t {t}: static series proposed"
            );
            assert!(a.manual_required);
            if t >= 3 {
                assert_eq!(a.regions.len(), 1, "seed {seed} t {t}");
                assert_eq!(a.regions[0].state, RegionState::Manual);
                assert!(iou(region_rect(&a.regions[0]), tile) >= 0.9);
                assert!(a.regions[0].score < 0.75);
            }
        }
    }
}

#[test]
fn tiny_indicators_are_never_proposed() {
    for seed in SEEDS {
        let mut det = Detector::new();
        for t in 0..30 {
            let out = push(&mut det, &indicators(seed, t), t);
            assert!(proposals(&out).is_empty(), "seed {seed} t {t}");
            if t >= 3 {
                // Perfect borders and neighbours, but a single changing pixel.
                for r in &out.regions {
                    assert_eq!(r.state, RegionState::Manual);
                }
                assert!(indicator_rects(seed)
                    .iter()
                    .all(|want| out
                        .regions
                        .iter()
                        .any(|r| iou(region_rect(r), *want) >= 0.9)));
            }
        }
    }
}

#[test]
fn grid_switch_drops_old_coordinates_and_proposes_new_ones() {
    for seed in SEEDS {
        let old = truth(Scene::Grid2, seed);
        let new = truth(Scene::Grid4, seed);
        let mut det = Detector::new();
        let mut stale = 0;
        for t in 0..30 {
            let (canvas, scene) = switch_scene(seed, t);
            let out = push(&mut det, &canvas, t);
            let props = propose_rects(&out);
            if t < 15 {
                if t >= 3 {
                    assert!(
                        old.iter().all(|o| has_rect(&props, *o)),
                        "seed {seed} t {t}: old grid not proposed"
                    );
                }
                assert_eq!(scene, Scene::Grid2);
                continue;
            }
            stale += props
                .iter()
                .filter(|p| !new.iter().any(|n| iou(**p, *n) >= 0.9))
                .count();
            if t >= 18 {
                assert!(
                    new.iter().all(|n| has_rect(&props, *n)),
                    "seed {seed} t {t}: new grid not proposed"
                );
            }
        }
        assert_eq!(stale, 0, "seed {seed}: stale proposals after the switch");
    }
}

#[test]
fn resize_resets_history_and_keeps_normalized_rect() {
    for seed in SEEDS {
        let tile = truth(Scene::Grid1, seed)[0];
        let mut det = Detector::new();
        let mut before = None;
        let mut gen_before = 0;
        for t in 0..30 {
            let base = render(Scene::Grid1, seed, t);
            let out = if t < 15 {
                push(&mut det, &base, t)
            } else {
                push(&mut det, &base.upscale2(), t)
            };
            if t < 15 {
                assert_eq!(out.generation, 0);
            }
            if t == 14 {
                gen_before = out.generation;
                let p = proposals(&out);
                assert_eq!(p.len(), 1);
                before = Some(p[0].rect);
            }
            if t == 15 {
                assert_eq!(
                    out.generation,
                    gen_before + 1,
                    "seed {seed}: generation must increment on resize"
                );
            }
            if (15..18).contains(&t) {
                assert!(
                    proposals(&out).is_empty(),
                    "seed {seed} t {t}: history must restart"
                );
            }
            if t >= 18 {
                assert_eq!(out.generation, gen_before + 1);
                let p = proposals(&out);
                assert_eq!(p.len(), 1, "seed {seed} t {t}");
                assert_eq!(
                    p[0].rect,
                    before.unwrap(),
                    "normalized rect must stay the same"
                );
                let small = p[0].rect.to_pixels(320, 180).unwrap();
                let big = p[0].rect.to_pixels(640, 360).unwrap();
                assert_eq!(
                    (
                        small.left as i32,
                        small.top as i32,
                        small.right as i32,
                        small.bottom as i32
                    ),
                    tile
                );
                assert_eq!(
                    (big.left, big.top, big.right, big.bottom),
                    (
                        small.left * 2,
                        small.top * 2,
                        small.right * 2,
                        small.bottom * 2
                    )
                );
            }
        }
    }
}

#[test]
fn degenerate_sizes_do_not_panic_and_history_restarts() {
    for seed in SEEDS {
        let mut det = Detector::new();
        let mut t = 0u32;
        let run = |det: &mut Detector, n: u32, t: &mut u32| -> Vec<Detection> {
            (0..n)
                .map(|k| {
                    let out = push(det, &render(Scene::Grid2, seed, k), *t);
                    *t += 1;
                    out
                })
                .collect()
        };
        let first = run(&mut det, 10, &mut t);
        assert!(!proposals(&first[9]).is_empty());
        let gen_before = det.generation();

        let tiny: Vec<(u32, u32, usize, Vec<u8>)> = vec![
            (0, 0, 0, vec![]),
            (311, 1, 311 * 4, vec![0; 311 * 4]),
            (1, 1, 4, vec![0; 4]),
        ];
        for (w, h, stride, data) in &tiny {
            let out = det.push(
                FrameRef {
                    width: *w,
                    height: *h,
                    stride: *stride,
                    bgra: data,
                },
                ts(t),
            );
            t += 1;
            assert!(out.regions.is_empty() && out.manual_required, "{w}x{h}");
        }
        // A buffer too short for its claimed size must not panic either.
        let short = det.push(
            FrameRef {
                width: 320,
                height: 180,
                stride: 1280,
                bgra: &[0u8; 100],
            },
            ts(t),
        );
        t += 1;
        assert!(short.regions.is_empty());

        let again = run(&mut det, 10, &mut t);
        assert!(
            det.generation() > gen_before,
            "size changes bump the generation"
        );
        for (k, out) in again.iter().enumerate() {
            if k < 3 {
                assert!(
                    proposals(out).is_empty(),
                    "seed {seed} sample {k} after recovery"
                );
            }
        }
        assert!(
            !proposals(&again[3]).is_empty(),
            "seed {seed}: history refilled after 4 samples"
        );
    }
}

#[test]
fn moving_tile_loses_stability_then_recovers() {
    for seed in SEEDS {
        let mut det = Detector::new();
        for t in 0..16 {
            let (canvas, rect) = moving_tile(seed, t);
            let out = push(&mut det, &canvas, t);
            if (3..=8).contains(&t) {
                assert!(
                    proposals(&out).is_empty(),
                    "seed {seed} t {t}: moving tile proposed"
                );
                let r = out
                    .regions
                    .iter()
                    .find(|r| iou(region_rect(r), rect) >= 0.99);
                let r = r.unwrap_or_else(|| panic!("seed {seed} t {t}: tile region missing"));
                assert!(
                    (r.features.s - 142.0 / 178.0).abs() < 0.002,
                    "seed {seed} t {t}: S={}",
                    r.features.s
                );
            }
            if t == 11 {
                let p = proposals(&out);
                assert_eq!(p.len(), 1, "seed {seed}");
                assert!(
                    (p[0].features.s - 1.0).abs() < 1e-6,
                    "seed {seed}: S={}",
                    p[0].features.s
                );
                assert!(has_rect(&propose_rects(&out), rect));
            }
        }
    }
}

#[test]
fn gap_of_300ms_clears_history() {
    for seed in SEEDS {
        let tile = truth(Scene::Grid1, seed)[0];
        let mut det = Detector::new();
        let gen = det.generation();
        for t in (0..30).filter(|t| *t != 10 && *t != 11) {
            let out = push(&mut det, &render(Scene::Grid1, seed, t), t);
            assert_eq!(out.generation, gen, "a gap must not change the generation");
            let p = propose_rects(&out);
            match t {
                3..=9 | 15..=29 => {
                    assert!(has_rect(&p, tile), "seed {seed} t {t}: expected proposal")
                }
                _ => assert!(p.is_empty(), "seed {seed} t {t}: unexpected proposal"),
            }
        }
    }
}

#[test]
fn gap_threshold_is_exactly_250ms() {
    let seed = 22;
    let run = |step: u64| -> bool {
        let mut det = Detector::new();
        let mut last = Detection {
            generation: 0,
            regions: vec![],
            manual_required: true,
        };
        for t in 0..4u32 {
            let f = render(Scene::Grid1, seed, t).to_frame();
            last = det.push(f.frame(), 5_000 + u64::from(t) * step);
        }
        !proposals(&last).is_empty()
    };
    assert!(run(250), "250 ms keeps the history");
    assert!(!run(251), "251 ms clears it");
    assert!(run(100));
}

#[test]
fn reset_starts_a_new_generation_without_history() {
    let seed = 21;
    let mut det = Detector::new();
    for t in 0..6 {
        push(&mut det, &render(Scene::Grid1, seed, t), t);
    }
    assert!(!proposals(&push(&mut det, &render(Scene::Grid1, seed, 6), 6)).is_empty());
    det.reset();
    assert_eq!(det.generation(), 1);
    let out = push(&mut det, &render(Scene::Grid1, seed, 7), 7);
    assert_eq!(out.generation, 1);
    assert!(proposals(&out).is_empty());
}

#[test]
fn empty_ui_gives_no_regions() {
    for seed in SEEDS {
        let mut det = Detector::new();
        for t in 0..30 {
            let out = push(&mut det, &render(Scene::Empty, seed, t), t);
            assert!(out.regions.is_empty() && out.manual_required);
        }
    }
}

/// Every proposal must be the whole tile; the whole tile must be present.
fn assert_only_whole_tile(out: &Detection, tile: Rect, ctx: &str) {
    for r in proposals(out) {
        assert!(
            iou(region_rect(r), tile) >= 0.85,
            "{ctx}: partial region proposed {:?}",
            region_rect(r)
        );
    }
    assert!(
        out.regions
            .iter()
            .any(|r| iou(region_rect(r), tile) >= 0.85),
        "{ctx}: whole tile missing from {:?}",
        out.regions
            .iter()
            .map(|r| (region_rect(r), r.state))
            .collect::<Vec<_>>()
    );
}

#[test]
fn full_height_divider_inside_a_tile_keeps_the_whole_tile() {
    for kind in [Divider::Line, Divider::Step] {
        for seed in SEEDS {
            let tile = truth(Scene::Grid1, seed)[0];
            let mut det = Detector::new();
            for t in 0..30 {
                let out = push(&mut det, &divided_tile(seed, t, kind), t);
                if t >= 3 {
                    assert_only_whole_tile(&out, tile, &format!("{kind:?} seed {seed} t {t}"));
                }
            }
        }
    }
}

#[test]
fn inner_bordered_boxes_do_not_replace_the_outer_tile() {
    for seed in SEEDS {
        let tile = truth(Scene::Grid1, seed)[0];
        let mut det = Detector::new();
        for t in 0..30 {
            let out = push(&mut det, &nested_boxes(seed, t), t);
            if t >= 3 {
                assert_only_whole_tile(&out, tile, &format!("seed {seed} t {t}"));
            }
        }
    }
}

#[test]
fn pillarboxed_video_keeps_the_whole_tile() {
    for seed in SEEDS {
        let mut det = Detector::new();
        for t in 0..30 {
            let (canvas, tile) = pillarbox(seed, t);
            let out = push(&mut det, &canvas, t);
            if t >= 3 {
                assert_only_whole_tile(&out, tile, &format!("seed {seed} t {t}"));
            }
        }
    }
}

#[test]
fn repeated_timestamp_does_not_change_history() {
    let seed = 22;
    let mut det = Detector::new();
    let mut last = None;
    for t in 0..3 {
        last = Some(push(&mut det, &render(Scene::Grid1, seed, t), t));
    }
    // Same timestamp again, different pixels: ignored, last detection returned.
    let dup = push(&mut det, &render(Scene::Grid1, seed, 9), 2);
    assert_eq!(Some(dup), last);
    // The fourth distinct sample is still only the fourth sample of history.
    assert!(!proposals(&push(&mut det, &render(Scene::Grid1, seed, 3), 3)).is_empty());
}
