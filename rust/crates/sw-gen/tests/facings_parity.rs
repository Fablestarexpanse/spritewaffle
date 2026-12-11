//! The facings stage must do what Python's does: the same prompt words, the same measures, the same
//! pictures, report and job.json. Golden: `rust/parity/make_facings_golden.py` (made-up jobs and
//! made-up "generated" pictures; no ComfyUI).

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sw_gen::facings;
use sw_gen::measure::{self, Rgba};
use sw_gen::profile::{resolve, Profile};
use sw_gen::prompt;
use sw_gen::still::{read_rgb, Render};
use sw_job::Job;

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn golden() -> Value {
    serde_json::from_str(&std::fs::read_to_string(golden_dir().join("facings.json")).unwrap()).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sw_facings_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn profiles(g: &Value, home: &Path) -> PathBuf {
    let dir = home.join("profiles");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, fields) in g["profiles"].as_object().unwrap() {
        std::fs::write(dir.join(format!("{name}.json")), fields.to_string()).unwrap();
    }
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() { copy_tree(&entry.path(), &target) } else { std::fs::copy(entry.path(), target).map(|_| ()).unwrap() }
    }
}

/// The job folder of a golden case as it was before the stage ran.
fn set_up(case: &Value, tmp: &Path) -> PathBuf {
    let name = case["name"].as_str().unwrap();
    let kept = golden_dir().join("facings").join(name);
    let root = tmp.join(name).join("made_up").join("j1");
    copy_tree(&kept.join("start"), &root);
    if kept.join("project.json").exists() {
        std::fs::copy(kept.join("project.json"), tmp.join(name).join("project.json")).unwrap();
    }
    root
}

/// In place of ComfyUI: hands back the golden's next picture and remembers what it was asked.
struct StandIn {
    root: PathBuf,
    pictures: PathBuf,
    calls: Vec<Value>,
}

fn inside(root: &Path, path: &str) -> String {
    Path::new(path).strip_prefix(root).unwrap_or_else(|_| panic!("{path} is inside the job")).to_string_lossy().replace('\\', "/")
}

impl Render for StandIn {
    fn run_template(&mut self, slot: &str, values: &Map<String, Value>, out: &Path) -> Result<Value, String> {
        let mut sent = values.clone();
        let refs: Vec<String> = values["ref_images"].as_array().unwrap().iter().map(|p| {
            assert!(Path::new(p.as_str().unwrap()).is_file(), "{p} is there to upload");
            inside(&self.root, p.as_str().unwrap())
        }).collect();
        sent.insert("ref_images".into(), json!(refs));
        self.calls.push(json!({"slot": slot, "values": sent}));
        std::fs::create_dir_all(out).unwrap();
        let file = out.join("ComfyUI_00001_.png");
        std::fs::copy(self.pictures.join(format!("gen_{}.png", self.calls.len())), &file).map_err(|e| format!("no picture {}: {e}", self.calls.len()))?;
        Ok(json!({"slot": slot, "prompt_id": format!("p-{}", self.calls.len()), "values": values, "files": [file.display().to_string()]}))
    }
}

/// Python prints a numpy number inside one warning as `np.float64(1.0)`; Rust prints the number.
fn plain_numbers(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("np.float64(") {
        let after = &rest[at + "np.float64(".len()..];
        let end = after.find(')').unwrap();
        out.push_str(&rest[..at]);
        out.push_str(&after[..end]);
        rest = &after[end + 1..];
    }
    out + rest
}

fn plain_warnings(list: &mut Value) {
    for w in list.as_array_mut().unwrap() {
        *w = json!(plain_numbers(w.as_str().unwrap()));
    }
}

/// What differs between two runs or between the two languages without meaning anything: the clock,
/// `\` or `/` in recorded paths, and where the job folder is.
fn comparable(mut meta: Value, root: &Path) -> Value {
    if let Some(stage) = meta["stages"].get_mut("facings") {
        stage["time"] = json!("TIME");
        plain_warnings(&mut stage["warnings"]);
    }
    plain_entries(&mut meta["provenance"], root);
    meta
}

/// Provenance entries (also as copied into the takes index) without `\` and without the job's folder.
fn plain_entries(list: &mut Value, root: &Path) {
    for p in list.as_array_mut().unwrap() {
        for key in ["output", "files"] {
            match p.get_mut(key) {
                Some(Value::String(s)) => *s = s.replace('\\', "/"),
                Some(Value::Array(list)) => list.iter_mut().for_each(|f| *f = json!(f.as_str().unwrap().replace('\\', "/"))),
                _ => {}
            }
        }
        if let Some(refs) = p.get_mut("values").and_then(|v| v.get_mut("ref_images")).and_then(Value::as_array_mut) {
            for r in refs {
                let text = r.as_str().unwrap();
                *r = json!(if Path::new(text).is_absolute() { inside(root, text) } else { text.to_string() });
            }
        }
    }
}

#[test]
fn prompts_are_pythons_words() {
    let g = golden();
    let cases = g["prompts"].as_array().unwrap();
    assert_eq!(cases.len(), 224);
    for c in cases {
        let refs: Vec<&str> = c["refs"].as_array().unwrap().iter().map(|r| r.as_str().unwrap()).collect();
        let got = prompt::facing(c["target"].as_str().unwrap(), &refs, c["first"].as_str().unwrap(), c["note"].as_str().unwrap(), c["raised"].as_bool().unwrap(), c["style"].as_str().unwrap()).unwrap();
        assert_eq!(got, c["prompt"].as_str().unwrap(), "{} {} raised={}", c["style"], c["target"], c["raised"]);
    }
}

#[test]
fn measures_are_pythons_numbers() {
    let g = golden();
    let m = &g["measures"];
    let pic = |name: &str| Rgba::keyed(&golden_dir().join("facings/pics").join(format!("{name}.png"))).unwrap();
    let close = |got: f64, want: &Value, what: &str| assert!((got - want.as_f64().unwrap()).abs() < 1e-12, "{what}: {got} is not {want}");
    let mut lopsided = 0;
    for (name, want) in m["asymmetry"].as_object().unwrap() {
        let (silhouette, colour, asymmetric) = measure::asymmetry(&pic(name));
        close(silhouette, &want["silhouette"], name);
        close(colour, &want["color"], name);
        assert_eq!(json!(asymmetric), want["asymmetric"], "{name}");
        lopsided += asymmetric as usize;
    }
    assert!(lopsided > 0 && lopsided < m["asymmetry"].as_object().unwrap().len(), "both answers are checked");
    let pairs = m["pairs"].as_array().unwrap();
    assert_eq!(pairs.len(), 19 * 19);
    let (mut copies, mut turns, mut drifted) = (0, 0, 0);
    for p in pairs {
        let (a, b) = (pic(p["a"].as_str().unwrap()), pic(p["b"].as_str().unwrap()));
        let (colour, height) = measure::drift(&a, &b);
        assert_eq!(json!({"color": colour, "height_ratio": height}), p["drift"], "drift {} -> {}", p["a"], p["b"]);
        let exact = measure::turned_from(&a, &b);
        assert!((exact - p["turned_exact"].as_f64().unwrap()).abs() < 1e-9, "turned {} from {}: {exact} is not {}", p["a"], p["b"], p["turned_exact"]);
        let turned = measure::round(exact, 1);
        assert_eq!(json!(turned), p["turned"], "turned {} from {}", p["a"], p["b"]);
        copies += (turned < measure::COPY_DIFF) as usize;
        turns += (turned >= measure::COPY_DIFF) as usize;
        drifted += (colour > 0.35 || (height - 1.0).abs() > 0.12) as usize;
    }
    assert!(copies > 11 && turns > 0 && drifted > 0, "copies {copies}, turns {turns}, drifted {drifted}");

    let empty = Rgba { w: 8, h: 8, px: vec![0; 8 * 8 * 4] };
    let front = pic("front");
    let as_json = |d: (f64, f64)| json!({"color": d.0, "height_ratio": d.1});
    assert_eq!(as_json(measure::drift(&empty, &front)), m["empty"]["drift_from_empty"]);
    assert_eq!(as_json(measure::drift(&front, &empty)), m["empty"]["drift_to_empty"]);
    close(measure::turned_from(&empty, &front), &m["empty"]["turned"], "nothing against a figure");
    assert_eq!(measure::asymmetry(&empty), (0.0, 0.0, false));
}

#[test]
fn the_stage_leaves_the_job_as_python_does() {
    let g = golden();
    let tmp = scratch("stage");
    let dir = profiles(&g, &tmp);
    let cases = g["stages"].as_array().unwrap();
    assert_eq!(cases.len(), 4);
    let mut mirrored_somewhere = 0;
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let kept = golden_dir().join("facings").join(name);
        let root = set_up(case, &tmp);
        let job = Job::open(&root).unwrap();
        let args = case["args"].as_object().unwrap();
        assert!(facings::mine(&job, args), "{name}");
        let profile = resolve(case["profile"].as_str(), &dir).unwrap();
        let mut stand_in = StandIn { root: root.clone(), pictures: kept.clone(), calls: vec![] };
        let report = facings::facings(&job, &profile, &dir, &mut stand_in, args).unwrap_or_else(|f| panic!("{name}: {}", f.message));

        assert_eq!(Value::Array(stand_in.calls), case["sent"], "{name}: what was sent to ComfyUI");
        let mut want_report = case["report"].clone();
        plain_warnings(&mut want_report["warnings"]);
        assert_eq!(report, want_report, "{name}: the report");
        let on_disk: Value = serde_json::from_str(&std::fs::read_to_string(root.join("02_facings/facings_report.json")).unwrap()).unwrap();
        assert_eq!(on_disk, report, "{name}: the report file");
        mirrored_somewhere += report["mirrored"].as_object().unwrap().len();

        let mut left: Vec<String> = std::fs::read_dir(root.join("02_facings")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(json!(left), case["left_in_02_facings"], "{name}");
        for file in left.iter().filter(|f| f.ends_with(".png")) {
            assert_eq!(read_rgb(&root.join("02_facings").join(file)).unwrap(), read_rgb(&kept.join("after").join(file)).unwrap(), "{name}: {file}");
        }

        let written = Job::open(&root).unwrap().meta;
        assert_eq!(written["stages"]["facings"]["time"].as_str().unwrap().len(), 19, "{name}");
        let after = comparable(written, &root);
        assert_eq!(after, comparable(case["after"].clone(), &root), "{name}: job.json");
        assert_eq!(after["stages"]["facings"]["status"], "review", "{name}: a person approves, not the stage");

        let index = root.join("02_facings/takes/index.json");
        let mut takes: Value = if index.exists() { serde_json::from_str(&std::fs::read_to_string(index).unwrap()).unwrap() } else { json!([]) };
        for t in takes.as_array_mut().unwrap() {
            assert!(root.join("02_facings/takes").join(t["take"].as_str().unwrap()).is_file(), "{name}");
            t["take"] = json!("STAMP");
            t["kept"] = json!("STAMP");
        }
        let mut want_takes = case["takes"].clone();
        plain_entries(&mut takes, &root);
        plain_entries(&mut want_takes, &root);
        assert_eq!(takes, want_takes, "{name}: the kept takes");
    }
    assert!(mirrored_somewhere >= 3, "the mirror rule ran");
}

#[test]
fn refuses_what_python_refuses() {
    let g = golden();
    let tmp = scratch("refuse");
    for case in g["refusals"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let root = set_up(case, &tmp);
        let before = std::fs::read(root.join("job.json")).unwrap();
        let mut stand_in = StandIn { root: root.clone(), pictures: golden_dir(), calls: vec![] };
        let failed = facings::facings(&Job::open(&root).unwrap(), &Profile::default(), &tmp, &mut stand_in, case["args"].as_object().unwrap()).unwrap_err();
        assert_eq!(failed.message, case["error"].as_str().unwrap(), "{name}");
        assert!(!failed.retry, "{name}: a second try cannot fix it");
        assert!(stand_in.calls.is_empty(), "{name}: nothing was sent to ComfyUI");
        assert_eq!(std::fs::read(root.join("job.json")).unwrap(), before, "{name}: job.json untouched");
    }
}

#[test]
fn a_failed_render_stops_the_stage_and_may_be_tried_again() {
    let g = golden();
    let tmp = scratch("failed");
    let case = &g["stages"][0];
    let root = set_up(case, &tmp);
    // pictures run out after the second one, as when ComfyUI falls over mid-run
    let few = tmp.join("few");
    std::fs::create_dir_all(&few).unwrap();
    for n in 1..=2 {
        std::fs::copy(golden_dir().join("facings/all8").join(format!("gen_{n}.png")), few.join(format!("gen_{n}.png"))).unwrap();
    }
    let mut stand_in = StandIn { root: root.clone(), pictures: few, calls: vec![] };
    let failed = facings::facings(&Job::open(&root).unwrap(), &Profile::default(), &tmp, &mut stand_in, case["args"].as_object().unwrap()).unwrap_err();
    assert!(failed.retry, "{}", failed.message);
    let meta = Job::open(&root).unwrap().meta;
    assert!(meta["stages"].get("facings").is_none(), "the stage is not marked as run");
    assert_eq!(meta["provenance"].as_array().unwrap().len(), 2, "the two facings that arrived are recorded");
    assert!(root.join("02_facings/E.png").exists() && root.join("02_facings/N.png").exists() && !root.join("02_facings/W.png").exists());
    assert!(!root.join("02_facings/.W_tmp").exists());
}

#[test]
fn only_plain_facings_are_taken() {
    let tmp = scratch("mine");
    let root = tmp.join("made_up").join("j1");
    std::fs::create_dir_all(&root).unwrap();
    let yes = |inputs: Value| {
        std::fs::write(root.join("job.json"), json!({"inputs": inputs, "stages": {}, "provenance": []}).to_string()).unwrap();
        facings::mine(&Job::open(&root).unwrap(), &Map::new())
    };
    assert!(yes(json!({})));
    assert!(yes(json!({"asset_type": "creature", "mirror_policy": "legacy"})));
    for inputs in [json!({"base_job": "c:/made_up/base"}), json!({"asset_type": "item"}), json!({"asset_type": "animal"}), json!({"asset_type": "base_body"}),
        json!({"mirror_policy": "mirror_left_from_right"}), json!({"mirror_policy": "none"}), json!({"mirror_policy": "custom"})] {
        assert!(!yes(inputs.clone()), "{inputs} stays with the Python worker");
    }
}
