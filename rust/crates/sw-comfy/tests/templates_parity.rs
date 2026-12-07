//! The template code must do what `spritewaffle/comfy/templates.py` does, on the real templates.
//! Golden file: `rust/parity/make_comfy_golden.py`.

use std::path::{Path, PathBuf};

use serde_json::Value;
use sw_comfy::templates;

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/templates.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn folder() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../templates")
}

#[test]
fn frame_counts_snap_to_the_h3_grid_as_in_python() {
    let golden = golden();
    let cases = golden["snap"].as_object().unwrap();
    assert!(cases.len() > 80);
    for (n, want) in cases {
        assert_eq!(templates::snap_h3_frames(n.parse().unwrap()), want.as_i64().unwrap(), "{n} frames");
    }
}

#[test]
fn every_template_loads_and_lists_the_same_nodes() {
    let golden = golden();
    let slots = golden["slots"].as_object().unwrap();
    assert!(slots.len() >= 10);
    for (slot, want) in slots {
        let (workflow, mapping) = templates::load(slot, &folder()).unwrap();
        assert_eq!(Value::from(templates::class_types(&workflow)), want["class_types"], "{slot}");
        assert!(workflow.get(want["output_node"].as_str().unwrap()).is_some(), "{slot}");
        assert!(templates::validate(&workflow, &mapping).is_empty());
    }
}

#[test]
fn values_are_placed_or_refused_as_in_python() {
    let golden = golden();
    let (mut placed, mut refused) = (0, 0);
    for case in golden["injects"].as_array().unwrap() {
        let slot = case["slot"].as_str().unwrap();
        let (workflow, mapping) = templates::load(slot, &folder()).unwrap();
        let got = templates::inject(&workflow, &mapping, case["values"].as_object().unwrap());
        match (got, case.get("ok"), case.get("error")) {
            (Ok(wf), Some(want), _) => {
                assert_eq!(&wf, want, "{slot} {}", case["values"]);
                assert_eq!(workflow, templates::load(slot, &folder()).unwrap().0, "the template itself is not changed");
                placed += 1;
            }
            (Err(why), _, Some(want)) => {
                assert_eq!(why, want.as_str().unwrap(), "{slot} {}", case["values"]);
                refused += 1;
            }
            (got, _, _) => panic!("{slot} {}: Rust gave {got:?}, Python gave {}", case["values"], case),
        }
    }
    assert!(placed >= 8 && refused >= 3, "{placed} placed, {refused} refused");
}

#[test]
fn a_map_that_does_not_fit_its_workflow_is_named_as_in_python() {
    let golden = golden();
    let (workflow, _) = templates::load("anchor_still", &folder()).unwrap();
    let cases = golden["broken"].as_array().unwrap();
    assert_eq!(cases.len(), 6);
    for case in cases {
        let errors = templates::validate(&workflow, &case["map"]);
        assert!(!errors.is_empty(), "{}", case["name"]);
        assert_eq!(Value::from(errors), case["errors"], "{}", case["name"]);
    }
    assert!(templates::load("nope", &folder()).unwrap_err().starts_with("cannot read "));
}
