//! Local working copies keep the exact edit baseline and target used by pull.
use crate::{
    Result,
    args::Parsed,
    client::{Api, Body},
    commands::{Ctx, get, sprite_source_path},
    output, source,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

const COLLABORATION: &str = "/v1/library/reservations";

#[derive(Serialize, Deserialize)]
struct Baseline {
    api: String,
    workspace: Option<String>,
    sign_in: Option<String>,
    session: String,
    batch: String,
    revision: u64,
    source: String,
    #[serde(default)]
    pushed: bool,
}

pub fn sprite_id(id: &str) -> Result<&str> {
    if source::identifier(id) {
        Ok(id)
    } else {
        output::usage(format!("invalid sprite or asset ID {id:?}"))
    }
}

pub fn writer_id() -> String {
    format!("cli-{}", uuid::Uuid::new_v4().simple())
}

fn collaboration_id(id: &str) -> Result<&str> {
    if !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        Ok(id)
    } else {
        output::usage("session and batch IDs use up to 64 letters, digits, hyphens or underscores")
    }
}

pub fn session(p: &Parsed) -> Result<String> {
    p.value("session")
        .map(|id| collaboration_id(id).map(str::to_owned))
        .unwrap_or_else(|| Ok(writer_id()))
}

pub fn optional_file(path: &Path) -> Result<Option<fs::Metadata>> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(Some(meta)),
        Ok(_) => Err(format!("{} must be a regular file", path.display()).into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn state_dir(parent: &Path) -> Result<PathBuf> {
    let dir = parent.join(".spritesmith");
    match fs::create_dir(&dir) {
        Ok(()) => Ok(dir),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && dir.symlink_metadata()?.is_dir() => {
            Ok(dir)
        }
        Err(e) => Err(format!("cannot use {}: {e}", dir.display()).into()),
    }
}

pub fn local_lock(dir: &Path, name: &str) -> Result<File> {
    let path = dir.join(name);
    optional_file(&path)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    file.lock()?;
    Ok(file)
}

fn files(id: &str, source_path: Option<&str>, create: bool) -> Result<(PathBuf, PathBuf, File)> {
    let path = PathBuf::from(
        source_path
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{id}.spritesmith.ts")),
    );
    let file = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("give a working-copy file path")?;
    if file == "-" || path.to_string_lossy().ends_with(['/', '\\']) {
        return output::usage("give a working-copy file path");
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dir = if create {
        fs::create_dir_all(parent)?;
        state_dir(parent)?
    } else {
        let dir = parent.join(".spritesmith");
        if !dir.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            return Err(format!(
                "no usable pull record for {}. Pull {id} before editing",
                path.display()
            )
            .into());
        }
        dir
    };
    let key = crate::client::sha256(file.as_bytes());
    let state = dir.join(format!("{key}.json"));
    let lock = local_lock(&dir, &format!("{key}.lock"))?;
    optional_file(&path)?;
    optional_file(&state)?;
    Ok((path, state, lock))
}

fn document(text: &str, id: &str, writing: bool) -> Result<Value> {
    let mut doc = if writing {
        source::validate_write(text)?
    } else {
        source::inspect(text)?
    };
    if doc["id"].as_str() != Some(id) {
        return Err(format!("source document ID does not match {id:?}").into());
    }
    doc["sprite"]["id"] = json!(id);
    if doc["sprite"].get("group").is_none() {
        doc["sprite"]["group"] = json!("");
    }
    if doc["sprite"].get("edge").is_none() {
        doc["sprite"]["edge"] = Value::Null;
    }
    Ok(doc)
}

fn remote(api: &Api, id: &str) -> Result<(String, u64)> {
    let value = get(api, &sprite_source_path(id))?;
    let text = value["source"]
        .as_str()
        .ok_or("the API answered without sprite source text")?;
    let revision = value["revision"]
        .as_u64()
        .ok_or("the API answered without a valid library revision")?;
    document(text, id, false)?;
    Ok((text.to_owned(), revision))
}

pub fn pull(ctx: &Ctx, flags: &Parsed, id: &str) -> Result<Value> {
    sprite_id(id)?;
    let (path, state, _lock) = files(id, flags.value("out"), true)?;
    output::check_target(&path, flags.has("force"))?;
    let api = ctx.api()?;
    let (source, revision) = remote(&api, id)?;
    let local = Baseline {
        api: api.root().to_owned(),
        workspace: api.workspace().map(str::to_owned),
        sign_in: api.session_fingerprint(),
        session: writer_id(),
        batch: writer_id(),
        revision,
        source,
        pushed: false,
    };
    if optional_file(&state)?.is_some() {
        fs::remove_file(&state)?;
    }
    output::write_atomic(&path, local.source.as_bytes(), flags.has("force"))?;
    output::write_atomic(&state, &serde_json::to_vec(&local)?, false)?;
    let mut result = output::saved(&path, local.source.len());
    result["id"] = json!(id);
    result["revision"] = json!(revision);
    result["workspace"] = json!(local.workspace.as_deref().unwrap_or("personal"));
    result["session"] = json!(local.session);
    result["batch"] = json!(local.batch);
    Ok(result)
}

pub fn push(ctx: &Ctx, flags: &Parsed, id: &str, file: Option<&str>) -> Result<Value> {
    sprite_id(id)?;
    let (path, state, _lock) = files(id, file, false)?;
    let mut local: Baseline = serde_json::from_slice(&fs::read(&state).map_err(|e| {
        format!(
            "no usable pull record for {}: {e}. Pull {id} before editing",
            path.display()
        )
    })?)?;
    let edited = output::read_text(path.to_str().ok_or("give a UTF-8 source path")?)?;
    let edited_doc = document(&edited, id, true)?;
    let base_doc = document(&local.source, id, false)?;
    let session = collaboration_id(flags.value("session").unwrap_or(&local.session))?.to_owned();
    let batch = collaboration_id(flags.value("batch").unwrap_or(&local.batch))?.to_owned();
    let summary = flags
        .value("summary")
        .map(str::to_owned)
        .unwrap_or_else(|| format!("updated source for {id}"));
    let mut ops = Vec::new();
    let mut resources = BTreeSet::new();
    if base_doc["sprite"] != edited_doc["sprite"] {
        resources.insert(format!("sprite:{id}"));
        ops.push(json!({"op":"sprite.put","sprite":edited_doc["sprite"]}));
    }
    let old_clips = base_doc["animations"]
        .as_object()
        .expect("validated source");
    let new_clips = edited_doc["animations"]
        .as_object()
        .expect("validated source");
    let mut changed_clips = BTreeSet::new();
    for clip in old_clips.keys().chain(new_clips.keys()) {
        if old_clips.get(clip) == new_clips.get(clip) || !changed_clips.insert(clip) {
            continue;
        }
        resources.insert(format!("anim:{id}/{clip}"));
        match (old_clips.get(clip), new_clips.get(clip)) {
            (_, None) => ops.push(json!({"op":"anim.delete","sprite":id,"clip":clip})),
            (old, Some(new)) => {
                let patch: Map<String, Value> = new
                    .as_object()
                    .expect("validated clip")
                    .iter()
                    .filter(|(field, value)| old.and_then(|v| v.get(*field)) != Some(*value))
                    .map(|(field, value)| (field.clone(), value.clone()))
                    .collect();
                ops.push(json!({"op":"anim.put","sprite":id,"clip":clip,"anim":patch}));
            }
        }
    }
    if ops.is_empty() {
        return Ok(
            json!({"id": id, "changed": false, "revision": local.revision, "batch": batch, "session": session}),
        );
    }
    let api = ctx.api()?;
    if api.root() != local.api {
        return Err("this working copy belongs to a different API base. Use the API base from pull or pull a new copy".into());
    }
    if api.session_fingerprint() != local.sign_in {
        return Err("the sign-in has changed since pull. Keep this draft and pull a fresh working copy to compare".into());
    }
    let api = api.scoped(local.workspace.as_deref());
    // On subsequent pushes, the last revision may include accepted writes to a clip
    // that this local file never saw. Check the exact touched records against the
    // working copy before using that newer revision.
    if local.pushed {
        let (current, _) = remote(&api, id)?;
        let current = document(&current, id, false)?;
        if (base_doc["sprite"] != edited_doc["sprite"] && base_doc["sprite"] != current["sprite"])
            || changed_clips
                .iter()
                .any(|clip| base_doc["animations"].get(*clip) != current["animations"].get(*clip))
        {
            return Err("the library has changes that this working copy has not seen. Keep this draft and pull to a new file to compare".into());
        }
    }
    let request = Body::Json(json!({
        "base_revision":local.revision,"author":"agent","summary":summary,
        "session":session,"batch":batch,"ops":ops,
    }));
    if flags.has("propose") {
        return api
            .call(Method::POST, "/v1/library/proposals", request)?
            .json();
    }
    let mut result = with_reservations(&api, &session, &resources, || {
        api.call(Method::POST, "/v1/library/changesets", request)?
            .json()
    })?;
    let saved = (|| -> Result<()> {
        local.revision = result["revision"]
            .as_u64()
            .ok_or("missing committed revision")?;
        local.source = edited;
        local.pushed = true;
        output::write_atomic(&state, &serde_json::to_vec(&local)?, true)
    })();
    if let Err(error) = saved {
        result["warning"] = json!(format!(
            "Changes were committed, but the working copy could not be advanced: {error}. Pull a fresh copy before the next edit."
        ));
    }
    result["changed"] = json!(true);
    result["workspace"] = json!(local.workspace.as_deref().unwrap_or("personal"));
    Ok(result)
}

fn reserve(api: &Api, method: Method, session: &str, resource: &str) -> Result<()> {
    api.call_with_timeout(
        method,
        COLLABORATION,
        Body::Json(json!({"session":session,"resource":resource})),
        Duration::from_secs(5),
    )?;
    Ok(())
}

fn with_reservations(
    api: &Api,
    session: &str,
    resources: &BTreeSet<String>,
    commit: impl FnOnce() -> Result<Value>,
) -> Result<Value> {
    let mut held = Vec::new();
    let result = (|| {
        for resource in resources {
            reserve(api, Method::POST, session, resource)?;
            held.push(resource);
        }
        let (done, wait) = mpsc::channel();
        thread::scope(|scope| {
            let held = &held;
            scope.spawn(move || {
                while wait.recv_timeout(Duration::from_secs(20))
                    == Err(mpsc::RecvTimeoutError::Timeout)
                {
                    for resource in held {
                        if let Err(error) = reserve(api, Method::POST, session, resource) {
                            eprintln!("could not renew reservation for {resource}: {error}");
                        }
                    }
                }
            });
            let result = commit();
            let _ = done.send(());
            result
        })
    })();
    for resource in held.into_iter().rev() {
        if let Err(error) = reserve(api, Method::DELETE, session, resource) {
            eprintln!("could not release reservation for {resource}: {error}");
        }
    }
    result
}
