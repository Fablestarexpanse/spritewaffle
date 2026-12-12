//! The Python job page is the reference. `rust/parity/make_view_golden.py` writes `golden/view.json`;
//! this test rebuilds the made-up job and profiles on disk and refuses any difference.

use serde_json::{json, Value};
use sw_job::{view, Job};

#[test]
fn matches_python() {
    let golden: Value = serde_json::from_str(include_str!("golden/view.json")).unwrap();
    let tmp = std::env::temp_dir().join(format!("sw-view-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let (base, profiles) = (tmp.join("jobs"), tmp.join("profiles"));
    let root = base.join("hero").join("v1");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&profiles).unwrap();
    std::fs::write(root.join("job.json"), golden["meta"].to_string()).unwrap();
    for (rel, content) in golden["files"].as_object().unwrap() {
        let path = rel.split('/').fold(root.clone(), |p, part| p.join(part));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content.as_str().unwrap()).unwrap();
    }
    for (name, body) in golden["profiles"].as_object().unwrap() {
        std::fs::write(profiles.join(format!("{name}.json")), body.to_string()).unwrap();
    }

    let job = Job::open(&root).unwrap();
    let got = view::job_view(&job, &profiles);
    // the same reduction the generator applies to the Python page
    let reduced = json!({
        "anchor": !got["anchor"].is_null(),
        "facings": got["facings"].as_array().unwrap().iter()
            .map(|f| json!({"facing": f["facing"], "has": !f["picture"].is_null(), "mirrored": f["mirrored"], "drift": f["drift"]})).collect::<Vec<_>>(),
        "clips": got["clips"].as_array().unwrap().iter().map(|c| json!({
            "facing": c["facing"], "action": c["action"], "status": c["status"], "has_clip": c["has_clip"],
            "sets": {"12f": {"has_frames": c["sets"]["12f"]["has_frames"], "frames": c["sets"]["12f"]["frames"]},
                     "24f": {"has_frames": c["sets"]["24f"]["has_frames"]}},
        })).collect::<Vec<_>>(),
    });
    assert_eq!(reduced["anchor"], golden["view"]["anchor"]);
    assert_eq!(reduced["facings"], golden["view"]["facings"]);
    let (ours, theirs) = (reduced["clips"].as_array().unwrap(), golden["view"]["clips"].as_array().unwrap());
    assert_eq!(ours.len(), theirs.len(), "clip count");
    for (a, b) in ours.iter().zip(theirs) {
        assert_eq!(a, b, "clip {} {}", b["facing"], b["action"]);
    }

    let cases = golden["fps"].as_array().unwrap();
    for case in cases {
        let got = view::fps(&profiles, case["profile"].as_str(), case["action"].as_str().unwrap());
        let label = format!("fps of {} under {}", case["action"], case["profile"]);
        match case["fps"].as_i64() {
            Some(want) => assert_eq!(got, Ok(want), "{label}"),
            None => assert_eq!(got.unwrap_err(), case["error"].as_str().unwrap().replace("$PROFILES", &profiles.display().to_string()), "{label}"),
        }
    }

    // pictures: only a .png inside one job is given out
    assert!(view::picture_file(&base, "hero", "v1", "02_facings/S.png").is_ok());
    for (c, j, rel) in [("hero", "v1", "../v1/02_facings/S.png"), ("hero", "v1", "02_facings/../../../x.png"), ("hero", "v1", "job.json"),
                        ("hero", "v1", "02_facings\\S.png"), ("hero", "v1", "C:/x.png"), ("hero", "v1", "/02_facings/S.png"),
                        ("hero", "v1", "02_facings//S.png"), ("..", "v1", "02_facings/S.png"), ("_library", "v1", "a.png"),
                        ("hero", "v1", "02_facings/missing.png"), ("hero", "v1", "03_actions/S/idle/raw.mp4")] {
        assert_eq!(view::picture_file(&base, c, j, rel), Err(format!("no picture {c}/{j}/{rel}")));
    }

    std::fs::remove_dir_all(&tmp).unwrap();
    assert!(theirs.len() >= 7 && cases.len() >= 48, "the golden file is shorter than expected");
    println!("{} clips, 8 facings, {} fps cases: all match Python", theirs.len(), cases.len());
}
