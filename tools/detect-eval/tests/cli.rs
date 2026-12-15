use std::{fs, process::Command};
#[test]
fn cli_scores_and_rejects_bad_data() {
    let dir = std::env::temp_dir().join(format!(
        "detect-eval-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("a.json"),r#"{"layout":"grid-1","tiles":[{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"video":false}],"ambiguous":true}"#).unwrap();
    fs::write(dir.join("b.json"), r#"{"layout":"ui-only","tiles":[]}"#).unwrap();
    let p = dir.join("pred.txt");
    fs::write(&p,r#"{"a":[{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"confidence":0.5},{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"confidence":0.9}],"b":[]}"#).unwrap();
    let run = |fmt: &str| {
        Command::new(env!("CARGO_BIN_EXE_detect-eval"))
            .args([
                "--fixtures",
                dir.to_str().unwrap(),
                "--predictions",
                p.to_str().unwrap(),
                "--format",
                fmt,
            ])
            .output()
            .unwrap()
    };
    fs::write(
        &p,
        r#"{"a":[{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"confidence":0.9}],"b":[]}"#,
    )
    .unwrap();
    let perfect: serde_json::Value = serde_json::from_slice(&run("json").stdout).unwrap();
    for threshold in ["0.5", "0.75"] {
        assert_eq!(
            perfect["layouts"]["grid-1"]["thresholds"][threshold]["precision"],
            1.0
        );
        assert_eq!(
            perfect["layouts"]["grid-1"]["thresholds"][threshold]["recall"],
            1.0
        );
    }
    fs::write(&p,r#"{"a":[{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"confidence":0.5},{"x":0.1,"y":0.1,"width":0.4,"height":0.4,"confidence":0.9}],"b":[]}"#).unwrap();
    let o = run("json");
    assert!(o.status.success());
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["layouts"]["grid-1"]["iou"], 1.0);
    assert_eq!(
        v["layouts"]["grid-1"]["thresholds"]["0.5"]["precision"],
        0.5
    );
    assert_eq!(v["ambiguous"]["low_confidence_rate"], 0.0);
    assert_eq!(v["ui_only"]["false_positive_rate"], 0.0);
    assert!(run("markdown").status.success());
    fs::write(&p, r#"{"a":[],"b":[]}"#).unwrap();
    let o = run("json");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["layouts"]["grid-1"]["iou"], 0.0);
    assert_eq!(
        v["layouts"]["grid-1"]["thresholds"]["0.75"]["precision"],
        0.0
    );
    assert_eq!(v["ambiguous"]["abstained_frames"], 1);
    fs::write(&p,r#"{"a":[{"x":0.1,"y":0.1,"width":0.196,"height":0.4,"confidence":0.5}],"b":[{"x":0.1,"y":0.1,"width":0.2,"height":0.2,"confidence":0.9}]}"#).unwrap();
    let partial: serde_json::Value = serde_json::from_slice(&run("json").stdout).unwrap();
    assert_eq!(partial["layouts"]["grid-1"]["iou"], 0.0);
    assert_eq!(partial["ambiguous"]["low_confidence_rate"], 1.0);
    assert_eq!(partial["ui_only"]["false_positive_rate"], 1.0);
    let md = String::from_utf8(run("markdown").stdout).unwrap();
    for field in ["matched", "FP", "FN", "truth", "predictions", "rate"] {
        assert!(md.contains(field));
    }
    fs::write(&p, r#"{"a":[]}"#).unwrap();
    assert!(!run("json").status.success());
    fs::write(&p, r#"{"a":[],"a":[],"b":[]}"#).unwrap();
    assert!(!run("json").status.success());
    fs::write(&p, r#"{"unknown":[]}"#).unwrap();
    assert!(!run("json").status.success());
    fs::remove_dir_all(dir).unwrap();
}
