//! R-05 hold-out acceptance: mean IoU over Grid-1..4 tiles of seeds 20..29, t=3..29.

mod support;

use support::*;
use together_detect::Detector;

#[derive(Default, Clone, Copy)]
struct Stats {
    tiles: usize,
    tp: usize,
    fp: usize,
    fn_: usize,
    iou_sum: f64,
    samples: usize,
    manual: usize,
    first_ok_sum: u32,
    first_ok_n: u32,
}

struct Run {
    warm: Stats,
    cold_iou_sum: f64,
    cold_tiles: usize,
}

fn run_scene(scene: Scene, seeds: std::ops::Range<u32>) -> Run {
    let mut warm = Stats::default();
    let (mut cold_sum, mut cold_tiles) = (0.0, 0usize);
    for seed in seeds {
        let gt = truth(scene, seed);
        let mut det = Detector::new();
        let mut first_ok: Option<u32> = None;
        for t in 0..30u32 {
            let frame = render(scene, seed, t).to_frame();
            let out = det.push(frame.frame(), ts(t));
            let preds: Vec<Rect> = proposals(&out).iter().map(|r| region_rect(r)).collect();
            let (tp, sum) = match_tiles(&gt, &preds);
            cold_sum += sum;
            cold_tiles += gt.len();
            if tp == gt.len() && preds.len() == gt.len() && first_ok.is_none() {
                first_ok = Some(t);
            }
            if t >= 3 {
                warm.tiles += gt.len();
                warm.tp += tp;
                warm.fp += preds.len() - tp;
                warm.fn_ += gt.len() - tp;
                warm.iou_sum += sum;
                warm.samples += 1;
                warm.manual += usize::from(out.manual_required);
            }
        }
        if let Some(t) = first_ok {
            warm.first_ok_sum += t;
            warm.first_ok_n += 1;
        }
    }
    Run {
        warm,
        cold_iou_sum: cold_sum,
        cold_tiles,
    }
}

fn report(name: &str, r: &Run) {
    let s = &r.warm;
    eprintln!(
        "{name}: tiles={} TP={} FP={} FN={} meanIoU={:.4} manual_share={:.3} first_correct_t={:.2} (series {}/{}) cold_start_meanIoU={:.4}",
        s.tiles,
        s.tp,
        s.fp,
        s.fn_,
        s.iou_sum / s.tiles as f64,
        s.manual as f64 / s.samples as f64,
        if s.first_ok_n > 0 { f64::from(s.first_ok_sum) / f64::from(s.first_ok_n) } else { f64::NAN },
        s.first_ok_n,
        10,
        r.cold_iou_sum / r.cold_tiles as f64,
    );
}

#[test]
fn holdout_grids_reach_mean_iou_085() {
    let (mut tiles, mut sum, mut fp) = (0usize, 0.0f64, 0usize);
    let (mut cold_tiles, mut cold_sum) = (0usize, 0.0f64);
    for (name, scene) in [
        ("Grid-1", Scene::Grid1),
        ("Grid-2", Scene::Grid2),
        ("Grid-3", Scene::Grid3),
        ("Grid-4", Scene::Grid4),
    ] {
        let r = run_scene(scene, 20..30);
        report(name, &r);
        tiles += r.warm.tiles;
        fp += r.warm.fp;
        sum += r.warm.iou_sum;
        cold_tiles += r.cold_tiles;
        cold_sum += r.cold_iou_sum;
    }
    assert_eq!(tiles, 10 * 27 * (1 + 2 + 3 + 4));
    let mean = sum / tiles as f64;
    eprintln!("ALL grids t=3..29: tiles={tiles} meanIoU={mean:.4}");
    eprintln!(
        "ALL grids cold start t=0..29: tiles={cold_tiles} meanIoU={:.4}",
        cold_sum / cold_tiles as f64
    );

    // Spotlight is reported only.
    let sp = run_scene(Scene::Spotlight, 20..30);
    report("Spotlight (not asserted)", &sp);

    assert!(mean >= 0.85, "mean IoU {mean:.4} < 0.85");
    assert_eq!(fp, 0, "false-positive proposals over the hold-out grids");
}
