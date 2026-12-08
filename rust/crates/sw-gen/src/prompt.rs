//! Prompt text for the anchor (port of `prompts/builder.py` and `prompts/styles.py`, anchor part).
//! The wording was measured on the real models (DECISIONS.md); it must stay equal to Python's.

use crate::profile::Profile;

const VIEW_S: &str = "front view, facing the viewer";
pub const KEY_BACKGROUND: &str = "Background is one perfectly flat solid pure green #00FF00: uniform, no floor, no shadow, no gradient, no texture, no text.";
const FRAMING: &str = "The character is centered and occupies about 45 percent of the image height, with wide empty margins on all sides; nothing within the outer quarter of the frame.";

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
