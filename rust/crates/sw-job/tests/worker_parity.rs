//! The Rust worker must leave a queue as Python's `Worker` leaves it, from the same task files with
//! the same made-up stages. Golden file: `rust/parity/make_worker_golden.py`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sw_job::worker::{self, Failed, Stage};
use sw_job::queue;

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/worker.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A jobs folder with one made-up job and the given task files; gives (jobs folder, job folder).
fn made_up(name: &str, tasks: &[Value]) -> (PathBuf, PathBuf) {
    let jobs = std::env::temp_dir().join(format!("sw-worker-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&jobs);
    let root = jobs.join("made_up").join("j1");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(jobs.join("_queue")).unwrap();
    std::fs::write(root.join("job.json"), r#"{"inputs": {}, "stages": {}, "provenance": []}"#).unwrap();
    for task in tasks {
        let mut task = task.clone();
        task["job"] = json!(root.display().to_string());
        std::fs::write(jobs.join("_queue").join(format!("{}.json", task["id"].as_str().unwrap())), task.to_string()).unwrap();
    }
    (jobs, root)
}

/// The made-up stage of the Python generator: fails for good on "bad", fails this time on "flaky".
fn stage() -> Stage {
    Box::new(|job, task| match task["args"]["do"].as_str().unwrap() {
        "bad" => Err(Failed::for_good("ValueError: a wrong setting")),
        "flaky" => Err(Failed::this_time("RuntimeError: the GPU fell over")),
        made => Ok(json!({"made": made, "job": job.root.file_name().unwrap().to_str().unwrap()})),
    })
}

fn stages() -> HashMap<&'static str, Stage> {
    HashMap::from([("export", stage()), ("anchor", stage())])
}

/// A task without what differs every run, as the generator's `plain`.
fn plain(task: &Value) -> Value {
    let mut t = task.clone();
    for key in ["created", "started", "finished"] {
        if t[key].is_string() {
            t[key] = json!("TIME");
        }
    }
    t["job"] = json!("JOB");
    t
}

#[test]
fn a_queue_ends_as_pythons_worker_leaves_it() {
    let golden = golden();
    let before: Vec<Value> = golden["before"].as_array().unwrap().clone();
    assert_eq!(before.len(), 7);
    let (jobs, _) = made_up("parity", &before);

    // without the lock nothing is touched
    assert_eq!(worker::run_until_idle(&jobs, &stages()).unwrap(), 0);
    assert_eq!(queue::list(&jobs).iter().map(plain).collect::<Vec<_>>(), before);

    worker::acquire(&jobs, false).unwrap();
    assert_eq!(worker::recover(&jobs).unwrap(), 1, "the task a dead worker left running waits again");
    let ended = worker::run_until_idle(&jobs, &stages()).unwrap();
    assert_eq!(ended, 7, "a, b, c, d twice, f, g; e is blocked without running");

    let after: Vec<Value> = queue::list(&jobs).iter().map(plain).collect();
    for (got, want) in after.iter().zip(golden["after"].as_array().unwrap()) {
        let name = &golden["names"][want["id"].as_str().unwrap()];
        assert_eq!(got, want, "task {name}");
    }
    assert_eq!(after.len(), 7);
    // the timings file counts what Python counts: every task that finished well, per stage
    let timings: Value = serde_json::from_str(&std::fs::read_to_string(jobs.join("_queue/timings.txt")).unwrap()).unwrap();
    for (stage, n) in golden["timed"].as_object().unwrap() {
        assert_eq!(timings[stage].as_array().unwrap().len() as u64, n.as_u64().unwrap(), "{stage}");
    }
    assert_eq!(queue::list(&jobs).len(), 7, "the timings and lock files are not read as tasks");
    worker::release(&jobs);
    assert!(!jobs.join("_queue/worker.lock").exists());
    std::fs::remove_dir_all(jobs).unwrap();
}

#[test]
fn a_stage_this_worker_has_no_code_for_is_left_waiting() {
    let golden = golden();
    let (jobs, _) = made_up("unknown", golden["before"].as_array().unwrap());
    worker::acquire(&jobs, false).unwrap();
    worker::recover(&jobs).unwrap();
    let only_export: HashMap<&str, Stage> = HashMap::from([("export", stage())]);
    worker::run_until_idle(&jobs, &only_export).unwrap();
    let anchor = queue::list(&jobs).into_iter().find(|t| t["stage"] == "anchor").unwrap();
    assert_eq!((&anchor["status"], &anchor["started"], &anchor["error"]), (&json!("queued"), &Value::Null, &Value::Null));
    worker::release(&jobs);
    std::fs::remove_dir_all(jobs).unwrap();
}

#[test]
fn one_worker_holds_the_queue_and_a_dead_ones_lock_is_replaced() {
    let (jobs, _) = made_up("lock", &[]);
    let lock = jobs.join("_queue/worker.lock");
    let me = std::process::id();

    worker::acquire(&jobs, false).unwrap();
    assert!(worker::owns(&jobs));
    assert!(std::fs::read_to_string(&lock).unwrap().starts_with(&format!("pid {me} since 20")));
    worker::acquire(&jobs, false).unwrap(); // our own lock may be taken again

    // a live process that is not us: refused, the lock is left as it is, and release does not remove it
    let mut other = std::process::Command::new(if cfg!(windows) { "ping" } else { "sleep" })
        .args(if cfg!(windows) { vec!["-n", "30", "127.0.0.1"] } else { vec!["30"] })
        .stdout(std::process::Stdio::null()).spawn().unwrap();
    let theirs = format!("pid {} since 2026-01-01T00:00:00", other.id());
    std::fs::write(&lock, &theirs).unwrap();
    assert!(worker::pid_alive(other.id()) && !worker::owns(&jobs));
    let refused = worker::acquire(&jobs, false).unwrap_err();
    assert!(refused.starts_with("another worker holds ") && refused.ends_with(&format!("({theirs}); stop it first")), "{refused}");
    worker::release(&jobs);
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), theirs);
    assert_eq!(worker::run_until_idle(&jobs, &stages()).unwrap(), 0);
    // told to take it over
    worker::acquire(&jobs, true).unwrap();
    assert!(worker::owns(&jobs));

    // the process is gone: its lock is replaced without being told to
    other.kill().unwrap();
    other.wait().unwrap();
    std::fs::write(&lock, &theirs).unwrap();
    assert!(!worker::pid_alive(other.id()));
    worker::acquire(&jobs, false).unwrap();
    assert!(worker::owns(&jobs));
    // a lock that is not in the "pid <n>" form is treated as left behind
    std::fs::write(&lock, "garbage").unwrap();
    worker::acquire(&jobs, false).unwrap();
    assert!(worker::owns(&jobs));
    worker::release(&jobs);
    std::fs::remove_dir_all(jobs).unwrap();
}

#[test]
fn a_task_that_is_not_this_workers_is_left_untouched() {
    let golden = golden();
    let (jobs, _) = made_up("not_mine", golden["before"].as_array().unwrap());
    worker::acquire(&jobs, false).unwrap();
    worker::recover(&jobs).unwrap();
    let before = queue::list(&jobs);
    // this worker says no to every anchor: they keep waiting, exactly as they were, for another worker
    let no_anchors = |task: &Value| task["stage"] != "anchor";
    let mut ended = 0;
    while worker::run_one_of(&jobs, &stages(), &no_anchors).unwrap().is_some() {
        ended += 1;
    }
    assert!(ended > 0);
    let after = queue::list(&jobs);
    let anchors: Vec<&Value> = before.iter().filter(|t| t["stage"] == "anchor" && t["status"] == "queued").collect();
    assert!(!anchors.is_empty());
    for was in anchors {
        assert_eq!(after.iter().find(|t| t["id"] == was["id"]).unwrap(), was);
    }
    worker::release(&jobs);
    std::fs::remove_dir_all(jobs).unwrap();
}
