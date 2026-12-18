use crate::{Result, frame};
use serde_json::Value;

pub fn identifier(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub fn inspect(source: &str) -> Result<Value> {
    parse(source, false)
}

pub fn validate_write(source: &str) -> Result<Value> {
    parse(source, true)
}

/// Read the literal without evaluating the TypeScript.
fn parse(source: &str, writing: bool) -> Result<Value> {
    let source = source.trim().strip_suffix(';').unwrap_or(source.trim());
    let json = source
        .strip_prefix("export default defineSprite(")
        .and_then(|text| text.trim_end().strip_suffix(')'))
        .ok_or("expected export default defineSprite(<JSON object>)")?;
    let mut document: Value = serde_json::from_str(json)
        .map_err(|error| format!("invalid sprite source JSON: {error}"))?;
    if document.as_object().is_none_or(|doc| doc.len() != 3) {
        return Err("expected sprite source fields id, sprite and animations".into());
    }
    let id = document["id"]
        .as_str()
        .filter(|id| identifier(id))
        .ok_or("sprite source id must start with a letter and use at most 64 letters, digits, hyphens or underscores")?;
    let sprite = document["sprite"]
        .as_object()
        .ok_or("sprite source sprite must be an object")?;
    if sprite
        .get("id")
        .is_some_and(|value| value.as_str() != Some(id))
    {
        return Err("sprite.id must match the document id".into());
    }
    if writing
        && sprite
            .get("edge")
            .is_some_and(|edge| !frame::valid_edge(edge))
    {
        return Err(frame::EDGE_REQUIREMENTS.into());
    }
    let animations = document["animations"]
        .as_object_mut()
        .ok_or("sprite source animations must be an object")?;
    for (clip, animation) in animations {
        if !identifier(clip) {
            return Err(format!("invalid animation clip id {clip:?}").into());
        }
        let hit = animation.get("hit");
        let rig = animation["source"].as_str();
        if animation.as_object().is_none_or(|clip| clip.len() != 6)
            || !animation["label"].is_string()
            || animation["n"]
                .as_u64()
                .is_none_or(|n| !(1..=120).contains(&n))
            || !animation["loop"].is_boolean()
            || !hit.is_some_and(|value| {
                value.is_null() || value.as_i64().is_some_and(|n| i32::try_from(n).is_ok())
            })
            || rig.is_none_or(|text| {
                text.trim().is_empty() || text.len() > 256 << 10 || text.contains('\0')
            })
            || !animation["edits"].is_object()
        {
            return Err(format!(
                "animation {clip:?} needs label, n (1 to 120 frames), loop, hit (null or a frame index), source (a TypeScript module of at most 256 KiB), and edits"
            )
            .into());
        }
        if let Some(edits) = animation["edits"].as_object_mut()
            && edits.remove("box").is_some()
            && writing
        {
            return Err(format!("animation {clip:?} has an obsolete edits.box. Use sprite.edge to set the frame for all clips").into());
        }
    }
    Ok(document)
}
