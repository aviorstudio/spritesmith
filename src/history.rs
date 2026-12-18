//! Saved sprite versions and confirmation of revision-checked restores.
use crate::{
    Result,
    args::Parsed,
    client::{Api, ApiError, Body},
    commands::{Ctx, enc, get},
    output::usage,
    working_copy::{session, sprite_id},
};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn path(id: &str, suffix: &str) -> String {
    format!("/v1/library/sprites/{}/versions{suffix}", enc(id))
}

fn version(raw: &str) -> Result<u64> {
    match raw.strip_prefix('v').unwrap_or(raw).parse::<u64>() {
        Ok(n) if n > 0 => Ok(n),
        _ => usage(format!("expected a saved version such as v12, got {raw:?}")),
    }
}

pub fn current(history: &Value) -> Result<u64> {
    history["current"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| "the API did not return a current saved version".into())
}

fn revision(history: &Value) -> Result<u64> {
    history["revision"]
        .as_u64()
        .ok_or_else(|| "the API did not return the library revision".into())
}

fn snapshot(api: &Api, id: &str, version: u64) -> Result<Value> {
    let value = get(api, &path(id, &format!("/{version}")))?;
    if value["version"].as_u64() != Some(version)
        || !value
            .get("document")
            .is_some_and(|v| v.is_object() || v.is_null())
        || !value["assets"].is_array()
        || !value["rules"].is_object()
    {
        return Err(format!("the API returned an invalid snapshot for {id} v{version}").into());
    }
    Ok(value)
}

fn changes<'a>(before: BTreeMap<&'a str, &'a Value>, after: BTreeMap<&'a str, &'a Value>) -> Value {
    let fields = before
        .keys()
        .chain(after.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    let changes = fields
        .into_iter()
        .filter_map(|name| {
            let previous = before.get(name);
            let next = after.get(name);
            (previous != next).then(|| {
                json!({
                    "id": name,
                    "change": match (previous, next) {
                        (None, _) => "added",
                        (_, None) => "removed",
                        _ => "changed",
                    },
                    "before": previous,
                    "after": next,
                })
            })
        })
        .collect::<Vec<_>>();
    json!(changes)
}

fn object_entries(value: &Value) -> BTreeMap<&str, &Value> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
        .collect()
}

fn asset_entries(value: &Value) -> BTreeMap<&str, &Value> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|asset| Some((asset["id"].as_str()?, asset)))
        .collect()
}

fn compare(before: &Value, after: &Value, clip: Option<&str>, asset: Option<&str>) -> Value {
    let mut result = json!({});
    if clip.is_none() && asset.is_none() {
        result["sprite"] = changes(
            object_entries(&before["document"]["sprite"]),
            object_entries(&after["document"]["sprite"]),
        );
    }
    if asset.is_none() {
        let mut old = object_entries(&before["document"]["animations"]);
        let mut new = object_entries(&after["document"]["animations"]);
        if let Some(id) = clip {
            old.retain(|key, _| *key == id);
            new.retain(|key, _| *key == id);
        }
        // Include only changed fields for existing clips, so a timing or edit
        // change does not repeat the whole rig source.
        let mut entries = changes(old, new);
        for entry in entries.as_array_mut().expect("change list") {
            if entry["change"] == "changed" {
                let fields = changes(
                    object_entries(&entry["before"]),
                    object_entries(&entry["after"]),
                );
                let entry = entry.as_object_mut().expect("change record");
                entry.remove("before");
                entry.remove("after");
                entry.insert("fields".into(), fields);
            }
        }
        result["animations"] = entries;
    }
    if clip.is_none() {
        let mut old_assets = asset_entries(&before["assets"]);
        let mut new_assets = asset_entries(&after["assets"]);
        let mut old_rules = object_entries(&before["rules"]);
        let mut new_rules = object_entries(&after["rules"]);
        if let Some(id) = asset {
            for entries in [
                &mut old_assets,
                &mut new_assets,
                &mut old_rules,
                &mut new_rules,
            ] {
                entries.retain(|key, _| *key == id);
            }
        }
        result["assets"] = changes(old_assets, new_assets);
        result["rules"] = changes(old_rules, new_rules);
    }
    result
}

pub fn run(command: &str, ctx: &Ctx, flags: &Parsed, words: &[String]) -> Result<Value> {
    let id = sprite_id(&words[0])?;
    match command {
        "history" => {
            let mut query = Vec::new();
            if let Some(before) = flags.value("before") {
                query.push(format!("before={}", version(before)?));
            }
            if let Some(limit) = flags.number::<u64>("limit")? {
                if !(1..=100).contains(&limit) {
                    return usage("--limit must be from 1 to 100");
                }
                query.push(format!("limit={limit}"));
            }
            let suffix = if query.is_empty() {
                String::new()
            } else {
                format!("?{}", query.join("&"))
            };
            get(&ctx.api()?, &path(id, &suffix))
        }
        "diff" => {
            let from = version(&words[1])?;
            let to = version(&words[2])?;
            let api = ctx.api()?;
            let previous = snapshot(&api, id, from)?;
            let next = if from == to {
                previous.clone()
            } else {
                snapshot(&api, id, to)?
            };
            Ok(
                json!({"id":id, "from":from, "to":to, "changes":compare(&previous, &next, None, None)}),
            )
        }
        "checkpoint" => {
            let name = words[1].trim();
            if name.is_empty() {
                return usage("give the checkpoint a name");
            }
            let writer = session(flags)?;
            let api = ctx.api()?;
            let history = get(&api, &path(id, ""))?;
            let current = current(&history)?;
            api.call(
                Method::POST,
                &path(id, &format!("/{current}/checkpoint?author=agent")),
                Body::Json(
                    json!({"name":name, "base_revision":revision(&history)?, "session":writer}),
                ),
            )?
            .json()
        }
        "restore" => restore(ctx, flags, id, version(&words[1])?),
        _ => unreachable!("history command routing"),
    }
}

fn restore(ctx: &Ctx, flags: &Parsed, id: &str, target: u64) -> Result<Value> {
    let expected = flags.number::<u64>("expected-revision")?;
    let confirmed = flags.has("confirm");
    if confirmed != expected.is_some() {
        return usage(
            "--confirm and --expected-revision REV must be used together after reviewing the dry-run",
        );
    }
    let scope = match (flags.value("clip"), flags.value("asset")) {
        (Some(_), Some(_)) => return usage("choose one of --clip or --asset"),
        (Some(clip), None) => Some(("clip", sprite_id(clip)?)),
        (None, Some(asset)) => Some(("asset", sprite_id(asset)?)),
        (None, None) => None,
    };
    if confirmed && scope.is_none() {
        return usage(format!(
            "approve the whole-sprite restore of {id} v{target} in Studio History. For a deleted sprite, open Recently deleted in the Studio Library and select Review history"
        ));
    }
    let writer = session(flags)?;
    let api = ctx.api()?;
    let history = get(&api, &path(id, ""))?;
    let current = current(&history)?;
    let revision = revision(&history)?;
    let mut body = json!({"session":writer, "base_revision":revision});
    if let Some((kind, name)) = scope {
        body[kind] = json!(name);
    }
    if let Some(expected) = expected {
        if expected != revision {
            return Err(Box::new(ApiError {
                status: 409,
                message: format!(
                    "library is now at revision {revision}; preview the restore again and confirm the current revision"
                ),
            }));
        }
        body["confirm"] = json!(true);
        return api
            .call(
                Method::POST,
                &path(id, &format!("/{target}/restore?author=agent")),
                Body::Json(body),
            )?
            .json();
    }
    let previous = snapshot(&api, id, current)?;
    let next = if target == current {
        previous.clone()
    } else {
        snapshot(&api, id, target)?
    };
    if next["document"].is_null() {
        return Err("select a saved version from before the sprite was deleted".into());
    }
    let clip = scope
        .filter(|(kind, _)| *kind == "clip")
        .map(|(_, name)| name);
    let asset = scope
        .filter(|(kind, _)| *kind == "asset")
        .map(|(_, name)| name);
    if let Some(clip) = clip
        && next["document"]["animations"].get(clip).is_none()
    {
        return Err(format!("clip {clip:?} is absent from v{target}").into());
    }
    if let Some(asset) = asset {
        if previous["document"].is_null() {
            return Err("restore the whole sprite before restoring one asset".into());
        }
        if !asset_entries(&next["assets"]).contains_key(asset) {
            return Err(format!("asset {asset:?} is absent from v{target}").into());
        }
    }
    let studio_action = scope.is_none().then(|| {
        if previous["document"].is_null() {
            "In the Studio Library, open Recently deleted and select Review history."
        } else {
            "Open the sprite in Studio History."
        }
    });
    Ok(json!({
        "id":id, "dry_run":true, "revision":revision, "expected_revision":revision,
        "current":current, "target":target, "clip":clip, "asset":asset,
        "confirmation":if scope.is_some() { "cli" } else { "studio" },
        "current_deleted":previous["document"].is_null(), "studio_action":studio_action,
        "changes":compare(&previous,&next,clip,asset),
    }))
}
