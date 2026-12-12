//! The qa stage on made-up jobs against Python's `stages.qa` on the same jobs (golden written by
//! rust/parity/make_qa_golden.py): each set's report.json to the byte, the stage entry, or the error.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{json, Value};
use sw_gen::{profile::Profile, qa};
use sw_job::Job;

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            copy_tree(&p, &to.join(p.file_name().unwrap()));
        } else {
            std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap();
        }
    }
}

fn texts(root: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
    for e in std::fs::read_dir(root).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            texts(&p, base, out);
        } else {
            let rel = p.strip_prefix(base).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            out.insert(rel, std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n")); // as Python's read_text
        }
    }
}

#[test]
fn qa_writes_what_python_writes() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/qa");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("qa.json")).unwrap()).unwrap();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-qa-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        copy_tree(&golden_dir.join(name), &tmp);
        let root = std::fs::read_dir(tmp.join("hero")).unwrap().next().unwrap().unwrap().path();
        let job = Job::open(&root).unwrap();
        let args = json!({"facing": "E", "action": case["action"]}).as_object().unwrap().clone();
        let got = qa::qa(&job, &Profile::default(), &args);
        match case.get("error") {
            Some(error) => assert_eq!(got.unwrap_err().message, error.as_str().unwrap(), "{name}"),
            None => assert_eq!(got.unwrap_or_else(|e| panic!("{name}: {}", e.message)), case["returned"], "{name}: returned"),
        }
        let qa_dir = root.join("05_qa");
        match &case["files"] {
            Value::Null => assert!(!qa_dir.exists(), "{name}: nothing written"),
            files => {
                let mut got = BTreeMap::new();
                texts(&qa_dir, &qa_dir, &mut got);
                let want: BTreeMap<String, String> = files.as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string())).collect();
                assert_eq!(got.keys().collect::<Vec<_>>(), want.keys().collect::<Vec<_>>(), "{name}: files");
                for (k, v) in &want {
                    assert_eq!(&got[k], v, "{name}: {k}");
                }
            }
        }
        if let Some(stage) = case.get("stage") {
            let meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
            let mut entry = meta["stages"][format!("qa:E/{}", case["action"].as_str().unwrap())].clone();
            entry.as_object_mut().unwrap().remove("time");
            assert_eq!(&entry, stage, "{name}: the stage entry");
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
