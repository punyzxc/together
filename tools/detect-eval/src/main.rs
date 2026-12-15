use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, env, fs};
#[derive(Clone, Deserialize)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(default)]
    confidence: Option<f64>,
}
struct Predictions(BTreeMap<String, Vec<Rect>>);
impl<'de> Deserialize<'de> for Predictions {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = Predictions;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("unique frame keys")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut m: M,
            ) -> Result<Self::Value, M::Error> {
                let mut result = BTreeMap::new();
                while let Some((key, value)) = m.next_entry::<String, Vec<Rect>>()? {
                    if result.insert(key, value).is_some() {
                        return Err(serde::de::Error::custom("duplicate frame"));
                    }
                }
                Ok(Predictions(result))
            }
        }
        d.deserialize_map(Visitor)
    }
}
#[derive(Deserialize)]
struct Truth {
    layout: String,
    tiles: Vec<Rect>,
    #[serde(default)]
    ambiguous: bool,
}
#[derive(Default)]
struct Stats {
    truth: usize,
    pred: usize,
    frames: usize,
    sum: [f64; 2],
    matches: [usize; 2],
}
fn valid(r: &Rect, pred: bool) -> bool {
    [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
        && r.x >= 0.0
        && r.y >= 0.0
        && r.width > 0.0
        && r.height > 0.0
        && r.x + r.width > r.x
        && r.y + r.height > r.y
        && r.width * r.height > 0.0
        && r.x + r.width <= 1.000000001
        && r.y + r.height <= 1.000000001
        && (!pred
            || r.confidence
                .is_some_and(|c| c.is_finite() && (0.0..=1.0).contains(&c)))
}
fn iou(a: &Rect, b: &Rect) -> f64 {
    if a.x == b.x && a.y == b.y && a.width == b.width && a.height == b.height {
        return 1.0;
    }
    let w = ((a.x + a.width).min(b.x + b.width) - a.x.max(b.x)).max(0.0);
    let h = ((a.y + a.height).min(b.y + b.height) - a.y.max(b.y)).max(0.0);
    let i = w * h;
    (i / (a.width * a.height + b.width * b.height - i)).clamp(0.0, 1.0)
}
fn matching(t: &[Rect], p: &[Rect], threshold: f64) -> (usize, f64) {
    // Each mask records the maximum IoU sum for exactly those matched truths.
    let mut dp = vec![None; 1 << t.len()];
    dp[0] = Some(0.0_f64);
    for b in p {
        let mut next = dp.clone();
        for (mask, v) in dp.iter().enumerate() {
            if let Some(sum) = v {
                for (i, a) in t.iter().enumerate() {
                    let x = iou(a, b);
                    if mask & (1 << i) == 0 && x + 8.0 * f64::EPSILON >= threshold && x > 0.0 {
                        let m = mask | 1 << i;
                        let n = sum + x;
                        if next[m].is_none_or(|old| n > old) {
                            next[m] = Some(n)
                        }
                    }
                }
            }
        }
        dp = next;
    }
    dp.iter()
        .enumerate()
        .filter_map(|(m, v)| v.map(|s| (m.count_ones() as usize, s)))
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)))
        .unwrap_or((0, 0.0))
}
fn run() -> Result<(), ()> {
    let mut args = env::args().skip(1);
    let (mut fixtures, mut predictions, mut format) = (None, None, None);
    while let Some(k) = args.next() {
        let v = args.next().ok_or(())?;
        match k.as_str() {
            "--fixtures" if fixtures.is_none() => fixtures = Some(v),
            "--predictions" if predictions.is_none() => predictions = Some(v),
            "--format" if format.is_none() => format = Some(v),
            _ => return Err(()),
        }
    }
    let dir = fixtures.ok_or(())?;
    let fmt = format.ok_or(())?;
    if fmt != "json" && fmt != "markdown" {
        return Err(());
    }
    let Predictions(mut preds) =
        serde_json::from_slice(&fs::read(predictions.ok_or(())?).map_err(|_| ())?)
            .map_err(|_| ())?;
    let mut stats: BTreeMap<String, Stats> = BTreeMap::new();
    let (mut ui, mut uifp, mut amb, mut low, mut abstain) = (0, 0, 0, 0, 0);
    let mut count = 0;
    for entry in fs::read_dir(dir).map_err(|_| ())? {
        let path = entry.map_err(|_| ())?.path();
        if path.extension().is_none_or(|x| x != "json") {
            continue;
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).ok_or(())?;
        let truth: Truth =
            serde_json::from_slice(&fs::read(&path).map_err(|_| ())?).map_err(|_| ())?;
        if truth.layout.is_empty()
            || !truth
                .layout
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            || truth.tiles.len() > 4
            || !truth.tiles.iter().all(|x| valid(x, false))
        {
            return Err(());
        }
        let p = preds.remove(stem).ok_or(())?;
        if p.len() > 32 || !p.iter().all(|x| valid(x, true)) {
            return Err(());
        }
        count += 1;
        if truth.tiles.is_empty() {
            ui += 1;
            if !p.is_empty() {
                uifp += 1
            }
        }
        if truth.ambiguous {
            amb += 1;
            if p.is_empty() {
                abstain += 1;
            } else if p.iter().all(|x| x.confidence.unwrap_or(1.0) < 0.75) {
                low += 1
            }
        }
        let s = stats.entry(truth.layout).or_default();
        s.frames += 1;
        s.truth += truth.tiles.len();
        s.pred += p.len();
        for (i, v) in [0.5, 0.75].iter().enumerate() {
            let (matches, sum) = matching(&truth.tiles, &p, *v);
            s.matches[i] += matches;
            s.sum[i] += sum;
        }
    }
    if count == 0 || !preds.is_empty() {
        return Err(());
    }
    let ratio = |a: usize, b: usize| {
        if b == 0 {
            None
        } else {
            Some(a as f64 / b as f64)
        }
    };
    let mut layouts = BTreeMap::new();
    for (name, s) in stats {
        let mut th = BTreeMap::new();
        for (i, k) in ["0.5", "0.75"].iter().enumerate() {
            let precision = if s.pred == 0 && s.truth > 0 {
                Some(0.0)
            } else {
                ratio(s.matches[i], s.pred)
            };
            th.insert(
                *k,
                json!({
                    "matched": s.matches[i],
                    "fp": s.pred - s.matches[i],
                    "fn": s.truth - s.matches[i],
                    "iou": if s.truth == 0 { None } else { Some(s.sum[i] / s.truth as f64) },
                    "precision": precision,
                    "recall": ratio(s.matches[i], s.truth)
                }),
            );
        }
        layouts.insert(
            name,
            json!({
                "frames": s.frames,
                "truth": s.truth,
                "predictions": s.pred,
                "iou": if s.truth == 0 { None } else { Some(s.sum[0] / s.truth as f64) },
                "thresholds": th
            }),
        );
    }
    let out = json!({
        "layouts": layouts,
        "ui_only": { "frames": ui, "false_positive_frames": uifp, "false_positive_rate": ratio(uifp, ui) },
        "ambiguous": { "frames": amb, "abstained_frames": abstain, "low_confidence_frames": low, "low_confidence_rate": ratio(low, amb) }
    });
    if fmt == "json" {
        println!("{}", serde_json::to_string_pretty(&out).map_err(|_| ())?)
    } else {
        println!("| layout | frames | IoU | precision@.5 | recall@.5 | precision@.75 | recall@.75 |\n|---|---:|---:|---:|---:|---:|---:|");
        for (n, v) in out["layouts"].as_object().ok_or(())? {
            let f = |x: &Value| x.as_f64().map_or("undefined".into(), |n| format!("{n:.4}"));
            println!(
                "| {n} | {} | {} | {} | {} | {} | {} |",
                v["frames"],
                f(&v["iou"]),
                f(&v["thresholds"]["0.5"]["precision"]),
                f(&v["thresholds"]["0.5"]["recall"]),
                f(&v["thresholds"]["0.75"]["precision"]),
                f(&v["thresholds"]["0.75"]["recall"])
            );
        }
        println!("\nUI-only frames {ui}, false positives {uifp}, rate {}; ambiguous frames {amb}, low confidence {low}, rate {}, abstained {abstain}.", f_rate(uifp,ui), f_rate(low,amb));
        for (n, v) in out["layouts"].as_object().ok_or(())? {
            for k in ["0.5", "0.75"] {
                println!(
                    "{n} @{k}: matched {}, FP {}, FN {}, truth {}, predictions {}, IoU {}",
                    v["thresholds"][k]["matched"],
                    v["thresholds"][k]["fp"],
                    v["thresholds"][k]["fn"],
                    v["truth"],
                    v["predictions"],
                    v["thresholds"][k]["iou"]
                );
            }
        }
    }
    Ok(())
}
fn f_rate(a: usize, b: usize) -> String {
    if b == 0 {
        "undefined".into()
    } else {
        format!("{:.4}", a as f64 / b as f64)
    }
}
fn main() {
    if run().is_err() {
        eprintln!("detect-eval: invalid input or unavailable file");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn r(x: f64, width: f64) -> Rect {
        Rect {
            x,
            y: 0.0,
            width,
            height: 1.0,
            confidence: None,
        }
    }
    #[test]
    fn decimal_iou_is_bounded() {
        let a = r(0.123456789, 0.234567891);
        assert_eq!(iou(&a, &a), 1.0);
        assert!(!valid(
            &r(0.0, f64::MIN_POSITIVE * f64::MIN_POSITIVE),
            false
        ));
        assert_eq!(matching(&[r(0.0, 1.0)], &[r(0.0, 0.499999)], 0.5).0, 0);
    }
    #[test]
    fn assignment_maximizes_count_then_iou() {
        let t = [r(0.0, 0.5), r(0.25, 0.5)];
        let p = [r(0.1, 0.5), r(0.0, 0.3)];
        let (n, sum) = matching(&t, &p, 0.5);
        assert_eq!(n, 2);
        assert!((sum / 2.0 - 37.0 / 65.0).abs() < 1e-9);
        assert_eq!(matching(&t, &p, 0.75).0, 0);
        assert_eq!(matching(&[r(0.0, 0.5)], &[r(0.0, 0.375)], 0.75).0, 1);
    }
}
