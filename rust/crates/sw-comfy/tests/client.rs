//! The client against a stand-in ComfyUI: a small server in this test that answers the calls the
//! client makes and keeps what it was sent. No ComfyUI and no GPU are needed.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sw_comfy::Client;

#[derive(Default)]
struct Seen {
    requests: Vec<(String, Vec<u8>)>,
    history_asked: usize,
}

/// Answers on a free port until the test ends. `nodes` are the node classes this "ComfyUI" has.
fn stand_in(nodes: &'static [&'static str], fail_prompt: bool) -> (String, Arc<Mutex<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Seen::default()));
    let record = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut raw = Vec::new();
            let mut buf = [0u8; 65536];
            // read the head, then as much body as Content-Length says
            let (head_end, length) = loop {
                let n = stream.read(&mut buf).unwrap_or(0);
                raw.extend_from_slice(&buf[..n]);
                if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
                    let length = head.lines().find_map(|l| l.strip_prefix("content-length: ")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                    break (at + 4, length);
                }
                if n == 0 {
                    break (raw.len(), 0);
                }
            };
            while raw.len() < head_end + length {
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n]);
            }
            let first = String::from_utf8_lossy(&raw[..head_end]).lines().next().unwrap_or_default().to_string();
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            let mut seen = record.lock().unwrap();
            seen.requests.push((first.clone(), raw[head_end..].to_vec()));
            let (code, body): (u16, Vec<u8>) = if path == "/system_stats" {
                (200, json!({"system": {"comfyui_version": "stand-in"}}).to_string().into())
            } else if path == "/object_info" {
                (200, Value::Object(nodes.iter().map(|n| (n.to_string(), json!({}))).collect()).to_string().into())
            } else if path == "/upload/image" {
                (200, json!({"name": "uploaded.png", "subfolder": "sw", "type": "input"}).to_string().into())
            } else if path == "/prompt" && fail_prompt {
                (400, b"{\"error\": \"bad workflow\"}".to_vec())
            } else if path == "/prompt" {
                (200, json!({"prompt_id": "p-1", "number": 1, "node_errors": {}}).to_string().into())
            } else if path == "/queue" {
                (200, json!({"queue_running": [], "queue_pending": []}).to_string().into())
            } else if path == "/history/p-1" {
                seen.history_asked += 1;
                // not there on the first ask, as while ComfyUI is still working
                let entry = json!({"p-1": {"status": {"status_str": "success", "completed": true},
                    "outputs": {"9": {"images": [{"filename": "out_00001_.png", "subfolder": "sub dir", "type": "output"}]}, "7": {"text": ["ignored"]}}}});
                (200, if seen.history_asked < 2 { b"{}".to_vec() } else { entry.to_string().into() })
            } else if path.starts_with("/view?") {
                (200, b"PNG BYTES \r\n\r\n with a blank line inside".to_vec())
            } else {
                (404, b"not found".to_vec())
            };
            drop(seen);
            let _ = stream.write_all(format!("HTTP/1.0 {code} X\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    (url, seen)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sw-comfy-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A made-up template: one prompt, one seed, one picture; node 9 is the output.
fn template(dir: &Path) {
    let workflow = json!({"1": {"class_type": "LoadImage", "inputs": {"image": ""}},
        "2": {"class_type": "Text", "inputs": {"value": ""}},
        "3": {"class_type": "Sampler", "inputs": {"seed": 0, "image": ["1", 0], "text": ["2", 0]}},
        "9": {"class_type": "SaveImage", "inputs": {"images": ["3", 0]}}});
    let mapping = json!({"slot": "anchor_still", "output_node": "9", "params": {"prompt": {"node": "2", "input": "value"},
        "seed": {"node": "3", "input": "seed"}, "first_frame": {"node": "1", "input": "image"}}});
    std::fs::write(dir.join("anchor_still.json"), workflow.to_string()).unwrap();
    std::fs::write(dir.join("anchor_still.map.json"), mapping.to_string()).unwrap();
}

#[test]
fn a_template_is_uploaded_queued_waited_for_and_downloaded() {
    let (url, seen) = stand_in(&["LoadImage", "Text", "Sampler", "SaveImage"], false);
    let dir = scratch("run");
    template(&dir);
    std::fs::write(dir.join("first.png"), b"PNG first frame").unwrap();
    let mut client = Client::new(&url).unwrap();
    client.poll = Duration::from_millis(10);
    assert_eq!(client.system_stats().unwrap()["system"]["comfyui_version"], "stand-in");

    let values = json!({"prompt": "a made-up guard", "seed": 7, "first_frame": dir.join("first.png").display().to_string()});
    let done = client.run_template("anchor_still", values.as_object().unwrap(), &dir.join("out"), &dir, Duration::from_secs(5)).unwrap();

    assert_eq!((&done["slot"], &done["prompt_id"]), (&json!("anchor_still"), &json!("p-1")));
    assert_eq!(done["values"], values, "provenance keeps the values as given, not the uploaded names");
    let file = dir.join("out").join("out_00001_.png");
    assert_eq!(done["files"], json!([file.display().to_string()]));
    assert_eq!(std::fs::read(&file).unwrap(), b"PNG BYTES \r\n\r\n with a blank line inside");

    let seen = seen.lock().unwrap();
    let asked: Vec<&str> = seen.requests.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(asked.iter().filter(|a| a.starts_with("GET /object_info")).count(), 1, "the node list is asked once");
    assert!(seen.history_asked >= 2);
    assert!(asked.contains(&"GET /view?filename=out_00001_.png&subfolder=sub+dir&type=output HTTP/1.0"), "{asked:?}");
    // the picture went up as a multipart form with its bytes whole
    let upload = &seen.requests.iter().find(|r| r.0.starts_with("POST /upload/image")).unwrap().1;
    let text = String::from_utf8_lossy(upload);
    assert!(text.contains("name=\"image\"; filename=\"sw_") && text.contains("_first.png\"") && text.contains("\r\n\r\nPNG first frame\r\n--"));
    assert!(text.contains("name=\"overwrite\"\r\n\r\ntrue") && text.trim_end().ends_with("--"));
    // the queued workflow carries the values, with the uploaded name where the file was
    let prompt: Value = serde_json::from_slice(&seen.requests.iter().find(|r| r.0.starts_with("POST /prompt")).unwrap().1).unwrap();
    assert_eq!(prompt["prompt"]["2"]["inputs"]["value"], "a made-up guard");
    assert_eq!(prompt["prompt"]["3"]["inputs"]["seed"], 7);
    assert_eq!(prompt["prompt"]["1"]["inputs"]["image"], "sw/uploaded.png");
    assert_eq!(prompt["client_id"].as_str().unwrap().len(), 32);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_cannot_run_is_refused_in_words() {
    let dir = scratch("refuse");
    template(&dir);
    let values = json!({"prompt": "p"});
    let run = |client: &mut Client| client.run_template("anchor_still", values.as_object().unwrap(), &dir.join("out"), &dir, Duration::from_secs(5)).unwrap_err();

    // a ComfyUI without a node the workflow needs: nothing is queued
    let (url, seen) = stand_in(&["LoadImage", "Text", "SaveImage"], false);
    assert_eq!(run(&mut Client::new(&url).unwrap()), "ComfyUI lacks nodes: Sampler");
    assert!(!seen.lock().unwrap().requests.iter().any(|r| r.0.starts_with("POST /prompt")));

    // ComfyUI refusing the workflow
    let (url, _) = stand_in(&["LoadImage", "Text", "Sampler", "SaveImage"], true);
    assert_eq!(run(&mut Client::new(&url).unwrap()), "/prompt: HTTP 400 {\"error\": \"bad workflow\"}");

    // nothing listening, and an address that is not http
    let closed = { let l = TcpListener::bind("127.0.0.1:0").unwrap(); format!("http://{}", l.local_addr().unwrap()) };
    assert!(run(&mut Client::new(&closed).unwrap()).starts_with(&format!("cannot reach ComfyUI at {closed}: ")));
    assert!(Client::new("https://example.invalid").is_err());

    // a value the template has no place for
    let (url, _) = stand_in(&["LoadImage", "Text", "Sampler", "SaveImage"], false);
    let extra = json!({"prompt": "p", "width": 512});
    let why = Client::new(&url).unwrap().run_template("anchor_still", extra.as_object().unwrap(), &dir.join("out"), &dir, Duration::from_secs(5)).unwrap_err();
    assert_eq!(why, "template anchor_still has no slot for 'width'");
    assert!(!dir.join("out").exists(), "nothing was downloaded");
    std::fs::remove_dir_all(dir).unwrap();
}
