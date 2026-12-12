//! manifest.json on made-up jobs against Python's `manifest.write` on the same jobs (golden written by
//! rust/parity/make_manifest_golden.py): the manifest to the byte and every footpoints.json cache it leaves.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;
use sw_gen::manifest;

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

fn footpoints(dir: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            footpoints(&p, base, out);
        } else if p.file_name().unwrap() == "footpoints.json" {
            let rel = p.strip_prefix(base).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            out.insert(rel, std::fs::read_to_string(&p).unwrap().replace("\r\n", "\n"));
        }
    }
}

#[test]
fn manifest_is_what_python_writes() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/manifest");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("manifest.json")).unwrap()).unwrap();
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-manifest-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        copy_tree(&golden_dir.join(name), &tmp);
        let root = std::fs::read_dir(tmp.join("assets/hero")).unwrap().next().unwrap().unwrap().path();
        let written = manifest::refresh(&root, &golden_dir.join("profiles"));
        match case.get("manifest") {
            Some(want) => {
                assert!(written.is_some(), "{name}: written ({:?})", std::fs::read_to_string(root.join("job.json")).ok());
                let got = std::fs::read_to_string(root.join("manifest.json")).unwrap();
                let want = want.as_str().unwrap().replace("\r\n", "\n");
                if got != want {
                    let line = got.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(0);
                    panic!("{name}: manifest differs at line {}:\n rust   {:?}\n python {:?}", line + 1, got.lines().nth(line), want.lines().nth(line));
                }
            }
            None => assert!(written.is_none(), "{name}: Python failed ({})", case["error"]),
        }
        let mut got = BTreeMap::new();
        footpoints(&root, &root, &mut got);
        let want: BTreeMap<String, String> = case["footpoints"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_str().unwrap().replace("\r\n", "\n"))).collect();
        assert_eq!(got, want, "{name}: footpoints.json caches");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
