//! What a person decides on the Job screen: approve, take an approval back, re-roll. Every command
//! here is one click by a person; the app never approves on its own.
//!
//! A re-roll is a task added to the queue on disk. The app runs these tasks itself, when a person
//! asks: a plain anchor (a description, nothing else; `sw_gen::anchor`), plain facings
//! (`sw_gen::facings`) and picking a clip's frames (`select`, `sw_gen::clip`). Everything else is left
//! queued for the Python worker (`spritewaffle ui` or `spritewaffle worker`).

use std::path::{Path, PathBuf};

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{json, Map, Value};
use sw_gen::{anchor, facings};
use sw_job::worker::{self, Failed, Stage};
use sw_job::{guide, queue, view, write, Job};

/// True while this app is running tasks (one run at a time).
static RUNNING: AtomicBool = AtomicBool::new(false);
/// As Python's client: a picture may take this long before the task fails.
const RENDER_TIMEOUT: Duration = Duration::from_secs(3600);

pub(crate) fn job_root(jobs: &Path, character: &str, job_id: &str) -> Result<PathBuf, String> {
    if !sw_job::plain(character) || !sw_job::plain(job_id) {
        return Err(format!("no job {character}/{job_id}"));
    }
    let root = jobs.join(character).join(job_id);
    Job::open(&root).map_err(|why| format!("{character}/{job_id}: {why}"))?;
    Ok(root)
}

/// Queue `stage` for the job, unless the same stage with the same arguments is already waiting or running.
pub(crate) fn submit(jobs: &Path, root: &Path, stage: &str, args: Map<String, Value>) -> Result<Value, String> {
    let tasks = queue::list(jobs);
    if queue::busy(&tasks, root).iter().any(|t| t["stage"] == stage && t["args"].as_object() == Some(&args)) {
        return Err(format!("{stage} is already in the queue for this job"));
    }
    let job = Job::open(root)?;
    queue::submit(jobs, root, stage, args, job.inputs()["profile"].as_str())
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// Queue a new anchor, as the browser app's re-roll does: a variant re-rolls its edited anchor with no
/// arguments, anything else is drawn again from its description.
fn reroll_anchor(jobs: &Path, root: &Path) -> Result<Value, String> {
    let job = Job::open(root)?;
    submit(jobs, root, "anchor", anchor_args(&job)?)
}

fn anchor_args(job: &Job) -> Result<Map<String, Value>, String> {
    let inputs = job.inputs();
    if matches!(job.asset_type(), "effect" | "tileset") {
        return Err("this kind of job has no anchor to re-roll".into());
    }
    if inputs["base_job"].as_str().is_some_and(|b| !b.is_empty()) {
        return Ok(Map::new());
    }
    let Some(describe) = inputs["description"].as_str().filter(|d| !d.trim().is_empty()) else {
        return Err("this job has no description to draw the anchor from".into());
    };
    Ok(object(json!({"describe": describe, "asset_type": job.asset_type()})))
}

/// What the agent may ask to have drawn (docs/PLAN_AGENT.md, step A3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Draw<'a> {
    Anchor,
    /// The directions, all drawn from the approved anchor.
    Directions,
    /// One direction again.
    One(&'a str),
}

const NOT_PLAIN: &str = "the app cannot draw this job itself yet (it draws plain character anchors and directions); the SpriteWaffle worker draws this one, from the browser app";

/// Whether the agent may have this drawn, and the task for it: the stage and its arguments.
/// Narrower than a person's click: nothing that is approved is drawn again (only a person takes an
/// approval back), one drawing per job at a time, and nothing that this app cannot run itself,
/// since whether the agent may queue the Python worker's stages is not decided.
pub(crate) fn agent_task(jobs: &Path, root: &Path, what: Draw) -> Result<(&'static str, Map<String, Value>), String> {
    let job = Job::open(root)?;
    if !queue::busy(&queue::list(jobs), root).is_empty() {
        return Err("this job already has a drawing in the queue; wait says how it ends".into());
    }
    let approved = |stage: &str| job.stages()[stage]["status"] == "approved";
    match what {
        Draw::Anchor => {
            if approved("anchor") {
                return Err("the anchor is approved, so it is not drawn again. Only the person can take an approval back, on the Anchor tab".into());
            }
            let args = anchor_args(&job)?;
            if !anchor::mine(&job, &args) {
                return Err(NOT_PLAIN.into());
            }
            Ok(("anchor", args))
        }
        Draw::Directions | Draw::One(_) => {
            if !approved("anchor") {
                return Err("the anchor is not approved yet. The person approves it on the Anchor tab; the directions are drawn from an approved anchor".into());
            }
            if approved("facings") {
                return Err("the directions are approved, so they are not drawn again. Only the person can take an approval back, on the Facings tab".into());
            }
            if !facings::mine(&job, &Map::new()) {
                return Err(NOT_PLAIN.into());
            }
            match what {
                Draw::One(_) if job.stages()["facings"].is_null() => Err("the directions are not drawn yet. what: directions draws them all at once".into()),
                Draw::One(facing) if facing == "S" || !view::FACINGS.contains(&facing) => Err(format!("{facing} cannot be drawn on its own")),
                Draw::One(facing) => Ok(("facings", object(json!({"only": [facing]})))),
                _ => Ok(("facings", Map::new())),
            }
        }
    }
}

/// Queue a drawing for the agent, when `agent_task` allows it.
pub(crate) fn draw_for_agent(jobs: &Path, root: &Path, what: Draw) -> Result<Value, String> {
    let (stage, args) = agent_task(jobs, root, what)?;
    submit(jobs, root, stage, args)
}

/// Queue one facing again. As in the browser app: not S (that is the anchor), and only from an approved anchor.
fn reroll_facing(jobs: &Path, root: &Path, facing: &str) -> Result<Value, String> {
    if facing == "S" || !view::FACINGS.contains(&facing) {
        return Err(format!("{facing} cannot be re-rolled on its own"));
    }
    let job = Job::open(root)?;
    if job.stages()["anchor"]["status"] != "approved" {
        return Err("approve the anchor first; facings are drawn from an approved anchor".into());
    }
    submit(jobs, root, "facings", object(json!({"only": [facing]})))
}

/// The guide's "approve and go on" step, clicked by a person: approve what the guide names, then queue
/// the stage it names. Refuses when the next step is not of that kind, or queues something not ported.
fn approve_and_run(jobs: &Path, root: &Path) -> Result<Value, String> {
    let next = guide::next_step(&Job::open(root)?, &queue::list(jobs));
    let action = &next["action"];
    let (Some("approve_and_run"), Some(approve), Some(stage)) = (action["kind"].as_str(), action["approve"].as_str(), action["stage"].as_str()) else {
        return Err("the next step of this job is not an approval".into());
    };
    if stage == "animate" {
        // as Python's server: every facing x action, drawn (or mirrored), then picked, pixelized, checked, exported
        let args = &action["args"];
        let names = |k: &str| args[k].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
        let mut rest = object(args.clone());
        for k in ["facings", "actions", "mirror"] {
            rest.remove(k);
        }
        if names("facings").is_empty() || names("actions").is_empty() {
            return Err("pick at least one facing and one action".into());
        }
        write::approve(root, approve)?;
        let profile = Job::open(root)?.inputs()["profile"].as_str().map(str::to_string);
        let tasks = queue::submit_animate(jobs, root, &names("facings"), &names("actions"), profile.as_deref(), args["mirror"].as_bool().unwrap_or(true), &rest)?;
        return Ok(json!({"approved": approve, "task": tasks[0], "tasks": tasks.len()}));
    }
    if !queue::STAGES.contains(&stage) {
        return Err(format!("the app cannot queue {stage} yet; approve here, then go on in the browser app"));
    }
    write::approve(root, approve)?;
    let task = submit(jobs, root, stage, object(action["args"].clone()))?;
    Ok(json!({"approved": approve, "task": task}))
}

#[tauri::command(async)]
pub fn approve(character: String, job_id: String, stage: String) -> Result<(), String> {
    write::approve(&job_root(&crate::jobs_dir(), &character, &job_id)?, &stage)
}

#[tauri::command(async)]
pub fn unapprove(character: String, job_id: String, stage: String) -> Result<Value, String> {
    write::unapprove(&job_root(&crate::jobs_dir(), &character, &job_id)?, &stage)
}

/// Re-roll the anchor (`what` = "anchor") or one facing (`what` = "E", "NE", ...).
#[tauri::command(async)]
pub fn reroll(character: String, job_id: String, what: String) -> Result<Value, String> {
    let jobs = crate::jobs_dir();
    let root = job_root(&jobs, &character, &job_id)?;
    if what == "anchor" { reroll_anchor(&jobs, &root) } else { reroll_facing(&jobs, &root, &what) }
}

#[tauri::command(async)]
pub fn approve_and_go(character: String, job_id: String) -> Result<Value, String> {
    let jobs = crate::jobs_dir();
    approve_and_run(&jobs, &job_root(&jobs, &character, &job_id)?)
}

/// Whether `task` is one this app runs itself: a plain anchor, plain facings, picking frames,
/// pixelizing a clip (pixel art or painted), checking a clip (qa), exporting, reading a clip's frames (extract, when
/// the ffmpeg program is there; without it the Python worker does), mirroring a facing, swaying a prop, or
/// moving a facing with a library motion (flow, which reads the motion's clip with ffmpeg too), or drawing an in-between
/// for the timeline (fill: a clip on ComfyUI, read with ffmpeg), drawing a clip (action) or carrying a library motion
/// onto a facing on ComfyUI (transfer, TARA), or drawing the in-between of two pictures (bridge: a clip read with
/// ffmpeg, or with method "image" a picture), or importing a character sheet of PNG (sheet: SAM 3 cuts the views out), or drawing a prop's back, right and top
/// views for a sprite stack (ortho), or building the sprite stack from its 3D model or those views (stack).
fn mine(task: &Value) -> bool {
    let Some(args) = task["args"].as_object() else { return false };
    let Ok(job) = Job::open(task["job"].as_str().unwrap_or_default()) else { return false };
    match task["stage"].as_str() {
        Some("anchor") => anchor::mine(&job, args),
        Some("facings") => facings::mine(&job, args),
        Some("extract") => sw_gen::video::ffmpeg_version().is_some(),
        Some("select") => true,
        Some("pixelize") => true,
        Some("qa") => true,
        Some("export") => sw_gen::export::mine(&job, args),
        Some("mirror") => sw_gen::mirror::mine(&job, args),
        Some("sway") => true,
        Some("flow") => sw_gen::video::ffmpeg_version().is_some(),
        Some("fill") => sw_gen::video::ffmpeg_version().is_some(),
        // a new action's text from the AI prompt writer stays with the Python worker
        Some("action") => sw_gen::action::mine(&job, args) && sw_gen::video::ffmpeg_version().is_some(),
        Some("transfer") => sw_gen::video::ffmpeg_version().is_some(),
        Some("bridge") => args.get("method").and_then(Value::as_str) == Some("image") || sw_gen::video::ffmpeg_version().is_some(),
        // a sheet in another format than PNG stays with the Python worker
        Some("sheet") => sw_gen::sheet_import::mine(args),
        Some("ortho") => true,
        Some("stack") => true,
        _ => false,
    }
}

/// Whether the task draws on ComfyUI (the clip stages run on the processor).
fn draws(task: &Value) -> bool {
    matches!(task["stage"].as_str(), Some("anchor" | "facings" | "fill" | "action" | "transfer" | "bridge" | "sheet" | "ortho"))
}

/// A clip task's arguments; as Python's queue, it must name its facing and action.
fn clip_args(task: &Value) -> Result<Map<String, Value>, Failed> {
    need(task, &["facing", "action"])
}

/// Python's `need`: the task's arguments, refused when one of `keys` is missing or falsy (None, "", 0, false, [], {}).
fn need(task: &Value, keys: &[&str]) -> Result<Map<String, Value>, Failed> {
    let args = task["args"].as_object().cloned().unwrap_or_default();
    let falsy = |v: &Value| match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    };
    let missing: Vec<String> = keys.iter().filter(|k| args.get(**k).is_none_or(falsy)).map(|k| format!("'{k}'")).collect();
    if !missing.is_empty() {
        return Err(Failed::for_good(format!("missing args [{}]", missing.join(", "))));
    }
    Ok(args)
}

/// A clip stage from the queue that needs no profile.
fn clip_stage(run: fn(&Job, &Map<String, Value>) -> Result<Value, Failed>) -> Stage {
    Box::new(move |job, task| run(job, &clip_args(task)?))
}

/// The task's profile, else the job's (the task's wins, as in Python).
fn task_profile(job: &Job, task: &Value, profiles: &Path) -> Result<sw_gen::profile::Profile, Failed> {
    let named = task["profile"].as_str().or(job.inputs().get("profile").and_then(Value::as_str));
    sw_gen::profile::resolve(named, profiles).map_err(Failed::for_good)
}

/// The stages this app has code for. `home` holds `templates/` and `profiles/`.
pub(crate) fn stages(home: PathBuf, comfy: String) -> HashMap<&'static str, Stage> {
    let stage = |facings: bool| -> Stage {
        let (home, comfy) = (home.clone(), comfy.clone());
        Box::new(move |job, task| {
            let profiles = home.join("profiles");
            let profile = task_profile(job, task, &profiles)?;
            let client = sw_comfy::Client::new(&comfy).map_err(Failed::this_time)?;
            let mut comfy = anchor::Comfy { client, templates: home.join("templates"), timeout: RENDER_TIMEOUT };
            let args = task["args"].as_object().cloned().unwrap_or_default();
            if facings {
                facings::facings(job, &profile, &profiles, &mut comfy, &args)
            } else {
                anchor::anchor(job, &profile, &profiles, &mut comfy, &args).map(|dest| json!(dest.display().to_string()))
            }
        })
    };
    let with_profile = |run: fn(&Job, &sw_gen::profile::Profile, &Map<String, Value>) -> Result<Value, Failed>| -> Stage {
        let profiles = home.join("profiles");
        Box::new(move |job, task| {
            let args = clip_args(task)?;
            run(job, &task_profile(job, task, &profiles)?, &args)
        })
    };
    // as Python's worker (queue.MANIFEST_STAGES): after these, rebuild the job's manifest.json
    let manifest = |run: Stage| -> Stage {
        let profiles = home.join("profiles");
        Box::new(move |job, task| {
            let done = run(job, task)?;
            sw_gen::manifest::refresh(&job.root, &profiles);
            Ok(done)
        })
    };
    let sway_profiles = home.join("profiles");
    let stack_profiles = home.join("profiles");
    let (fill_home, fill_comfy) = (home.clone(), comfy.clone());
    let fill: Stage = Box::new(move |job, task| {
        let args = need(task, &["facing", "action", "frame"])?;
        let text = |k: &str| args[k].as_str().ok_or_else(|| Failed::for_good(format!("{k} must be text")));
        let set = args.get("frame_set").map_or(Ok("12f"), |v| v.as_str().ok_or_else(|| Failed::for_good("frame_set must be text")))?;
        let client = sw_comfy::Client::new(&fill_comfy).map_err(Failed::this_time)?;
        let mut comfy = anchor::Comfy { client, templates: fill_home.join("templates"), timeout: RENDER_TIMEOUT };
        sw_gen::frame_repair::fill_between(job, &fill_home.join("profiles"), &mut comfy, text("facing")?, text("action")?, set, text("frame")?, args.get("seed").and_then(Value::as_u64))
    });
    let (action_home, action_comfy) = (home.clone(), comfy.clone());
    let action: Stage = Box::new(move |job, task| {
        let args = clip_args(task)?;
        let client = sw_comfy::Client::new(&action_comfy).map_err(Failed::this_time)?;
        let mut comfy = anchor::Comfy { client, templates: action_home.join("templates"), timeout: RENDER_TIMEOUT };
        sw_gen::action::action(job, &action_home.join("profiles"), &mut comfy, &args)
    });
    let (transfer_home, transfer_comfy) = (home.clone(), comfy.clone());
    let transfer: Stage = Box::new(move |job, task| {
        let args = task["args"].as_object().cloned().unwrap_or_default();
        let client = sw_comfy::Client::new(&transfer_comfy).map_err(Failed::this_time)?;
        let mut comfy = anchor::Comfy { client, templates: transfer_home.join("templates"), timeout: RENDER_TIMEOUT };
        sw_gen::transfer::transfer(job, &mut comfy, &args)
    });
    let (bridge_home, bridge_comfy) = (home.clone(), comfy.clone());
    let bridge: Stage = Box::new(move |job, task| {
        let args = task["args"].as_object().cloned().unwrap_or_default();
        let client = sw_comfy::Client::new(&bridge_comfy).map_err(Failed::this_time)?;
        let mut comfy = anchor::Comfy { client, templates: bridge_home.join("templates"), timeout: RENDER_TIMEOUT };
        sw_gen::frame_repair::bridge_task(job, &bridge_home.join("profiles"), &mut comfy, &args)
    });
    let (sheet_home, sheet_comfy) = (home.clone(), comfy.clone());
    let sheet: Stage = Box::new(move |job, task| {
        let args = task["args"].as_object().cloned().unwrap_or_default();
        let client = sw_comfy::Client::new(&sheet_comfy).map_err(Failed::this_time)?;
        let mut comfy = anchor::Comfy { client, templates: sheet_home.join("templates"), timeout: RENDER_TIMEOUT };
        sw_gen::sheet_import::import(job, &mut comfy, &args)
    });
    let (ortho_home, ortho_comfy) = (home.clone(), comfy.clone());
    let ortho: Stage = Box::new(move |job, task| {
        let args = task["args"].as_object().cloned().unwrap_or_default();
        let client = sw_comfy::Client::new(&ortho_comfy).map_err(Failed::this_time)?;
        let mut comfy = anchor::Comfy { client, templates: ortho_home.join("templates"), timeout: RENDER_TIMEOUT };
        sw_gen::ortho::ortho(job, &ortho_home.join("profiles"), &mut comfy, &args)
    });
    HashMap::from([("anchor", manifest(stage(false))), ("facings", manifest(stage(true))), ("select", clip_stage(sw_gen::clip::select)),
                   ("extract", Box::new(|job, task| sw_gen::video::extract(job, &task["args"].as_object().cloned().unwrap_or_default()))),
                   ("pixelize", manifest(with_profile(sw_gen::pixel::pixelize))), ("qa", with_profile(sw_gen::qa::qa)),
                   ("export", manifest(with_profile(sw_gen::export::export))),
                   ("mirror", manifest(with_profile(sw_gen::mirror::mirror))),
                   ("flow", manifest(with_profile(sw_gen::flow::flow))),
                   // Python's "fill": not one of its MANIFEST_STAGES (inserting into the timeline refreshes the manifest)
                   ("fill", fill),
                   // Python's "action": not one of its MANIFEST_STAGES (the pixelize after it refreshes the manifest)
                   ("action", action),
                   ("transfer", manifest(transfer)),
                   // Python's "bridge": not one of its MANIFEST_STAGES
                   ("bridge", bridge),
                   ("sheet", manifest(sheet)),
                   // Python's "ortho": not one of its MANIFEST_STAGES
                   ("ortho", ortho),
                   // Python's "stack": a CPU stage, not one of its MANIFEST_STAGES
                   ("stack", Box::new(move |job, task| {
                       let args = task["args"].as_object().cloned().unwrap_or_default();
                       sw_gen::stack::task(job, &task_profile(job, task, &stack_profiles)?, &args)
                   })),
                   // as in Python: the facing is optional (no facing: every one that can sway)
                   ("sway", Box::new(move |job, task| {
                       let args = task["args"].as_object().cloned().unwrap_or_default();
                       sw_gen::sway::task(job, &task_profile(job, task, &sway_profiles)?, &args)
                   }))])
}

/// Run every waiting task that is `mine`, then give the queue back. Gives how many ended.
/// Refuses when another worker holds the queue: two workers would fight over the GPU.
pub(crate) fn run_mine(jobs: &Path, home: PathBuf, comfy: String) -> Result<usize, String> {
    worker::acquire(jobs, false)?;
    let stages = stages(home, comfy);
    let mut ended = 0;
    let outcome = loop {
        match worker::run_one_of(jobs, &stages, &mine) {
            Ok(Some(_)) => ended += 1,
            Ok(None) => break Ok(ended),
            Err(why) => break Err(why),
        }
    };
    worker::release(jobs);
    outcome
}

/// A person's click on "Run here": start the waiting tasks this app can run, in the background.
#[tauri::command(async)]
pub fn run_here() -> Result<Value, String> {
    start(crate::jobs_dir())
}

/// Whether ComfyUI answers. The error is a sentence for a person.
pub(crate) fn comfy_ready() -> Result<(), String> {
    let comfy = crate::comfy_url();
    sw_comfy::Client::new(&comfy).and_then(|c| c.system_stats()).map(|_| ()).map_err(|e| format!("ComfyUI is not reachable at {comfy} ({e}). Start it, then try again; nothing was run."))
}

/// Whether this app is running tasks now.
pub(crate) fn running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Start the waiting tasks this app can run, in the background.
pub(crate) fn start(jobs: PathBuf) -> Result<Value, String> {
    let waiting: Vec<Value> = queue::list(&jobs).into_iter().filter(|t| t["status"] == "queued" && mine(t)).collect();
    if waiting.is_empty() {
        return Err("Nothing in the queue is one this app runs (a plain anchor, plain facings, reading a clip's frames, picking frames, mirroring, swaying, moving a facing with a library motion (flow or TARA), drawing an in-between or a clip, a bridge pose, importing a PNG character sheet, a prop's views for a sprite stack or the stack itself, pixelizing a clip, QA or exporting); the other tasks wait for the SpriteWaffle worker.".into());
    }
    if let Some(lock) = queue::worker(&jobs) {
        return Err(format!("A worker already holds the queue ({lock}); it will run these."));
    }
    if waiting.iter().any(draws) {
        comfy_ready()?;
    }
    let waiting = waiting.len();
    let comfy = crate::comfy_url();
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("This app is already running tasks.".into());
    }
    std::thread::spawn(move || {
        if let Err(why) = run_mine(&jobs, crate::root(), comfy) {
            eprintln!("queue run stopped: {why}");
        }
        RUNNING.store(false, Ordering::SeqCst);
    });
    Ok(json!({"started": waiting}))
}

/// The queue as it is on disk, oldest first, the worker's lock if there is one, whether this app
/// is running tasks, and which waiting tasks it could run itself.
#[tauri::command(async)]
pub fn queue_state() -> Value {
    queue_at(&crate::jobs_dir())
}

pub(crate) fn queue_at(jobs: &Path) -> Value {
    let tasks = queue::list(jobs);
    let own: Vec<&Value> = tasks.iter().filter(|t| t["status"] == "queued" && mine(t)).map(|t| &t["id"]).collect();
    json!({"mine": own, "running": RUNNING.load(Ordering::SeqCst), "worker": queue::worker(jobs), "tasks": tasks})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made_up(name: &str, meta: Value) -> (PathBuf, PathBuf) {
        let jobs = std::env::temp_dir().join(format!("sw-work-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&jobs);
        let root = jobs.join("made_up").join("j1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("job.json"), meta.to_string()).unwrap();
        (jobs, root)
    }

    fn status(root: &Path, stage: &str) -> Value {
        Job::open(root).unwrap().stages()[stage]["status"].clone()
    }

    #[test]
    fn a_re_roll_is_one_task_and_changes_no_approval() {
        let (jobs, root) = made_up("reroll", json!({"inputs": {"asset_type": "character", "description": "a guard", "profile": "human104"},
            "stages": {"anchor": {"status": "review"}}, "provenance": []}));
        // a facing needs an approved anchor; S and a made-up name are never re-rolled alone
        assert!(reroll_facing(&jobs, &root, "E").unwrap_err().starts_with("approve the anchor first"));
        assert_eq!(reroll_facing(&jobs, &root, "S").unwrap_err(), "S cannot be re-rolled on its own");
        assert_eq!(reroll_facing(&jobs, &root, "../x").unwrap_err(), "../x cannot be re-rolled on its own");
        assert!(queue::list(&jobs).is_empty());

        let task = reroll_anchor(&jobs, &root).unwrap();
        assert_eq!((&task["stage"], &task["args"], &task["profile"], &task["status"]),
                   (&json!("anchor"), &json!({"describe": "a guard", "asset_type": "character"}), &json!("human104"), &json!("queued")));
        assert_eq!(reroll_anchor(&jobs, &root).unwrap_err(), "anchor is already in the queue for this job");
        assert_eq!(queue::list(&jobs).len(), 1);
        assert_eq!(status(&root, "anchor"), "review", "queueing approves nothing");

        write::approve(&root, "anchor").unwrap();
        assert_eq!(reroll_facing(&jobs, &root, "E").unwrap()["args"], json!({"only": ["E"]}));
        assert_eq!(reroll_facing(&jobs, &root, "E").unwrap_err(), "facings is already in the queue for this job");
        assert_eq!(reroll_facing(&jobs, &root, "NE").unwrap()["args"], json!({"only": ["NE"]}));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn what_has_no_anchor_to_draw_again_is_refused() {
        for (name, inputs, why) in [
            ("nodesc", json!({"asset_type": "character"}), "this job has no description to draw the anchor from"),
            ("effect", json!({"asset_type": "effect", "description": "a spark"}), "this kind of job has no anchor to re-roll"),
        ] {
            let (jobs, root) = made_up(name, json!({"inputs": inputs, "stages": {}, "provenance": []}));
            assert_eq!(reroll_anchor(&jobs, &root).unwrap_err(), why);
            assert!(queue::list(&jobs).is_empty());
            std::fs::remove_dir_all(jobs).unwrap();
        }
        // a variant re-rolls its edited anchor: no arguments
        let (jobs, root) = made_up("variant", json!({"inputs": {"asset_type": "character", "base_job": "body1"}, "stages": {}, "provenance": []}));
        assert_eq!(reroll_anchor(&jobs, &root).unwrap()["args"], json!({}));
        assert_eq!(job_root(&jobs, "..", "j1").unwrap_err(), "no job ../j1");
        assert!(job_root(&jobs, "made_up", "nope").unwrap_err().starts_with("made_up/nope: no job.json"));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn a_fill_task_is_gpu_work_and_names_what_it_misses_as_python_does() {
        let (jobs, root) = made_up("fill", json!({"inputs": {"asset_type": "character", "description": "a guard"}, "stages": {}, "provenance": []}));
        let tasks: Vec<Value> = [json!({"facing": "E", "action": "walk"}), json!({"facing": "E", "frame": "000.png"}),
                                 json!({"facing": "E", "action": "walk", "frame": 0}), json!({"facing": "E", "action": "walk", "frame": []})]
            .into_iter().map(|a| queue::submit(&jobs, &root, "fill", object(a), None).unwrap()).collect();
        assert!(tasks.iter().all(|t| t["resource"] == "gpu" && draws(t)), "fill draws on ComfyUI");
        // Python's `need`: a missing or falsy argument is refused before anything is asked of ComfyUI (port 9: nothing there)
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 4);
        let done = queue::list(&jobs);
        let errors: Vec<(Value, Value)> = tasks.iter().map(|t| done.iter().find(|d| d["id"] == t["id"]).unwrap()).map(|t| (t["status"].clone(), t["error"].clone())).collect();
        assert_eq!(errors, [("missing args ['frame']"), ("missing args ['action']"), ("missing args ['frame']"), ("missing args ['frame']")]
            .map(|e| (json!("failed"), json!(e))));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn approve_and_animate_queues_every_clip_and_the_app_draws_them() {
        let (jobs, root) = made_up("animate", json!({"inputs": {"asset_type": "character", "description": "a guard", "profile": "human104"},
                                                     "stages": {"anchor": {"status": "approved"}, "facings": {"status": "review"}}, "provenance": []}));
        std::fs::create_dir_all(root.join("02_facings")).unwrap();
        std::fs::write(root.join("02_facings/N.png"), b"").unwrap();
        std::fs::create_dir_all(root.join("01_anchor")).unwrap();
        std::fs::write(root.join("01_anchor/anchor.png"), b"").unwrap();
        let r = approve_and_run(&jobs, &root).unwrap();
        assert_eq!(r["approved"], "facings");
        let tasks = queue::list(&jobs);
        assert_eq!(r["tasks"], tasks.len());
        let drawn: Vec<&Value> = tasks.iter().filter(|t| t["stage"] == "action").collect();
        // the guide's default moves (walk, idle) on 8 facings, W/NW/SW flipped from E/NE/SE
        assert_eq!(drawn.len(), 10);
        assert_eq!(tasks.iter().filter(|t| t["stage"] == "mirror").count(), 6);
        assert!(drawn.iter().all(|t| t["resource"] == "gpu" && draws(t) && mine(t) == sw_gen::video::ffmpeg_version().is_some()));
        assert!(tasks.iter().all(|t| t["profile"] == "human104"));
        // the AI prompt writer's new action stays with the Python worker; the person's own text does not
        let ai = json!({"inputs": {"prompt_writer": "ai"}, "stages": {}, "provenance": []});
        std::fs::write(root.join("job.json"), ai.to_string()).unwrap();
        let task = |action: &str| json!({"job": root.display().to_string(), "stage": "action", "args": {"facing": "E", "action": action}});
        assert!(!mine(&task("walk")));
        let edited = json!({"inputs": {"prompt_writer": "ai", "action_overrides": {"walk": {"motion": "m", "transition": "t"}}}, "stages": {}, "provenance": []});
        std::fs::write(root.join("job.json"), edited.to_string()).unwrap();
        assert_eq!(mine(&task("walk")), sw_gen::video::ffmpeg_version().is_some());
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn picking_frames_runs_here_without_comfyui() {
        let (jobs, root) = made_up("select", json!({"inputs": {"asset_type": "character", "description": "a guard"}, "stages": {}, "provenance": []}));
        let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/sw-frames/tests/golden/clips/walk");
        let extracted = root.join("03_actions/E/walk/extracted");
        std::fs::create_dir_all(&extracted).unwrap();
        for e in std::fs::read_dir(golden).unwrap() {
            let p = e.unwrap().path();
            std::fs::copy(&p, extracted.join(p.file_name().unwrap())).unwrap();
        }
        let good = queue::submit(&jobs, &root, "select", object(json!({"facing": "E", "action": "walk"})), None).unwrap();
        let bad = queue::submit(&jobs, &root, "select", object(json!({"facing": "E"})), None).unwrap();
        assert!(mine(&good) && !draws(&good), "a select task is the app's, and needs no ComfyUI");
        // nothing listens on port 9: a stage that reached for ComfyUI would fail
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 2);
        let tasks = queue::list(&jobs);
        let find = |id: &Value| tasks.iter().find(|t| &t["id"] == id).unwrap().clone();
        let (good, bad) = (find(&good["id"]), find(&bad["id"]));
        assert_eq!(good["status"], "done", "{good}");
        assert_eq!(good["result"]["loop"], true, "walk loops");
        assert_eq!((&bad["status"], &bad["error"]), (&json!("failed"), &json!("missing args ['action']")));
        assert_eq!(status(&root, "select:E/walk"), "done");
        assert_eq!(std::fs::read_dir(root.join("03_actions/E/walk/selected_24f")).unwrap().count(), 24);

        // then pixelizing the picked frames, also without ComfyUI
        let px = queue::submit(&jobs, &root, "pixelize", object(json!({"facing": "E", "action": "walk"})), None).unwrap();
        assert!(mine(&px) && !draws(&px), "a pixelize task for a pixel-art job is the app's");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 1);
        let px = queue::list(&jobs).into_iter().find(|t| t["id"] == px["id"]).unwrap();
        assert_eq!(px["status"], "done", "{px}");
        assert_eq!(status(&root, "pixelize:E/walk"), "done");
        for set in ["12f", "24f"] {
            assert!(root.join(format!("04_pixel/E/walk/{set}/indices.npy")).is_file(), "{set}");
        }
        assert!(root.join("04_pixel/palette.json").is_file(), "the first clip locks the job's palette");
        let manifest: Value = serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["animations"].as_array().map(Vec::len), Some(2), "pixelize rebuilds the manifest: {manifest}");

        // and checking it
        let qa = queue::submit(&jobs, &root, "qa", object(json!({"facing": "E", "action": "walk"})), None).unwrap();
        assert!(mine(&qa) && !draws(&qa), "a qa task is the app's");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 1);
        let qa = queue::list(&jobs).into_iter().find(|t| t["id"] == qa["id"]).unwrap();
        assert_eq!(qa["status"], "done", "{qa}");
        assert!(matches!(status(&root, "qa:E/walk").as_str(), Some("pass" | "fail")));
        assert!(root.join("05_qa/E/walk/24f/report.json").is_file());

        // and writing the game files
        let ex = queue::submit(&jobs, &root, "export", object(json!({"facing": "E", "action": "walk"})), None).unwrap();
        assert!(mine(&ex) && !draws(&ex), "an export task is the app's");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 1);
        let ex = queue::list(&jobs).into_iter().find(|t| t["id"] == ex["id"]).unwrap();
        assert_eq!(ex["status"], "done", "{ex}");
        assert_eq!(status(&root, "export:E/walk"), "done");
        for file in ["24f/walk_E_24f.png", "24f/walk_E_24f.json", "24f/walk_E_24f_preview.gif", "24f/walk_E_24f.aseprite", "24f/frames/walk_E_24f_023.png"] {
            assert!(root.join("06_export/E/walk").join(file).is_file(), "{file}");
        }
        assert!(root.join("06_export/E/.walk.png.receipt").is_file() && root.join("06_export/E/.walk.aseprite.receipt").is_file());

        // reading a clip's frames with ffmpeg (a made-up clip from the extract golden)
        let clip = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/sw-gen/tests/golden/extract/clips/tagged709.mp4");
        let x = queue::submit(&jobs, &root, "extract", object(json!({"video": clip.display().to_string(), "facing": "N", "action": "wave"})), None).unwrap();
        assert!(mine(&x) && !draws(&x), "an extract task is the app's when ffmpeg is there");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 1);
        let x = queue::list(&jobs).into_iter().find(|t| t["id"] == x["id"]).unwrap();
        assert_eq!((&x["status"], &x["result"]["frame_count"]), (&json!("done"), &json!(10)), "{x}");
        assert_eq!(status(&root, "extract:N/wave"), "warn", "the made-up clip barely moves: frozen");
        assert!(root.join("03_actions/N/wave/extracted/00009.png").is_file() && root.join("03_actions/N/wave/contact_sheet.png").is_file());

        // mirroring the pixelized walk to W, and a sway with nothing to sway (no facings, no approved anchor)
        let m = queue::submit(&jobs, &root, "mirror", object(json!({"facing": "W", "action": "walk"})), None).unwrap();
        let w = queue::submit(&jobs, &root, "sway", object(json!({})), None).unwrap();
        assert!(mine(&m) && !draws(&m) && mine(&w) && !draws(&w), "mirror and sway tasks are the app's");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 2);
        let tasks = queue::list(&jobs);
        let find = |id: &Value| tasks.iter().find(|t| &t["id"] == id).unwrap().clone();
        let (m, w) = (find(&m["id"]), find(&w["id"]));
        assert_eq!(m["status"], "done", "{m}");
        assert_eq!(status(&root, "action:W/walk"), "review", "a mirror waits for the person to look at it");
        assert!(root.join("04_pixel/W/walk/24f/frames/023.png").is_file());
        assert_eq!((&w["status"], &w["error"]), (&json!("failed"), &json!("nothing to sway: approve the anchor (or generate facings) first")));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    /// The flow golden's plain case (a knight moved by a made-up walker motion), run from the queue, then checked
    /// A painted job's clip is pixelized here too (full colour, no palette, a 4x cell), and exports.
    #[test]
    fn a_painted_pixelize_task_runs_in_the_app_and_exports() {
        let jobs = std::env::temp_dir().join(format!("sw-work-painted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&jobs);
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() { copy(&p, &to.join(p.file_name().unwrap())) } else { std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap(); }
            }
        }
        copy(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/sw-gen/tests/golden/pixelize/painted"), &jobs);
        let root = jobs.join("hero").join("painted");
        let px = queue::submit(&jobs, &root, "pixelize", object(json!({"facing": "E", "action": "walk"})), None).unwrap();
        let ex = queue::submit(&jobs, &root, "export", object(json!({"facing": "E", "action": "walk"})), None).unwrap();
        assert!(mine(&px) && !draws(&px) && mine(&ex), "a painted pixelize task is the app's");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 2);
        let tasks = queue::list(&jobs);
        for id in [&px["id"], &ex["id"]] {
            let t = tasks.iter().find(|t| &t["id"] == id).unwrap();
            assert_eq!(t["status"], "done", "{t}");
        }
        let report: Value = serde_json::from_str(&std::fs::read_to_string(root.join("04_pixel/E/walk/pixel_report.json")).unwrap()).unwrap();
        assert_eq!((&report["style"], &report["cell"], &report["palette"]), (&json!("painted"), &json!(256), &json!([])));
        assert!(!root.join("04_pixel/E/walk/3f/indices.npy").exists(), "a full-colour clip keeps no palette indices");
        assert_eq!(status(&root, "export:E/walk"), "done");
        assert!(root.join("06_export/E/walk/6f/walk_E_6f.png").is_file());
        let _ = std::fs::remove_dir_all(&jobs);
    }

    /// A bridge pose is the app's to draw (an image-method one even without ffmpeg); what Python's queue refuses is
    /// refused here with its words, before anything is sent.
    #[test]
    fn a_bridge_task_is_drawn_here() {
        let (jobs, root) = made_up("bridge", json!({"inputs": {"asset_type": "character", "description": "a guard", "style": "oil"}, "stages": {}, "provenance": []}));
        let at = |n: &str| root.join(n).display().to_string();
        let image = queue::submit(&jobs, &root, "bridge", object(json!({"facing": "E", "action": "walk", "a": at("a.png"), "b": at("b.png"), "method": "image"})), None).unwrap();
        let short = queue::submit(&jobs, &root, "bridge", object(json!({"facing": "E", "action": "walk", "a": at("a.png")})), None).unwrap();
        assert!(mine(&image) && draws(&image) && image["resource"] == "gpu");
        let stages = stages(PathBuf::from("no-home"), "http://127.0.0.1:9".into());
        worker::acquire(&jobs, false).unwrap();
        for _ in 0..2 {
            worker::run_one_of(&jobs, &stages, &|t: &Value| t["stage"] == "bridge").unwrap().unwrap();
        }
        worker::release(&jobs);
        let find = |id: &Value| queue::list(&jobs).into_iter().find(|t| &t["id"] == id).unwrap();
        let (image, short) = (find(&image["id"]), find(&short["id"]));
        assert_eq!((&short["status"], &short["error"]), (&json!("failed"), &json!("missing args ['b']")));
        assert_eq!((&image["status"], &image["error"]), (&json!("failed"), &json!("unknown style 'oil'; known: pixel, painted, anime, comic")));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    /// A prop's views for a sprite stack are the app's to draw; what Python refuses for good is refused here with its
    /// words, before anything is sent.
    #[test]
    fn an_ortho_task_is_drawn_here() {
        let approved = json!({"anchor": {"status": "approved", "time": "2026-01-01T00:00:00"}});
        let (jobs, root) = made_up("ortho", json!({"inputs": {"asset_type": "prop", "description": "a crate", "style": "oil"}, "stages": approved, "provenance": []}));
        let oil = queue::submit(&jobs, &root, "ortho", object(json!({"seed": 1})), None).unwrap();
        assert!(mine(&oil) && draws(&oil) && oil["resource"] == "gpu");
        let stages = stages(PathBuf::from("no-home"), "http://127.0.0.1:9".into());
        worker::acquire(&jobs, false).unwrap();
        worker::run_one_of(&jobs, &stages, &|t: &Value| t["stage"] == "ortho").unwrap().unwrap();
        worker::release(&jobs);
        let oil = queue::list(&jobs).into_iter().find(|t| t["id"] == oil["id"]).unwrap();
        assert_eq!((&oil["status"], &oil["error"]), (&json!("failed"), &json!("unknown style 'oil'; known: pixel, painted, anime, comic")));
        assert!(!root.join("02_ortho").exists(), "nothing is made before the style is checked");
        std::fs::remove_dir_all(jobs).unwrap();
    }

    /// Building a sprite stack runs here on the processor; what Python refuses is refused with its words, and a
    /// walk-through stand point is kept on the job first, as Python's queue does.
    #[test]
    fn a_stack_task_is_built_here() {
        let (jobs, root) = made_up("stack", json!({"character": "made_up", "inputs": {"asset_type": "prop", "description": "a crate"}, "stages": {}, "provenance": []}));
        let t = queue::submit(&jobs, &root, "stack", object(json!({"height": 12, "front": {"x": 0.5, "z": 0.25}})), None).unwrap();
        assert!(mine(&t) && !draws(&t) && t["resource"] == "cpu");
        let stages = stages(PathBuf::from("no-home"), "http://127.0.0.1:9".into());
        worker::acquire(&jobs, false).unwrap();
        worker::run_one_of(&jobs, &stages, &|t: &Value| t["stage"] == "stack").unwrap().unwrap();
        worker::release(&jobs);
        let t = queue::list(&jobs).into_iter().find(|x| x["id"] == t["id"]).unwrap();
        assert_eq!((&t["status"], &t["error"]), (&json!("failed"), &json!("no 3D model yet: run the 3D model step first")));
        let meta: Value = serde_json::from_str(&std::fs::read_to_string(root.join("job.json")).unwrap()).unwrap();
        assert_eq!(meta["inputs"]["stack_front"], json!({"x": 0.5, "z": 0.25}));
        assert!(!root.join("06_export/stack").exists());
        std::fs::remove_dir_all(jobs).unwrap();
    }

    /// A PNG character sheet is the app's to import (a sheet in another format is left to the Python worker); what
    /// Python refuses is refused here with its words, before anything is sent.
    #[test]
    fn a_sheet_task_is_imported_here() {
        let (jobs, root) = made_up("sheet", json!({"inputs": {"asset_type": "character", "description": "a guard"}, "stages": {}, "provenance": []}));
        let png = root.join("sheet.png");
        sw_gen::still::write_rgb(&png, 4, 2, &[9; 24]).unwrap();
        std::fs::write(root.join("sheet.jpg"), b"\xff\xd8\xff\xe0 not a png").unwrap();
        let path = |p: &Path| p.display().to_string();
        let no_front = queue::submit(&jobs, &root, "sheet", object(json!({"image": path(&png), "views": ["E", "N"]})), None).unwrap();
        let no_views = queue::submit(&jobs, &root, "sheet", object(json!({"image": path(&png)})), None).unwrap();
        let jpeg = queue::submit(&jobs, &root, "sheet", object(json!({"image": path(&root.join("sheet.jpg")), "views": ["S"]})), None).unwrap();
        assert!(mine(&no_front) && draws(&no_front) && no_front["resource"] == "gpu");
        assert!(!mine(&jpeg), "a sheet that is not a PNG waits for the Python worker");
        let stages = stages(PathBuf::from("no-home"), "http://127.0.0.1:9".into());
        worker::acquire(&jobs, false).unwrap();
        for _ in 0..2 {
            worker::run_one_of(&jobs, &stages, &|t: &Value| t["stage"] == "sheet" && mine(t)).unwrap().unwrap();
        }
        worker::release(&jobs);
        let find = |id: &Value| queue::list(&jobs).into_iter().find(|t| &t["id"] == id).unwrap();
        let (no_front, no_views, jpeg) = (find(&no_front["id"]), find(&no_views["id"]), find(&jpeg["id"]));
        assert_eq!((&no_front["status"], &no_front["error"]), (&json!("failed"), &json!("one of the views must be the front (S): it becomes the anchor")));
        assert_eq!((&no_views["status"], &no_views["error"]), (&json!("failed"), &json!("missing args ['views']")));
        assert_eq!(jpeg["status"], "queued");
        assert!(!root.join("01_anchor/sheet").exists(), "nothing is made before the views are checked");
        std::fs::remove_dir_all(jobs).unwrap();
    }

    /// A library motion carried onto a facing on ComfyUI (TARA) is the app's to draw; an unknown motion is refused
    /// for good, with Python's words, before anything is sent.
    #[test]
    fn a_transfer_task_is_drawn_here() {
        let jobs = std::env::temp_dir().join(format!("sw-work-transfer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&jobs);
        let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/sw-gen/tests/golden/actions/flow_plain/assets");
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() { copy(&p, &to.join(p.file_name().unwrap())) } else { std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap(); }
            }
        }
        copy(&golden, &jobs);
        let root = jobs.join("hero").join("plain");
        let chain = queue::submit_action_pipeline(&jobs, &root, "E", "walk", None, &object(json!({"motion": "nope", "seed": 3}))).unwrap();
        assert_eq!(chain.iter().map(|t| t["stage"].as_str().unwrap()).collect::<Vec<_>>(), ["transfer", "select", "pixelize", "qa", "export"]);
        let t = &chain[0];
        assert!(draws(t) && t["resource"] == "gpu" && mine(t) == sw_gen::video::ffmpeg_version().is_some());
        let stages = stages(PathBuf::from("no-home"), "http://127.0.0.1:9".into());
        worker::acquire(&jobs, false).unwrap();
        let ran = worker::run_one_of(&jobs, &stages, &|t: &Value| t["stage"] == "transfer");
        worker::release(&jobs);
        assert!(ran.unwrap().is_some());
        let t = queue::list(&jobs).into_iter().find(|x| x["id"] == chain[0]["id"]).unwrap();
        assert_eq!((&t["status"], &t["error"]), (&json!("failed"), &json!("\"no motion 'nope' in the library\"")));
        std::fs::remove_dir_all(jobs).unwrap();
    }

    /// and exported: export used to leave flow frames to Python.
    #[test]
    fn a_flow_task_moves_the_facing_and_its_frames_export() {
        let jobs = std::env::temp_dir().join(format!("sw-work-flow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&jobs);
        let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../crates/sw-gen/tests/golden/actions/flow_plain/assets");
        fn copy(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for e in std::fs::read_dir(from).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() { copy(&p, &to.join(p.file_name().unwrap())) } else { std::fs::copy(&p, to.join(p.file_name().unwrap())).unwrap(); }
            }
        }
        copy(&golden, &jobs);
        let root = jobs.join("hero").join("plain");
        let missing = queue::submit(&jobs, &root, "flow", object(json!({"facing": "E", "action": "walk", "motion": "nope"})), None).unwrap();
        let f = queue::submit(&jobs, &root, "flow", object(json!({"facing": "E", "action": "walk", "motion": "walk_e"})), None).unwrap();
        assert!(mine(&f) && !draws(&f), "a flow task is the app's when ffmpeg is there");
        assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 2);
        let tasks = queue::list(&jobs);
        let find = |id: &Value| tasks.iter().find(|t| &t["id"] == id).unwrap().clone();
        let (missing, f) = (find(&missing["id"]), find(&f["id"]));
        assert_eq!((&missing["status"], &missing["error"]), (&json!("failed"), &json!("no motion 'nope' in the library")));
        assert_eq!(f["status"], "done", "{f}");
        assert_eq!(status(&root, "action:E/walk"), "review", "flow frames wait for the person to look at them");
        assert_eq!(f["result"]["sets"]["24"]["frames"], 23, "a looped walk drops its seam frame: {f}");
        assert!(root.join("04_pixel/E/walk/24f/frames/022.png").is_file(), "the 24-frame set");
        assert!(root.join("manifest.json").is_file(), "the manifest, rebuilt after flow");
        for stage in ["qa", "export"] {
            let t = queue::submit(&jobs, &root, stage, object(json!({"facing": "E", "action": "walk"})), None).unwrap();
            assert!(mine(&t), "{stage} takes flow frames");
            assert_eq!(run_mine(&jobs, PathBuf::from("no-home"), "http://127.0.0.1:9".into()).unwrap(), 1);
            let t = queue::list(&jobs).into_iter().find(|x| x["id"] == t["id"]).unwrap();
            assert_eq!(t["status"], "done", "{t}");
        }
        assert!(root.join("06_export/E/walk/24f/walk_E_24f.png").is_file());
        std::fs::remove_dir_all(jobs).unwrap();
    }

    #[test]
    fn the_guides_approval_step_approves_then_queues_and_only_when_it_is_the_next_step() {
        let (jobs, root) = made_up("guide", json!({"inputs": {"asset_type": "character", "description": "a guard", "guide": true},
            "stages": {"anchor": {"status": "review"}}, "provenance": []}));
        std::fs::create_dir_all(root.join("01_anchor")).unwrap();
        std::fs::write(root.join("01_anchor/anchor.png"), b"x").unwrap();
        let done = approve_and_run(&jobs, &root).unwrap();
        assert_eq!((&done["approved"], &done["task"]["stage"]), (&json!("anchor"), &json!("facings")));
        assert_eq!(status(&root, "anchor"), "approved");
        // the job is now busy drawing: there is nothing to approve
        assert_eq!(approve_and_run(&jobs, &root).unwrap_err(), "the next step of this job is not an approval");
        assert_eq!(queue::list(&jobs).len(), 1);
        std::fs::remove_dir_all(jobs).unwrap();
    }
}
