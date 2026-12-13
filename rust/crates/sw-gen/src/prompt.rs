//! Prompt text for the anchor (port of `prompts/builder.py` and `prompts/styles.py`, anchor part).
//! The wording was measured on the real models (DECISIONS.md); it must stay equal to Python's.

use serde_json::{json, Value};

use crate::profile::Profile;

const VIEW_S: &str = "front view, facing the viewer";
pub const KEY_BACKGROUND: &str = "Background is one perfectly flat solid pure green #00FF00: uniform, no floor, no shadow, no gradient, no texture, no text.";
const FRAMING: &str = "The character is centered and occupies about 45 percent of the image height, with wide empty margins on all sides; nothing within the outer quarter of the frame.";

pub const CARDINALS: [&str; 4] = ["S", "E", "N", "W"];
pub const DIAGONALS: [&str; 4] = ["SE", "NE", "NW", "SW"];

/// What the viewer sees; E and W are screen right and left. Diagonals use words, not angles (rule 4).
pub fn view(facing: &str) -> &'static str {
    match facing {
        "S" => VIEW_S,
        "N" => "back view, facing directly away from the viewer",
        "E" => "side view (profile), facing screen right",
        "W" => "side view (profile), facing screen left",
        "NE" => "mostly back, plus right side: three-quarter back view turned toward screen right",
        "NW" => "mostly back, plus left side: three-quarter back view turned toward screen left",
        "SE" => "mostly front, plus right side: three-quarter front view turned toward screen right",
        "SW" => "mostly front, plus left side: three-quarter front view turned toward screen left",
        _ => "",
    }
}

/// The view's words under this camera: a raised one (top-down, isometric) is said again for every turned view.
fn view_words(facing: &str, raised: bool) -> String {
    if raised && facing != "S" { format!("{}, still seen from the same high camera above, looking down on the top of the head", view(facing)) } else { view(facing).to_string() }
}

/// The cardinal a diagonal is drawn from when it gets one picture ("nearest", the default).
pub fn diagonal_nearest(facing: &str) -> &'static str {
    if facing.starts_with('N') { "N" } else { "S" }
}

/// The extra pictures a diagonal gets in "multi" mode, after the anchor.
pub fn diagonal_refs(facing: &str) -> &'static [&'static str] {
    match facing {
        "NE" => &["N", "E"],
        "NW" => &["N", "W"],
        "SE" => &["E"],
        "SW" => &["W"],
        _ => &[],
    }
}

/// How a style is named inside a sentence ("... pixel-art style and outline").
fn noun(style_name: &str) -> Result<&'static str, String> {
    style(style_name)?;
    Ok(match style_name {
        "painted" => "hand-painted",
        "anime" => "anime cel-shaded",
        "comic" => "comic ink",
        _ => "pixel-art",
    })
}

/// Python's `styles.get()["look"]`.
fn look(style_name: &str) -> Result<&'static str, String> {
    style(style_name)?;
    Ok(match style_name {
        "painted" => "hand-painted look",
        "anime" => "anime cel-shaded look",
        "comic" => "comic ink look",
        _ => "chunky pixel-art look",
    })
}

/// Python's `builder.ACTIONS` and `ANIMAL_ACTIONS` (by `actions_for`): per action, whether it loops, the transition
/// pose (none for idle), the motion and the sound. Order kept: the refusal lists the names sorted.
pub fn actions_for(asset_type: Option<&str>) -> Value {
    if asset_type == Some("animal") {
        return json!({
            "idle": {"cyclic": true, "transition": null,
                     "motion": "stands on all four legs breathing gently, tail swaying slowly, ears twitching",
                     "sound": "Soft breathing."},
            "walk": {"cyclic": true,
                     "transition": "just beginning to walk in place on all four legs: one front paw lifted slightly",
                     "motion": "walks in place on all four legs: the legs move in diagonal pairs, front left with back right, then front right with back left, body level, tail swaying",
                     "sound": "Soft padded paw steps."},
            "run": {"cyclic": true,
                    "transition": "just beginning to gallop in place: front paws lifted slightly, body leaning forward",
                    "motion": "gallops in place on all four legs: front legs reach out together, back legs push together, the back flexing, ears back",
                    "sound": "Quick padded paw steps."},
            "pounce": {"cyclic": false, "transition": "crouching slightly on all four legs, ready to spring",
                       "motion": "crouches low, springs forward a short way with front paws raised, and lands back in place",
                       "sound": "A quick rustle and a soft landing."},
            "sit": {"cyclic": false, "transition": "just beginning to sit: hindquarters lowering slightly",
                    "motion": "lowers its hindquarters and sits down, front legs straight, tail curling around its paws",
                    "sound": "A soft rustle."},
            "sleep": {"cyclic": true, "transition": "lying curled up on the ground with eyes closed",
                      "motion": "lies curled up asleep, breathing slowly, the body gently rising and falling",
                      "sound": "Slow, soft breathing."},
            "jump": {"cyclic": false, "transition": "crouching slightly on all four legs, ready to leap",
                     "motion": "crouches and leaps straight up on all fours, then lands back on the same spot",
                     "sound": "A soft push-off and a light landing."},
        });
    }
    json!({
        "idle": {"cyclic": true, "transition": null,
                 "motion": "breathes gently while standing still, with a small up-and-down body bob",
                 "sound": "Near silence with soft breathing."},
        "walk": {"cyclic": true,
                 "transition": "just beginning to march in place: one foot lifted slightly off the ground, arms barely moving",
                 "motion": "marches in place: left foot up, right foot up, steady rhythm, arms swinging a little",
                 "sound": "Soft footstep taps in a steady rhythm."},
        "run": {"cyclic": true,
                "transition": "just beginning to run in place: one knee lifted slightly, leaning forward a little",
                "motion": "runs in place with quick high-knee strides and pumping arms",
                "sound": "Quick light footstep taps."},
        "attack": {"cyclic": false,
                   "transition": "just beginning an attack: weapon or fists raised slightly from the idle pose",
                   "motion": "makes one forward strike and then returns to the starting pose",
                   "sound": "A short swoosh and a soft impact."},
        "jump": {"cyclic": false,
                 "transition": "just beginning to jump: knees bent slightly, arms drawn back a little",
                 "motion": "crouches, jumps straight up in place and lands back on the same spot",
                 "sound": "A soft push-off and a light landing thud."},
    })
}

/// Python's `builder.HOLD`: how the character keeps its facing during a clip.
fn hold(facing: &str) -> Option<&'static str> {
    Some(match facing {
        "S" => "keeps facing the viewer",
        "N" => "keeps its back to the viewer",
        "E" => "keeps facing screen right in side view",
        "W" => "keeps facing screen left in side view",
        "SE" => "keeps the three-quarter front view toward screen right",
        "SW" => "keeps the three-quarter front view toward screen left",
        "NE" => "keeps the three-quarter back view toward screen right",
        "NW" => "keeps the three-quarter back view toward screen left",
        _ => return None,
    })
}

/// Python's `str(KeyError(key))`.
fn key_error(key: &str) -> String {
    crate::timeline::py_repr(key)
}

/// Python's `str(value)` inside an f-string.
fn py_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        other => sw_job::pyjson::dumps(other, None),
    }
}

fn spec_text(spec: &Value, key: &str) -> Result<String, String> {
    spec.get(key).map(py_text).ok_or_else(|| key_error(key))
}

/// Python's `builder.transition`: the image-edit prompt for the pose that becomes the clip's first frame (rule 5).
pub fn transition(facing: &str, spec: &Value, style_name: &str) -> Result<String, String> {
    let view = Some(view(facing)).filter(|v| !v.is_empty()).ok_or_else(|| key_error(facing))?;
    Ok(format!("<Picture 1> shows the character, {view}, in its idle pose. Draw this exact character in the same facing, {}. \
        This is only a small step away from the idle pose, not the extreme pose. Keep the identical outfit, colors, proportions, size, \
        {} style and outline. Same camera angle, scale and position in the frame as <Picture 1>. {FRAMING} {KEY_BACKGROUND}", spec_text(spec, "transition")?, noun(style_name)?))
}

/// Python's `builder.outfit_line`: what a fitted top layer hides, said in the clip's prompt.
pub fn outfit_line(top: &str, under: &[String]) -> String {
    if top.is_empty() || under.is_empty() {
        return String::new();
    }
    let names = match under {
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        [] => unreachable!(),
    };
    let last_word = top.split_whitespace().last().unwrap_or(top);
    format!("Under the {top} the character keeps wearing {names}, unchanged wherever the {last_word} moves aside or does not cover them.")
}

/// Python's `builder.action_video`: the H3 prompt, FL2VA when `last_frame`, else I2VA.
pub fn action_video(facing: &str, seconds: f64, last_frame: bool, spec: &Value, outfit: &str, style_name: &str) -> Result<String, String> {
    let (head, end) = if last_frame {
        (format!("How the reference pictures align with the target video \u{2014} Picture 1 (from Shot 1) aligns with the 0.00-second mark \
            of the target video; Picture 2 (from Shot 1) aligns with the {seconds:.2}-second mark of the target video."),
         " At the end of the shot it settles into the pose and position established by Picture 2.")
    } else {
        ("For the target video, at 0.00 seconds into the target video, <Picture 1> (from [Shot 1]) is fully referenced.".to_string(), "")
    };
    let noun = noun(style_name)?;
    let motion = spec_text(spec, "motion")?;
    let outfit = if outfit.is_empty() { String::new() } else { format!("{outfit} ") };
    let hold = hold(facing).ok_or_else(|| key_error(facing))?;
    let look = look(style_name)?;
    let body = format!("[Shot 1] 2D {noun} game sprite with a locked camera: no zoom, no pan, the same camera height and angle as Picture 1. \
        The character begins in the pose and position established by Picture 1, pinned to the center of the frame, and {motion}. {outfit}\
        It {hold}; it must not turn or move across the screen. The flat #00FF00 background stays unchanged for the whole shot, and the \
        {look} stays the same.{end}");
    Ok(format!("{head}\n\nintegrated_multimodal_description: {body}\n\noverall_soundscape: {}\n\nnon_diegetic_music: None.", spec_text(spec, "sound")?))
}

/// Python's `builder.bridge_video`: the FL2VA prompt for a short clip from Picture 1's pose to Picture 2's.
pub fn bridge_video(seconds: f64, style_name: &str) -> Result<String, String> {
    Ok(format!("How the reference pictures align with the target video \u{2014} Picture 1 (from Shot 1) aligns with the \
        0.00-second mark of the target video; Picture 2 (from Shot 1) aligns with the {seconds:.2}-second mark \
        of the target video.\n\nintegrated_multimodal_description: [Shot 1] 2D {} game sprite with a \
        locked camera: no zoom, no pan. The character begins in the pose and position established by Picture 1, \
        pinned to the center of the frame, and moves smoothly and evenly into the pose established by Picture 2. \
        It keeps the same facing and must not move across the screen. The flat #00FF00 background stays \
        unchanged for the whole shot.\n\noverall_soundscape: Near silence.\n\nnon_diegetic_music: None.", noun(style_name)?))
}

/// `builder.bridge`: the image-edit in-between (the `bridge_frame` slot). Measured in Python: it copies Picture 2's
/// pose rather than interpolating, so the video bridge is the default.
pub fn bridge(style_name: &str) -> Result<String, String> {
    Ok(format!("<Picture 1> and <Picture 2> show the same character in two poses with the same facing. \
        Draw the single in-between pose exactly halfway between them. Keep the identical outfit, colors, \
        proportions, size, {} style and outline, same scale and same position in the frame. {FRAMING} {KEY_BACKGROUND}", noun(style_name)?))
}

/// `builder.motion_transfer`: the TARA prompt (author's motion_transfer structure), identity from <Picture 1>,
/// motion from <Video 1>.
pub fn motion_transfer() -> &'static str {
    "motion_transfer:\nsubject_definitions:\n<Subject 1> is the pixel-art game character in <Picture 1>; \
     preserve its identity, colors, outfit, proportions and chunky pixel-art style.\nsummary:\n\
     [video generation + reference] Transfer the performance of <Video 1> to <Subject 1>, preserving the \
     action order, timing and the locked camera of the guide.\nretention_analysis:\n<Subject 1>: preserve \
     the reference identity and pixel-art look throughout the clip. Keep the guide's flat #00FF00 \
     background and framing. The guide figure is a plain grey mannequin; never copy its grey look.\n\
     detailed_description:\n[Shot 1] <Subject 1> follows the guide's motion, poses and body movement in \
     order and at matching times, pinned to the center of the frame at the same size as the guide figure. \
     Do not copy <Picture 1>'s still pose as the motion.\noverall_soundscape:\nSoft footstep taps.\n\
     non_diegetic_music:\nNone."
}

/// The edit prompt for one facing. <Picture 1> shows facing `first` (the anchor when S); `refs` are
/// the facings shown in <Picture 2..n>; `note` is the person's extra detail for this view.
pub fn facing(target: &str, refs: &[&str], first: &str, note: &str, raised: bool, style_name: &str) -> Result<String, String> {
    let mut parts = vec![format!("<Picture 1> shows the character, {}.", view_words(first, raised))];
    for (i, f) in refs.iter().enumerate() {
        parts.push(format!("<Picture {}> shows the same character, {}.", i + 2, view_words(f, raised)));
    }
    let note = note.trim();
    let detail = if note.is_empty() { String::new() } else { format!("{}. ", note.trim_end_matches('.')) };
    parts.push(format!("Draw this exact character again, {}, in the same relaxed idle pose. Keep the identical outfit, colors, proportions, size, {} style and outline as <Picture 1>. {detail}Same camera angle, scale and position in the frame as <Picture 1>. {FRAMING} {KEY_BACKGROUND}",
        view_words(target, raised), noun(style_name)?));
    Ok(parts.join(" "))
}

/// name -> the look sentence; `None` = pixel art, whose wording depends on the projection.
pub const STYLES: [(&str, Option<&str>); 4] = [
    ("pixel", None),
    ("painted", Some("Hand-painted 2D game art with soft painterly brushwork, visible brush texture, rich shading and a clean readable silhouette.")),
    ("anime", Some("Anime cel-shaded 2D game art with clean dark line art, flat cel shading with one shadow tone and bright saturated colours.")),
    ("comic", Some("Comic book ink 2D game art with bold black ink outlines, hatched shadows and flat colour fills.")),
];

/// (asset type, subject, idle pose with `{view}`), sorted by name as Python lists them in its refusal.
pub const ASSET_TYPES: [(&str, &str, &str); 7] = [
    ("animal", "Full-body video game animal sprite, a four-legged animal", "Standing on all four legs in a relaxed stance, {view}, all four legs and the tail visible."),
    ("base_body", "Full-body video game character sprite, a plain base body for an equipment system", "Standing in a relaxed idle pose, {view}, arms slightly away from the body, feet slightly apart."),
    ("character", "Full-body video game character sprite", "Standing in a relaxed idle pose, {view}, arms at sides, feet slightly apart."),
    ("creature", "Full-body video game creature sprite", "Standing in a neutral idle stance, {view}, all limbs visible."),
    ("effect", "Game visual effect sprite", "{view}"),
    ("item", "Single video game equipment item sprite, shown on its own and not worn by anyone", "Upright, {view}, shaped as if worn by an invisible body, the whole item visible."),
    ("prop", "Single video game prop sprite", "Resting upright on its base, {view}, the whole object visible."),
];

fn pixel_look(projection: &str) -> &'static str {
    match projection {
        "topdown_34" => "Chunky retro pixel-art style for a top-down RPG, large visible square pixels, bold dark outline, flat cel shading, limited palette.",
        "iso_2to1" => "Chunky retro pixel-art style for a tactics game seen from above, large visible square pixels, bold dark outline, flat cel shading, limited palette.",
        _ => "Chunky retro pixel-art style with large visible square pixels, bold dark outline, flat cel shading, limited palette.",
    }
}

fn camera(projection: &str) -> &'static str {
    match projection {
        "topdown_34" => "The camera is high above, tilted down about 45 degrees like a classic top-down RPG: we look down onto the top of the head and the shoulders, the body is foreshortened and the feet tuck under it. Only the camera is raised: the chest and face point straight down the screen toward us, both shoulders equally visible, not turned left or right.",
        "iso_2to1" => "The camera is above, tilted down about 30 degrees like a tactics game: we see the top of the head and shoulders and the body is slightly foreshortened. Only the camera is raised: the chest and face point straight down the screen toward us, both shoulders equally visible, not turned left or right.",
        _ => "",
    }
}

/// The look sentence of a style, or the refusal Python gives for a name it does not know.
pub fn style(name: &str) -> Result<Option<&'static str>, String> {
    STYLES.iter().find(|(n, _)| *n == name).map(|(_, look)| *look)
        .ok_or_else(|| format!("unknown style '{name}'; known: {}", STYLES.map(|(n, _)| n).join(", ")))
}

pub fn asset(asset_type: &str) -> Result<(&'static str, &'static str), String> {
    ASSET_TYPES.iter().find(|(n, _, _)| *n == asset_type).map(|(_, subject, pose)| (*subject, *pose))
        .ok_or_else(|| format!("unknown asset type '{asset_type}'; known: [{}]", ASSET_TYPES.map(|(n, _, _)| format!("'{n}'")).join(", ")))
}

fn style_text(profile: &Profile, style_name: &str) -> Result<String, String> {
    let look = style(style_name)?.unwrap_or_else(|| pixel_look(&profile.projection));
    Ok(format!("{look} {}", camera(&profile.projection)).trim().to_string())
}

fn subject(description: &str) -> &str {
    description.trim().trim_end_matches('.')
}

/// The text-to-image prompt of an anchor that faces the viewer.
pub fn anchor(description: &str, profile: &Profile, style_name: &str, asset_type: &str) -> Result<String, String> {
    let (what, pose) = asset(asset_type)?;
    Ok(format!("{what}: {}. {} {} {FRAMING} {KEY_BACKGROUND}", subject(description), pose.replace("{view}", VIEW_S), style_text(profile, style_name)?))
}

/// An equipment item drawn on its own.
pub fn item_anchor(description: &str, profile: &Profile, style_name: &str) -> Result<String, String> {
    Ok(format!("Single game inventory item sprite, shown on its own: {}. Show the complete object. If no view is specified, show it from the front. No person, hands or mannequin. {} Center it with wide empty margins. {KEY_BACKGROUND}",
        subject(description), style_text(profile, style_name)?))
}

/// `stack.stage.VIEWS`: the three views drawn for a sprite stack, and how each is asked for.
pub const ORTHO_VIEWS: [(&str, &str); 3] = [
    ("back", "a flat orthographic back view, seen straight from behind with no perspective"),
    ("right", "a flat orthographic side view of its right side, seen exactly side-on with no perspective; the front of the object points to the LEFT edge of the image"),
    ("top", "a flat orthographic top-down plan view, looking straight down from directly above with no perspective; the front of the object points to the BOTTOM edge of the image"),
];

/// `stack.stage.ortho_prompt`: one orthographic view of the prop in the anchor (`view` is one of `ORTHO_VIEWS`).
pub fn ortho(view: &str) -> String {
    let how = ORTHO_VIEWS.iter().find(|(v, _)| *v == view).map_or("", |(_, h)| h);
    format!("<Picture 1> shows a game prop seen straight from the front. Draw this exact same object as {how}. Keep the identical shape, \
             proportions, colours, pixel-art style, outline and scale as <Picture 1>; it is one rigid object. {FRAMING} {KEY_BACKGROUND}")
}
