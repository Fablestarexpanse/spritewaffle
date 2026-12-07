//! The Python code is the reference. `rust/parity/make_job_golden.py` writes `golden/jobs.json`;
//! this test rebuilds each made-up job on disk and refuses any difference in the next step or the list row.

use std::path::Path;

use serde_json::Value;
use sw_job::{guide, Job};

#[test]
fn matches_python() {
    let golden: Value = serde_json::from_str(include_str!("golden/jobs.json")).unwrap();
    let cases = golden["cases"].as_array().unwrap();
    let base = std::env::temp_dir().join(format!("sw-job-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let root = base.join(case["meta"]["character"].as_str().unwrap()).join(case["meta"]["job_id"].as_str().unwrap());
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("job.json"), case["meta"].to_string()).unwrap();
        for file in case["files"].as_array().unwrap() {
            let path = root.join(file.as_str().unwrap());
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
        let tasks: Vec<Value> = case["tasks"].as_array().unwrap().iter().map(|t| {
            let mut t = t.clone();
            let job = t["job"].as_str().unwrap().replace("$JOB", &root.display().to_string()).replace("$BASE", &base.display().to_string());
            t["job"] = Value::String(job);
            t
        }).collect();
        let job = Job::open(&root).unwrap();
        assert_eq!(guide::next_step(&job, &tasks), case["next_step"], "next step of: {name}");
        assert_eq!(job.row(), case["row"], "list row of: {name}");
    }

    // the list: every made-up job, no store, no folder without a job.json; a broken job is listed with its error
    std::fs::create_dir_all(base.join("_library").join("x")).unwrap();
    std::fs::write(base.join("_library").join("x").join("job.json"), "{}").unwrap();
    std::fs::create_dir_all(base.join("hero").join("no_job_file")).unwrap();
    std::fs::create_dir_all(base.join("hero").join("zz_broken")).unwrap();
    std::fs::write(base.join("hero").join("zz_broken").join("job.json"), "not json").unwrap();
    let listed = sw_job::list(&base);
    assert_eq!(listed.len(), cases.len() + 1);
    let broken: Vec<_> = listed.iter().filter(|(_, _, job)| job.is_err()).collect();
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].1, "zz_broken");
    assert!(broken[0].2.as_ref().err().unwrap().starts_with("job.json cannot be read"));
    assert!(Job::open(Path::new(&base).join("hero").join("no_job_file")).is_err());

    std::fs::remove_dir_all(&base).unwrap();
    assert!(cases.len() >= 23, "the golden file is shorter than expected");
    println!("{} jobs: next step and list row all match Python", cases.len());
}
