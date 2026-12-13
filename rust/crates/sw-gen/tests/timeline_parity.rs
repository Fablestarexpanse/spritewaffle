//! The timeline editor and frame repair on made-up jobs against Python's `core/timeline.py` and
//! `core/frame_repair.py` running the same steps (golden written by rust/parity/make_timeline_golden.py,
//! which explains the translation of picture digests, fingerprints and tag IDs both sides apply).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::Digest;
use sw_gen::{frame_repair, pixel, timeline, timeline_edit};
use sw_pixel::Rgba;

const BASE_FPS: i64 = 12;
const STALE_FP: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

fn label(img: &Rgba) -> String {
    let mut h = sha2::Sha256::new();
    h.update(format!("{}x{}", img.w, img.h).as_bytes());
    h.update(&img.px);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()[..16].to_string()
}

fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&m[k]))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

struct Runner {
    root: PathBuf,
    dir: PathBuf,
    edits: PathBuf,
    profiles: PathBuf,
    tags: Vec<(String, String)>,
    seen: Vec<(String, String)>,
    last: Option<String>,
}

impl Runner {
    fn state(&self) -> Option<Value> {
        std::fs::read_to_string(self.edits.join("timeline.json")).ok().map(|t| serde_json::from_str(&t).unwrap())
    }

    fn pngs(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.map(|e| e.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "png")).collect()).unwrap_or_default();
        files.sort();
        files
    }

    fn remember(&mut self, digest: String, picture: &Path) {
        let l = format!("png:{}", label(&pixel::read_png(picture).unwrap()));
        match self.seen.iter_mut().find(|(k, _)| *k == digest) {
            Some(slot) => slot.1 = l,
            None => self.seen.push((digest, l)),
        }
    }

    fn table(&mut self) -> Vec<(String, String)> {
        for f in Self::pngs(&self.edits.join("replacements")) {
            self.remember(f.file_stem().unwrap().to_string_lossy().into_owned(), &f);
        }
        for f in Self::pngs(&self.dir.join("frames")) {
            let digest: String = sha2::Sha256::digest(std::fs::read(&f).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
            self.remember(digest, &f);
        }
        let mut t = self.seen.clone();
        let look = |t: &Vec<(String, String)>, k: &str| t.iter().find(|(a, _)| a == k).map(|(_, b)| b.clone());
        for frame in timeline::read_clip(&self.root, &self.dir).map(|c| c.items).unwrap_or_default() {
            let Ok(art) = timeline_edit::frame_artwork(&self.root, &self.dir, &frame.id) else { continue };
            let stem = frame.image.file_stem().unwrap().to_string_lossy().into_owned();
            let shown = if frame.replaced() { look(&t, &stem).unwrap_or(stem) } else { art.source_digest[..12].to_string() };
            t.push((art.fingerprint, format!("art:{}:{shown}", &art.source_digest[..12])));
        }
        for item in self.state().and_then(|s| s.get("tags").and_then(Value::as_array).cloned()).unwrap_or_default() {
            let id = item["id"].as_str().unwrap().to_string();
            if !self.tags.iter().any(|(k, _)| *k == id) {
                let n = self.tags.len() + 1;
                self.tags.push((id, format!("tag:{n}")));
            }
        }
        t.extend(self.tags.iter().cloned());
        t.push((self.root.display().to_string(), "<JOB>".into()));
        t.push((self.root.display().to_string().replace('\\', "/"), "<JOB>".into()));
        t
    }

    fn tr(v: &Value, t: &[(String, String)]) -> Value {
        match v {
            Value::String(s) => {
                let mut keys: Vec<&(String, String)> = t.iter().collect();
                keys.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
                let mut s = s.clone();
                for (k, l) in keys {
                    s = s.replace(k.as_str(), l);
                }
                json!(s)
            }
            Value::Array(a) => Value::Array(a.iter().map(|x| Self::tr(x, t)).collect()),
            Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), Self::tr(x, t))).collect()),
            other => other.clone(),
        }
    }

    fn target(&self, v: &Value) -> Value {
        match v.get("tag") {
            Some(n) => self.tags.iter().find(|(_, l)| *l == format!("tag:{n}")).map(|(k, _)| json!(k)).unwrap_or(Value::Null),
            None => v.clone(),
        }
    }

    fn summary(draft: &frame_repair::Draft, t: &[(String, String)]) -> Value {
        let mut receipt = draft.receipt.clone();
        receipt["candidate"] = json!("CANDIDATE");
        let mut view = draft.view();
        view.shift_remove("fingerprint");
        json!({"view": Self::tr(&Value::Object(view), t), "receipt": Self::tr(&json!(sw_job::pyjson::dumps(&sorted(&receipt), None)), t),
               "candidate": label(&draft.result), "changed": draft.changed_pixels()})
    }

    fn set_path(data: &mut Value, keys: &[Value], value: Value) {
        if keys.is_empty() {
            *data = value;
            return;
        }
        let at = match &keys[0] {
            Value::String(k) => &mut data[k.as_str()],
            n => &mut data[n.as_u64().unwrap() as usize],
        };
        Self::set_path(at, &keys[1..], value);
    }

    fn act(&mut self, s: &Value, pngs: &Path, t: &[(String, String)]) -> Result<Value, String> {
        let (root, d, profiles) = (self.root.clone(), self.dir.clone(), self.profiles.clone());
        let frame = s["frame"].as_str().unwrap_or("");
        let stale = s["stale"].as_bool().unwrap_or(false);
        let fp_or_stale = |fp: String| if stale { STALE_FP.to_string() } else { fp };
        Ok(match s["op"].as_str().unwrap() {
            "update" => {
                let png = s.get("png").map(|n| std::fs::read(pngs.join(format!("{}.png", n.as_str().unwrap()))).unwrap());
                let value = s.get("value").cloned().unwrap_or(Value::Null);
                json!({"selected": timeline_edit::update(&root, &d, &self.target(&s["target"]), s["operation"].as_str().unwrap(), &value, png.as_deref(), &profiles)?})
            }
            "paint" => {
                let fp = if stale { STALE_FP.to_string() } else { timeline_edit::frame_artwork(&root, &d, frame)?.fingerprint };
                json!({"selected": timeline_edit::update(&root, &d, &json!(frame), "paint", &json!({"fingerprint": fp, "pixels": s["pixels"]}), None, &profiles)?})
            }
            op @ ("reprocess" | "apply_reprocess") => {
                let despill = s.get("despill").cloned().unwrap_or(json!("profile"));
                let draft = frame_repair::prepare(&root, &d, frame, &despill, &profiles)?;
                if op == "reprocess" {
                    Self::summary(&draft, t)
                } else {
                    let mut body = json!({"fingerprint": fp_or_stale(draft.fingerprint.clone())});
                    if let Some(v) = s.get("despill") {
                        body["despill"] = v.clone();
                    }
                    json!({"selected": timeline_edit::update(&root, &d, &json!(frame), "reprocess", &body, None, &profiles)?})
                }
            }
            op @ ("reposition" | "apply_reposition") => {
                let a = &s["args"];
                let or = |k: &str, v: Value| a.get(k).cloned().unwrap_or(v);
                let draft = frame_repair::prepare_reposition(&root, &d, frame, &or("dx", json!(0)), &or("dy", json!(0)), &or("reference", Value::Null), &or("axes", json!("vertical")))?;
                if op == "reposition" {
                    Self::summary(&draft, t)
                } else {
                    let mut body = json!({"fingerprint": fp_or_stale(draft.fingerprint.clone())});
                    for (k, v) in a.as_object().unwrap() {
                        body[k] = v.clone();
                    }
                    json!({"selected": timeline_edit::update(&root, &d, &json!(frame), "reposition", &body, None, &profiles)?})
                }
            }
            "describe" => json!({"view": timeline_edit::describe(&root, &d, BASE_FPS)?}),
            "pixels" => {
                let p = timeline_edit::describe_pixels(&root, &d, frame)?;
                json!({"width": p.image.w, "height": p.image.h, "palette": p.palette, "fingerprint": p.fingerprint,
                       "image": label(&p.image), "source": p.source.as_ref().map(label)})
            }
            "patch" => {
                let p = root.join(s["path"].as_str().unwrap());
                let mut data: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
                Self::set_path(&mut data, s["keys"].as_array().unwrap(), s["value"].clone());
                std::fs::write(&p, sw_job::pyjson::dumps(&data, Some(2))).unwrap();
                json!({})
            }
            "backup" => {
                let p = root.join(s["path"].as_str().unwrap());
                std::fs::copy(&p, format!("{}.bak", p.display())).unwrap();
                json!({})
            }
            "restore" => {
                let p = root.join(s["path"].as_str().unwrap());
                std::fs::rename(format!("{}.bak", p.display()), &p).unwrap();
                json!({})
            }
            "delete" => {
                std::fs::remove_file(root.join(s["path"].as_str().unwrap())).unwrap();
                json!({})
            }
            "copy" => {
                std::fs::copy(root.join(s["from"].as_str().unwrap()), root.join(s["path"].as_str().unwrap())).unwrap();
                json!({})
            }
            "fill" => self.fill(s, &pngs.parent().unwrap().join("clips")),
            "profile" => {
                std::fs::write(self.profiles.join(format!("{}.json", s["name"].as_str().unwrap())), serde_json::to_string_pretty(&s["data"]).unwrap()).unwrap();
                json!({})
            }
            "delete_insertion" => {
                let digest = self.state().unwrap()["insertions"][s["id"].as_str().unwrap()].as_str().unwrap().to_string();
                std::fs::remove_file(self.edits.join("replacements").join(format!("{digest}.png"))).unwrap();
                json!({})
            }
            other => panic!("unknown step {other}"),
        })
    }

    /// fill_between with a stand-in ComfyUI handing back a prepared clip, as the Python runner does.
    fn fill(&self, s: &Value, clips: &Path) -> Value {
        struct Fake(PathBuf);
        impl sw_gen::still::Render for Fake {
            fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path) -> Result<Value, String> {
                std::fs::create_dir_all(out).unwrap();
                std::fs::copy(&self.0, out.join(self.0.file_name().unwrap())).unwrap();
                Ok(json!({"slot": slot, "prompt_id": "fake-1", "values": values, "files": [out.join(self.0.file_name().unwrap()).display().to_string()]}))
            }
        }
        let clip = s["clip"].as_str().unwrap();
        let mut fake = Fake(clips.join(if clip == "none" { "still.png".to_string() } else { format!("{clip}.mp4") }));
        let provenance = |root: &Path| serde_json::from_str::<Value>(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap()["provenance"].as_array().cloned().unwrap_or_default();
        let before = provenance(&self.root).len();
        let job = sw_job::Job::open(&self.root).unwrap();
        let set = self.dir.file_name().unwrap().to_str().unwrap();
        let mut out = match frame_repair::fill_between(&job, &self.profiles, &mut fake, "E", "walk", set, s["frame"].as_str().unwrap(), s["seed"].as_u64()) {
            Ok(v) => v,
            Err(f) => json!({"error": f.message, "retry": f.retry}),
        };
        out["provenance"] = Value::Array(provenance(&self.root)[before..].to_vec());
        let bridges = self.root.join("03_actions/E/walk/bridges");
        let mut listed = Map::new();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&bridges).map(|d| d.map(|e| e.unwrap().path()).filter(|p| p.is_file()).collect()).unwrap_or_default();
        files.sort();
        for f in files {
            let name = f.file_name().unwrap().to_string_lossy().into_owned();
            let l = if f.extension().is_some_and(|e| e == "png") { label(&pixel::read_png(&f).unwrap()) } else { "clip".into() };
            listed.insert(name, json!(l));
        }
        out["bridges"] = Value::Object(listed);
        let mut raw = serde_json::to_string(&out).unwrap();
        let root = self.root.display().to_string();
        for k in [root.replace('\\', "\\\\"), root] {
            let escaped = serde_json::to_string(&k).unwrap();
            raw = raw.replace(&escaped[1..escaped.len() - 1], "<JOB>");
        }
        serde_json::from_str(&raw.replace("\\\\", "/")).unwrap()
    }

    fn run(&mut self, s: &Value, pngs: &Path) -> Value {
        let mut t = self.table();
        let out = self.act(s, pngs, &t).unwrap_or_else(|e| json!({"error": e}));
        t.extend(self.table());
        let state = self.state().map(|st| sw_job::pyjson::dumps(&Self::tr(&st, &t), Some(2)));
        let changed = if state != self.last { state.clone().map(Value::String).unwrap_or(Value::Null) } else { Value::Null };
        self.last = state;
        let pictures: BTreeSet<String> = Self::pngs(&self.edits.join("replacements")).iter()
            .map(|f| t.iter().find(|(k, _)| *k == f.file_stem().unwrap().to_string_lossy()).unwrap().1.clone()).collect();
        json!({"out": Self::tr(&out, &t), "state": changed, "pictures": pictures})
    }
}

#[test]
fn timeline_edits_and_frame_repair_do_what_python_does() {
    let golden_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/timeline");
    let golden: Value = serde_json::from_str(&std::fs::read_to_string(golden_dir.join("timeline.json")).unwrap()).unwrap();
    let mut failures = Vec::new();
    let mut checked = 0;
    for case in golden.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let tmp = std::env::temp_dir().join(format!("sw-timeline-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        copy_tree(&golden_dir.join("cases").join(name), &tmp.join("jobs"));
        let root = tmp.join("jobs").join("hero").join(name);
        let profiles = tmp.join("profiles");
        std::fs::create_dir_all(&profiles).unwrap();
        let dir = timeline_edit::directory(&root, "E", "walk", case["set"].as_str().unwrap()).unwrap();
        let edits = root.join("edits/animations/E/walk").join(case["set"].as_str().unwrap());
        let mut runner = Runner { root, dir, edits, profiles, tags: Vec::new(), seen: Vec::new(), last: None };
        for (i, (step, want)) in case["steps"].as_array().unwrap().iter().zip(case["results"].as_array().unwrap()).enumerate() {
            let got = runner.run(step, &golden_dir.join("pngs"));
            checked += 1;
            for part in ["out", "state", "pictures"] {
                if got[part] != want[part] {
                    failures.push(format!("{name} step {i} {step}: {part}\n  rust:   {}\n  python: {}", got[part], want[part]));
                }
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
    assert!(checked > 290, "only {checked} steps");
    assert!(failures.is_empty(), "{} of {checked} steps differ:\n{}", failures.len(), failures.iter().take(12).cloned().collect::<Vec<_>>().join("\n"));
}

/// Map::shift_remove is used above; keep the import honest.
#[allow(dead_code)]
fn _uses(_: Map<String, Value>) {}
