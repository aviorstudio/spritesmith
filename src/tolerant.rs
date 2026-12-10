//! Everything that interprets answers whose exact shape is not final: the image-pipeline routes and the manual.
//! Adjust here when those responses settle; nothing else parses them.
//!
//! Assumptions, all tolerant of variation:
//! - an answer is `image/png`, `application/zip`, JSON, `multipart/*` or text;
//! - JSON may embed PNGs as base64 strings (optionally `data:image/png;base64,`) at any depth; each is saved to a
//!   file and replaced in the printed JSON by `{"saved": PATH}`; the file name comes from a sibling `name`/`piece`
//!   field, else the JSON key;
//! - the skill answer is raw Markdown, a JSON string, or a JSON object holding it under a text-like key.
use crate::{Result, b64, client::Reply, output};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(PNG_MAGIC)
}

struct Blob {
    name: String,
    bytes: Vec<u8>,
}

fn clean(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    let name = name.trim_matches('.').to_owned();
    if name.is_empty() {
        "image".into()
    } else {
        name
    }
}

fn embedded_png(text: &str) -> Option<Vec<u8>> {
    let body = text.strip_prefix("data:image/png;base64,").unwrap_or(text);
    // cheap precheck: base64 of the PNG magic always begins "iVBORw0KGg"
    if !body.starts_with("iVBORw0KGg") {
        return None;
    }
    b64::decode(body).filter(|b| is_png(b))
}

fn label(object: &serde_json::Map<String, Value>) -> Option<String> {
    ["name", "piece", "id"]
        .iter()
        .find_map(|k| match object.get(*k)? {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
}

fn walk(value: &mut Value, hint: &str, blobs: &mut Vec<Blob>) {
    match value {
        Value::String(text) => {
            if let Some(bytes) = embedded_png(text) {
                let name = clean(hint);
                *value = json!({"saved": name.clone() + ".png"});
                blobs.push(Blob { name, bytes });
            }
        }
        Value::Array(items) => {
            let many = items.len() > 1;
            for (i, item) in items.iter_mut().enumerate() {
                let hint = if many {
                    format!("{hint}-{}", i + 1)
                } else {
                    hint.to_owned()
                };
                walk(item, &hint, blobs);
            }
        }
        Value::Object(map) => {
            let label = label(map);
            let pngs = map
                .values()
                .filter(|v| v.as_str().is_some_and(|s| embedded_png(s).is_some()))
                .count();
            for (key, child) in map.iter_mut() {
                let hint = match (&label, pngs > 1) {
                    (Some(l), false) => l.clone(),
                    (Some(l), true) => format!("{l}-{key}"),
                    (None, _) => key.clone(),
                };
                walk(child, &hint, blobs);
            }
        }
        _ => {}
    }
}

fn multipart_parts(content_type: &str, body: &[u8]) -> Vec<(String, String, Vec<u8>)> {
    let Some(boundary) = content_type
        .split(';')
        .filter_map(|p| p.trim().strip_prefix("boundary="))
        .next()
        .map(|b| b.trim_matches('"').to_owned())
    else {
        return Vec::new();
    };
    let delimiter = format!("--{boundary}");
    // split on bytes so binary parts survive
    let mut positions = Vec::new();
    let mut from = 0;
    while let Some(at) = find(body, delimiter.as_bytes(), from) {
        positions.push(at);
        from = at + delimiter.len();
    }
    let mut parts = Vec::new();
    for pair in positions.windows(2) {
        let start = pair[0] + delimiter.len();
        let mut section = &body[start..pair[1]];
        section = section.strip_prefix(b"\r\n").unwrap_or(section);
        section = section.strip_suffix(b"\r\n").unwrap_or(section);
        let Some(split) = find(section, b"\r\n\r\n", 0) else {
            continue;
        };
        let headers = String::from_utf8_lossy(&section[..split]).into_owned();
        let data = section[split + 4..].to_vec();
        let mut name = String::new();
        let mut media = String::new();
        for line in headers.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(value) = lower.strip_prefix("content-type:") {
                media = value.split(';').next().unwrap_or("").trim().to_owned();
            }
            if lower.starts_with("content-disposition:") {
                for key in ["filename=", "name="] {
                    if name.is_empty()
                        && let Some(at) = lower.find(&format!("; {key}")).map(|i| i + 2 + key.len())
                    {
                        name = line[at..]
                            .split(';')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .trim_matches('"')
                            .to_owned();
                    }
                }
            }
        }
        parts.push((name, media, data));
    }
    parts
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack
        .get(from..)?
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// Saves every image in the answer under `dir` and returns `{"files":[{path,bytes}], "response": ...}`.
pub fn save_images(reply: &Reply, dir: &Path, force: bool) -> Result<Value> {
    let mut blobs = Vec::new();
    let mut response = Value::Null;
    let media = reply.media_type();
    if media == "image/png" {
        blobs.push(Blob {
            name: "image".into(),
            bytes: reply.body.clone(),
        });
    } else if media == "application/zip" {
        blobs.push(Blob {
            name: "result.zip".into(),
            bytes: reply.body.clone(),
        });
    } else if media.starts_with("multipart/") {
        let mut json_parts = Vec::new();
        for (n, (name, kind, data)) in multipart_parts(&reply.content_type, &reply.body)
            .into_iter()
            .enumerate()
        {
            let stem = Path::new(&name)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_owned();
            if kind == "image/png" || is_png(&data) {
                blobs.push(Blob {
                    name: if stem.is_empty() {
                        format!("image-{}", n + 1)
                    } else {
                        stem
                    },
                    bytes: data,
                });
            } else if let Ok(mut v) = serde_json::from_slice::<Value>(&data) {
                walk(&mut v, &stem, &mut blobs);
                json_parts.push(v);
            }
        }
        response = match json_parts.len() {
            0 => Value::Null,
            1 => json_parts.remove(0),
            _ => Value::Array(json_parts),
        };
    } else if let Ok(mut v) = serde_json::from_slice::<Value>(&reply.body) {
        walk(&mut v, "image", &mut blobs);
        response = v;
    } else if !reply.body.is_empty() {
        response = json!({"text": String::from_utf8_lossy(&reply.body)});
    }
    // unique file names, then replace the placeholders with the final paths
    let mut taken = BTreeSet::new();
    let mut files: Vec<(PathBuf, Vec<u8>)> = Vec::new();
    let mut renames = Vec::new();
    for blob in blobs {
        let (stem, ext) = match blob.name.strip_suffix(".zip") {
            Some(stem) => (stem.to_owned(), "zip"),
            None => (blob.name.clone(), "png"),
        };
        let mut name = format!("{stem}.{ext}");
        let mut n = 2;
        while !taken.insert(name.clone()) {
            name = format!("{stem}-{n}.{ext}");
            n += 1;
        }
        renames.push((format!("{}.png", clean(&blob.name)), name.clone()));
        files.push((dir.join(&name), blob.bytes));
    }
    relabel(&mut response, &mut renames, dir);
    for (path, _) in &files {
        output::check_target(path, force)?;
    }
    let mut saved = Vec::new();
    for (path, bytes) in &files {
        output::write_file(path, bytes, force)?;
        saved.push(output::saved(path, bytes.len()));
    }
    Ok(json!({"files":saved,"response":response}))
}

/// Swaps each `{"saved": "<stem>.png"}` placeholder, in order, for the path actually written.
fn relabel(value: &mut Value, renames: &mut Vec<(String, String)>, dir: &Path) {
    match value {
        Value::Object(map) => {
            if map.len() == 1
                && let Some(Value::String(placeholder)) = map.get("saved")
                && let Some(at) = renames.iter().position(|(p, _)| p == placeholder)
            {
                let (_, name) = renames.remove(at);
                *value = json!({"saved": dir.join(name).display().to_string()});
                return;
            }
            for child in map.values_mut() {
                relabel(child, renames, dir);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|i| relabel(i, renames, dir)),
        _ => {}
    }
}

/// The manual or any text answer as a JSON result.
pub fn text_or_json(reply: &Reply) -> Value {
    serde_json::from_slice(&reply.body)
        .unwrap_or_else(|_| json!({"text": String::from_utf8_lossy(&reply.body)}))
}

/// The SKILL.md body from `/v1/manual/skill`.
pub fn skill_markdown(reply: &Reply) -> Result<String> {
    let text = match serde_json::from_slice::<Value>(&reply.body) {
        Ok(Value::String(s)) => s,
        Ok(Value::Object(map)) => ["skill", "markdown", "body", "content", "text"]
            .iter()
            .find_map(|k| map.get(*k).and_then(Value::as_str).map(str::to_owned))
            .ok_or(
                "the skill answer is JSON without a skill, markdown, body, content or text field",
            )?,
        Ok(_) => return Err("the skill answer is not text".into()),
        Err(_) => {
            String::from_utf8(reply.body.clone()).map_err(|_| "the skill answer is not UTF-8")?
        }
    };
    if text.trim().is_empty() {
        return Err("the skill answer is empty".into());
    }
    Ok(if text.ends_with('\n') {
        text
    } else {
        text + "\n"
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reply(media: &str, body: &[u8]) -> Reply {
        Reply {
            content_type: media.into(),
            body: body.to_vec(),
        }
    }
    fn png_b64(extra: u8) -> String {
        b64::encode(&[PNG_MAGIC, &[extra]].concat())
    }
    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ss-tol-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    #[test]
    fn raw_png_is_saved() {
        let d = dir("raw");
        let out = save_images(&reply("image/png", PNG_MAGIC), &d, false).unwrap();
        assert_eq!(
            out["files"][0]["path"],
            d.join("image.png").display().to_string()
        );
        assert!(d.join("image.png").exists());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn embedded_pngs_are_named_by_piece_and_replaced() {
        let d = dir("json");
        let body = json!({"pieces":[{"piece":1,"name":"head","png":png_b64(1)},{"piece":2,"name":"head","png":format!("data:image/png;base64,{}", png_b64(2))}],"overlay":png_b64(3),"n":2});
        let out = save_images(
            &reply("application/json", body.to_string().as_bytes()),
            &d,
            false,
        )
        .unwrap();
        let names: Vec<_> = out["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                Path::new(f["path"].as_str().unwrap())
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(names, ["overlay.png", "head.png", "head-2.png"]);
        assert_eq!(out["response"]["n"], 2);
        assert_eq!(
            out["response"]["overlay"]["saved"],
            d.join("overlay.png").display().to_string()
        );
        assert_eq!(
            out["response"]["pieces"][1]["png"]["saved"],
            d.join("head-2.png").display().to_string()
        );
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn multipart_images_and_json_are_split() {
        let d = dir("multi");
        let mut body = Vec::new();
        body.extend(b"--B\r\nContent-Disposition: form-data; name=\"placements\"\r\nContent-Type: application/json\r\n\r\n{\"x\":1}\r\n");
        body.extend(b"--B\r\nContent-Disposition: form-data; name=\"part\"; filename=\"arm.png\"\r\nContent-Type: image/png\r\n\r\n");
        body.extend(PNG_MAGIC);
        body.extend(b"\r\n--B--\r\n");
        let out = save_images(&reply("multipart/mixed; boundary=B", &body), &d, false).unwrap();
        assert_eq!(out["response"]["x"], 1);
        assert_eq!(std::fs::read(d.join("arm.png")).unwrap(), PNG_MAGIC);
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn existing_files_block_the_whole_save() {
        let d = dir("exists");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("image.png"), b"keep").unwrap();
        assert!(save_images(&reply("image/png", PNG_MAGIC), &d, false).is_err());
        assert_eq!(std::fs::read(d.join("image.png")).unwrap(), b"keep");
        assert!(save_images(&reply("image/png", PNG_MAGIC), &d, true).is_ok());
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn json_without_images_is_just_printed() {
        let d = dir("plain");
        let out = save_images(
            &reply(
                "application/json",
                br#"{"pieces":[{"piece":1,"box":[0,0,4,4]}]}"#,
            ),
            &d,
            false,
        )
        .unwrap();
        assert_eq!(out["files"], json!([]));
        assert_eq!(out["response"]["pieces"][0]["box"], json!([0, 0, 4, 4]));
        assert!(!d.exists());
    }
    #[test]
    fn skill_accepts_text_string_or_object() {
        assert_eq!(
            skill_markdown(&reply("text/markdown", b"# s")).unwrap(),
            "# s\n"
        );
        assert_eq!(
            skill_markdown(&reply("application/json", b"\"# s\"")).unwrap(),
            "# s\n"
        );
        assert_eq!(
            skill_markdown(&reply("application/json", br##"{"skill":"# s\n"}"##)).unwrap(),
            "# s\n"
        );
        assert!(skill_markdown(&reply("application/json", b"{\"x\":1}")).is_err());
        assert!(skill_markdown(&reply("text/plain", b" ")).is_err());
    }
}
