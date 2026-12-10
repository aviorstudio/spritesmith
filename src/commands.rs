//! The command table (also the source of every `--help` text) and one handler per command.
use crate::{
    Result,
    args::Parsed,
    b64,
    client::{Api, Body, Multipart},
    output::{self, usage},
    token, tolerant,
};
use reqwest::Method;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub struct Cmd {
    pub path: &'static str,
    pub args: &'static str,
    pub min: usize,
    pub max: usize,
    pub flags: &'static [&'static str],
    pub about: &'static str,
    pub help: &'static str,
}

const WRITE: &str = "Every write is sent as author=agent, so the web editor shows it as an agent changeset. By default it applies on top of the latest library revision; --base-revision N applies it against revision N and the server answers with a conflict if the library moved. The answer is the committed changeset.";
const INPUT: &str = "FILE is a path to a JSON file, or - to read standard input.";

pub const COMMANDS: &[Cmd] = &[
    Cmd {
        path: "library",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "Library overview: revision, sprites, assets, animations, rules, layout",
        help: "Prints the whole library as one JSON result: current revision, layout, sprites, assets (id, name, size, grip/hull), animations and asset rules. Start here to see what exists and which revision you are editing.",
    },
    Cmd {
        path: "library export",
        args: "FILE",
        min: 1,
        max: 1,
        flags: &["force"],
        about: "Write the whole library as a JSON bundle file",
        help: "Saves the export bundle (sprites, assets with their PNGs, animations with rig source) to FILE. An existing FILE is never overwritten unless --force. The result names the file and its size.",
    },
    Cmd {
        path: "library import",
        args: "FILE|-",
        min: 1,
        max: 1,
        flags: &[],
        about: "Import a bundle produced by `library export`",
        help: "Imports a bundle (a JSON file, or - for stdin). Every animation's rig source must compile before anything is imported; compile errors come back verbatim and nothing changes.",
    },
    Cmd {
        path: "search",
        args: "QUERY",
        min: 1,
        max: 1,
        flags: &[],
        about: "Search the library",
        help: "Searches sprites, assets and animations. Quote a multi-word QUERY.",
    },
    Cmd {
        path: "changes",
        args: "",
        min: 0,
        max: 0,
        flags: &["since"],
        about: "List changesets (who changed what, and when)",
        help: "Lists changesets with their author (person or agent), summary and revision. --since REV lists only those after revision REV. The result also carries the current revision.",
    },
    Cmd {
        path: "changeset",
        args: "FILE|-",
        min: 1,
        max: 1,
        flags: &["base-revision"],
        about: "Commit several operations as one changeset",
        help: "Posts a changeset: JSON {\"summary\": TEXT, \"ops\": [...], \"base_revision\": N}. base_revision defaults to the latest revision (or --base-revision). \"author\":\"agent\" is added for you. Use it to change several things atomically; the single-purpose commands cover the common cases. FILE is a path to a JSON file, or - for standard input.",
    },
    Cmd {
        path: "layout get",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "Print the library layout (how the editor arranges cards)",
        help: "Prints the layout JSON object.",
    },
    Cmd {
        path: "layout put",
        args: "FILE|-",
        min: 1,
        max: 1,
        flags: &["base-revision"],
        about: "Replace the library layout",
        help: "Replaces the layout with the JSON in FILE (or - for stdin). Read it with `layout get` first.",
    },
    Cmd {
        path: "sprite get",
        args: "ID",
        min: 1,
        max: 1,
        flags: &[],
        about: "A sprite and its animations",
        help: "Prints the sprite record and all of its animations (with rig source).",
    },
    Cmd {
        path: "sprite put",
        args: "ID FILE|-",
        min: 2,
        max: 2,
        flags: &["base-revision"],
        about: "Create or replace a sprite from JSON",
        help: "Creates or updates sprite ID from the JSON in FILE (or - for stdin), for example {\"name\":\"Crusader\"}. Read the existing record with `sprite get` to see the fields.",
    },
    Cmd {
        path: "sprite delete",
        args: "ID",
        min: 1,
        max: 1,
        flags: &["base-revision"],
        about: "Delete a sprite and its animations",
        help: "Deletes the sprite and its animations.",
    },
    Cmd {
        path: "anim list",
        args: "SPRITE",
        min: 1,
        max: 1,
        flags: &[],
        about: "Animations of a sprite",
        help: "Lists the sprite's animations.",
    },
    Cmd {
        path: "anim get",
        args: "SPRITE CLIP",
        min: 2,
        max: 2,
        flags: &[],
        about: "One animation as JSON (including its rig source)",
        help: "Prints the animation: label, frame count, loop, hit, edits and the rig source text.",
    },
    Cmd {
        path: "anim put",
        args: "SPRITE CLIP FILE|-",
        min: 3,
        max: 3,
        flags: &["base-revision"],
        about: "Create or replace an animation from JSON",
        help: "Creates or updates the animation from the JSON in FILE (or - for stdin). The server compiles the rig source first; a compile error is printed verbatim on stderr (and in the JSON error) so you can fix the code and run again. Nothing is committed on error.",
    },
    Cmd {
        path: "anim source",
        args: "SPRITE CLIP FILE.ts",
        min: 3,
        max: 3,
        flags: &["base-revision"],
        about: "Set only an animation's rig source from a file",
        help: "Sends the contents of FILE.ts (or - for stdin) as the animation's rig source, leaving its other fields as they are. Compile errors from the server are printed verbatim; fix the file and run it again.",
    },
    Cmd {
        path: "anim delete",
        args: "SPRITE CLIP",
        min: 2,
        max: 2,
        flags: &["base-revision"],
        about: "Delete an animation",
        help: "Deletes the animation.",
    },
    Cmd {
        path: "anim baked",
        args: "SPRITE CLIP",
        min: 2,
        max: 2,
        flags: &[],
        about: "The animation's baked frames (JSON)",
        help: "Prints the baked frame data the editor resolves edits over, plus the sprite anchor and rules.",
    },
    Cmd {
        path: "asset list",
        args: "",
        min: 0,
        max: 0,
        flags: &["sprite"],
        about: "List parts in the library",
        help: "Lists the parts (assets) from the library overview. --sprite ID keeps only the parts owned by that sprite (shared parts have no sprite).",
    },
    Cmd {
        path: "asset get",
        args: "ID",
        min: 1,
        max: 1,
        flags: &[],
        about: "One asset record",
        help: "Prints the asset's name, owner sprite, size, digest, grip and hull.",
    },
    Cmd {
        path: "asset image",
        args: "ID",
        min: 1,
        max: 1,
        flags: &["out", "force"],
        about: "Download an asset's PNG",
        help: "Saves the asset image to --out FILE.png (required) so you can look at it. An existing file is never overwritten unless --force.",
    },
    Cmd {
        path: "asset put",
        args: "ID FILE|-",
        min: 2,
        max: 2,
        flags: &["base-revision"],
        about: "Create or update an asset from JSON",
        help: "Creates or updates asset ID from JSON: name, optional sprite, grip [x,y], hull [[x,y],...] and, for new images, png as base64. Omitted fields are kept; an explicit null clears sprite, grip or hull. Use `asset upload` to send a PNG file instead.",
    },
    Cmd {
        path: "asset upload",
        args: "FILE.png",
        min: 1,
        max: 1,
        flags: &["id", "name", "sprite", "grip", "hull", "base-revision"],
        about: "Upload a PNG file as an asset",
        help: "Uploads FILE.png (real alpha) as asset --id ID with display --name NAME. Optional: --sprite SPRITE_ID to own it, --grip X,Y (fractions of the picture, e.g. 0.5,0.9) and --hull (a JSON array of [x,y] points, inline or a file path). Uploading an existing id replaces its image.",
    },
    Cmd {
        path: "asset delete",
        args: "ID",
        min: 1,
        max: 1,
        flags: &["force", "base-revision"],
        about: "Delete an asset",
        help: "Deletes the asset. The server refuses while sprites or animations use it; --force deletes it anyway (here --force is sent to the server, it is not about files).",
    },
    Cmd {
        path: "rule list",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "List asset rules",
        help: "Prints the asset rules from the library overview.",
    },
    Cmd {
        path: "rule set",
        args: "ASSET FILE|-",
        min: 2,
        max: 2,
        flags: &["base-revision"],
        about: "Set the rule for an asset",
        help: "Sets the rule for ASSET from the JSON in FILE (or - for stdin). Use `reach asset ASSET` to see what a rule would touch.",
    },
    Cmd {
        path: "rule delete",
        args: "ASSET",
        min: 1,
        max: 1,
        flags: &["base-revision"],
        about: "Clear the rule for an asset",
        help: "Clears the rule.",
    },
    Cmd {
        path: "reach",
        args: "KIND ID",
        min: 2,
        max: 2,
        flags: &[],
        about: "Which sprites and clips an asset or rule reaches",
        help: "Prints the sprites and clips affected by the thing named by KIND (for example asset) and ID.",
    },
    Cmd {
        path: "cut",
        args: "SHEET.png",
        min: 1,
        max: 1,
        flags: &["parts", "out", "force"],
        about: "Cut a parts sheet into pieces (stateless)",
        help: "Sends a parts sheet PNG (real alpha) to the server's cutter; nothing is stored. Without --parts it returns the numbered piece map: the overlay image and piece boxes. With --parts JSON, an array like [{\"piece\":1,\"name\":\"head\"}] (inline, or a file path, or -), it returns the cut PNGs. All returned images are saved into the directory --out DIR (required, created if needed); existing files are never overwritten unless --force. The result lists the files and prints the server's JSON, with embedded images replaced by their saved paths.",
    },
    Cmd {
        path: "fit",
        args: "ORIGINAL.png PART.png...",
        min: 2,
        max: usize::MAX,
        flags: &["height", "out", "force"],
        about: "Scale and place parts to match an original (stateless)",
        help: "Sends the original image and one or more part PNGs to the server's fitter; nothing is stored. It returns the parts scaled and placed to match the original, with their placements. --height N sets the target height. Returned images are saved into the directory --out DIR (required); existing files are never overwritten unless --force.",
    },
    Cmd {
        path: "render",
        args: "SPRITE CLIP",
        min: 2,
        max: 2,
        flags: &["frame", "out", "force"],
        about: "Render an animation strip or one frame to a PNG",
        help: "Saves the rendered animation strip to --out FILE.png (required) so you can look at it. --frame N renders only frame N (frames are numbered from 1, as the editor shows them). An existing file is never overwritten unless --force.",
    },
    Cmd {
        path: "pose",
        args: "SPRITE",
        min: 1,
        max: 1,
        flags: &["out", "force"],
        about: "Render the sprite's default pose to a PNG",
        help: "Saves the first frame of the sprite's idle (or first) animation to --out FILE.png (required).",
    },
    Cmd {
        path: "export",
        args: "SPRITE",
        min: 1,
        max: 1,
        flags: &["out", "force"],
        about: "Export a sprite as a zip",
        help: "Saves the sprite's export zip to --out FILE.zip (required). An existing file is never overwritten unless --force.",
    },
    Cmd {
        path: "manual",
        args: "[TOPIC]",
        min: 0,
        max: 1,
        flags: &["query"],
        about: "Read the server's authoring guidance",
        help: "Without TOPIC prints the topic index. With TOPIC prints that topic. --query TEXT keeps only the lines that match. The guidance comes from the server, so it always matches the deployed renderer; read the relevant topics before writing rig code.",
    },
    Cmd {
        path: "skill install",
        args: "",
        min: 0,
        max: 0,
        flags: &["dir", "force"],
        about: "Install the server's agent skill as SKILL.md",
        help: "Fetches the skill from the server and writes DIR/SKILL.md. DIR defaults to ~/.claude/skills/spritesmith. An existing SKILL.md is never overwritten unless --force (use it to update).",
    },
    Cmd {
        path: "version",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "Print version and source revision",
        help: "Prints the version and commit as JSON. `spritesmith --version` prints the same as one plain line.",
    },
];

pub fn find(words: &[String]) -> Option<(&'static Cmd, Vec<String>)> {
    COMMANDS
        .iter()
        .filter(|c| {
            let path: Vec<_> = c.path.split(' ').collect();
            words.len() >= path.len() && path.iter().zip(words).all(|(a, b)| a == b)
        })
        .max_by_key(|c| c.path.split(' ').count())
        .map(|c| (c, words[c.path.split(' ').count()..].to_vec()))
}

pub fn usage_line(cmd: &Cmd) -> String {
    format!("spritesmith {} {}", cmd.path, cmd.args)
        .trim_end()
        .to_owned()
}

pub fn command_help(cmd: &Cmd) -> String {
    let mut text = format!("usage: {}\n\n{}\n", usage_line(cmd), cmd.help);
    if !cmd.flags.is_empty() {
        let flags: Vec<_> = cmd.flags.iter().map(|f| format!("--{f}")).collect();
        text.push_str(&format!("\nFlags: {}\n", flags.join(" ")));
    }
    if cmd.flags.contains(&"base-revision") {
        text.push_str(&format!("\n{WRITE}\n"));
    }
    if cmd.args.contains("FILE|-") || cmd.args.contains("FILE.ts") {
        text.push_str(&format!("\n{INPUT}\n"));
    }
    text.push_str("\nOutput: one JSON result on stdout; diagnostics on stderr; exit 2 for bad syntax, 1 for failure.\n");
    text
}

pub fn help() -> String {
    let mut text = String::from(
        "usage: spritesmith COMMAND [args] [flags]\n\nspritesmith manages your Spritesmith library from the shell, so your own coding agent can create and edit sprites, parts and animations. Images come from you: make originals and parts sheets with your own tools, then upload PNGs. Authoring guidance (rigs, edits, parts, review) is served by the API: run `spritesmith manual`, and `spritesmith skill install` to install the agent skill.\n\nCommands (run `spritesmith COMMAND --help` for details):\n",
    );
    let lines: Vec<(String, &str)> = COMMANDS
        .iter()
        .map(|c| {
            (
                usage_line(c).trim_start_matches("spritesmith ").to_owned(),
                c.about,
            )
        })
        .collect();
    let width = lines.iter().map(|(u, _)| u.len()).max().unwrap_or(0);
    for (usage, about) in lines {
        text.push_str(&format!("  {usage:width$}  {about}\n"));
    }
    text.push_str(&format!(
        "  help [COMMAND]  show this text, or one command's help\n\nFlags on every command:\n  --json                      accepted for compatibility; every command prints JSON\n  --api URL                   API base (default {default}; SPRITESMITH_API_BASE overrides the default)\n  --help, -h                  help for a command\n\nFlags may appear anywhere. FILE arguments take a path, or - for standard input. `--` ends flags.\n\nOutput:\n  Every command prints one JSON result on stdout: {{\"v\":1,\"ok\":true,\"result\":...}} or\n  {{\"v\":1,\"ok\":false,\"error\":{{\"code\":...,\"message\":...}}}}. Diagnostics go to stderr.\n  Exit status 0 success, 1 failure, 2 bad syntax. Server error text (for example rig compile\n  errors) is passed through verbatim.\n  Output files are never overwritten unless --force. Frames are numbered from 1.\n\nAuthentication:\n  Create a Clerk API key for your spritesmith account.\n  export SPRITESMITH_API_TOKEN=<token>\n  # or: install -D -m 600 /dev/null {path} && $EDITOR {path}\n  SPRITESMITH_CONFIG_DIR overrides the OS config directory. SPRITESMITH_API_TOKEN wins over the file.\n  There is no --token flag because arguments are visible in process lists and shell history.\n  Tokens are sent only over https or to a loopback address.\n\nTypical session:\n  spritesmith skill install\n  spritesmith manual\n  spritesmith library\n  spritesmith asset upload head.png --id head --name Head --sprite hero\n  spritesmith anim source hero idle idle.ts\n  spritesmith render hero idle --out idle.png\n",
        default = crate::client::DEFAULT_API,
        path = token::hint()
    ));
    text
}

/// Where a command's API connection comes from; created only after local inputs have been read.
pub struct Ctx {
    pub api: Option<String>,
}
impl Ctx {
    fn api(&self) -> Result<Api> {
        let base = self
            .api
            .clone()
            .or_else(|| {
                std::env::var("SPRITESMITH_API_BASE")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| crate::client::DEFAULT_API.into());
        let credential = token::load()?;
        if !credential.warning.is_empty() {
            eprintln!("warning: {}", credential.warning);
        }
        Api::new(&base, credential)
    }
}

/// Percent-encoding for one path segment or query value.
pub fn enc(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn query(pairs: &[(&str, String)]) -> String {
    if pairs.is_empty() {
        return String::new();
    }
    let parts: Vec<_> = pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", enc(v)))
        .collect();
    format!("?{}", parts.join("&"))
}

fn write_query(p: &Parsed, extra: &[(&str, String)]) -> Result<String> {
    let mut pairs = vec![("author", "agent".to_owned())];
    if let Some(n) = p.number::<i64>("base-revision")? {
        pairs.push(("base_revision", n.to_string()));
    }
    pairs.extend(extra.iter().cloned());
    Ok(query(&pairs))
}

fn json_result(reply: &crate::client::Reply) -> Result<Value> {
    reply.json()
}

fn get(api: &Api, path: &str) -> Result<Value> {
    json_result(&api.call(Method::GET, path, Body::None)?)
}

fn lib(path: &str) -> String {
    format!("/v1/library{path}")
}

fn dir_arg(p: &Parsed) -> Result<PathBuf> {
    Ok(PathBuf::from(p.require("out")?))
}

fn image_file(path: &str) -> Result<Vec<u8>> {
    let bytes = output::read_input(path)?;
    if !tolerant::is_png(&bytes) {
        return Err(format!("{path} is not a PNG file").into());
    }
    Ok(bytes)
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("image.png")
        .to_owned()
}

fn point(text: &str) -> Result<Value> {
    if text.trim_start().starts_with('[') {
        return output::json_arg(text);
    }
    let nums: Vec<f64> = text
        .split(',')
        .filter_map(|n| n.trim().parse().ok())
        .collect();
    if nums.len() != 2 || text.split(',').count() != 2 {
        return usage(format!("--grip must be X,Y or [X,Y], got {text:?}"));
    }
    Ok(json!(nums))
}

fn save_binary(reply: &crate::client::Reply, path: &Path, force: bool) -> Result<Value> {
    output::write_file(path, &reply.body, force)?;
    Ok(output::saved(path, reply.body.len()))
}

pub fn run(cmd: &Cmd, words: &[String], p: &Parsed, ctx: &Ctx) -> Result<Value> {
    let force = p.has("force");
    let w = |i: usize| words[i].as_str();
    // local checks and file reads happen before any connection is made
    match cmd.path {
        "library" => get(&ctx.api()?, &lib("")),
        "library export" => {
            let path = Path::new(w(0));
            output::check_target(path, force)?;
            let reply = ctx.api()?.call(Method::GET, &lib("/export"), Body::None)?;
            save_binary(&reply, path, force)
        }
        "library import" => {
            let bundle = output::read_json(w(0))?;
            let query = write_query(p, &[])?;
            json_result(&ctx.api()?.call(
                Method::POST,
                &lib(&format!("/import{query}")),
                Body::Json(bundle),
            )?)
        }
        "search" => get(
            &ctx.api()?,
            &lib(&format!("/search{}", query(&[("q", w(0).into())]))),
        ),
        "changes" => {
            let since = p
                .number::<u64>("since")?
                .map(|n| vec![("since", n.to_string())])
                .unwrap_or_default();
            get(&ctx.api()?, &lib(&format!("/changes{}", query(&since))))
        }
        "changeset" => {
            let mut body = output::read_json(w(0))?;
            if !body.is_object() {
                return Err("the changeset must be a JSON object with ops".into());
            }
            body["author"] = json!("agent");
            let api = ctx.api()?;
            if body["base_revision"].is_null() {
                body["base_revision"] = match p.number::<i64>("base-revision")? {
                    Some(n) => json!(n),
                    None => get(&api, &lib(""))?["revision"].clone(),
                };
            }
            json_result(&api.call(Method::POST, &lib("/changesets"), Body::Json(body))?)
        }
        "layout get" => get(&ctx.api()?, &lib("/layout")),
        "layout put" => put_json(ctx, p, &lib("/layout"), w(0), &[]),
        "sprite get" => get(&ctx.api()?, &lib(&format!("/sprites/{}", enc(w(0))))),
        "sprite put" => put_json(ctx, p, &lib(&format!("/sprites/{}", enc(w(0)))), w(1), &[]),
        "sprite delete" => delete(ctx, p, &lib(&format!("/sprites/{}", enc(w(0)))), &[]),
        "anim list" => get(
            &ctx.api()?,
            &lib(&format!("/sprites/{}/animations", enc(w(0)))),
        ),
        "anim get" => get(&ctx.api()?, &anim_path(w(0), w(1), "")),
        "anim put" => put_json(ctx, p, &anim_path(w(0), w(1), ""), w(2), &[]),
        "anim source" => {
            let source = output::read_text(w(2))?;
            let q = write_query(p, &[])?;
            let path = format!("{}{q}", anim_path(w(0), w(1), ""));
            json_result(&ctx.api()?.call(
                Method::PUT,
                &path,
                Body::Json(json!({"source": source})),
            )?)
        }
        "anim delete" => delete(ctx, p, &anim_path(w(0), w(1), ""), &[]),
        "anim baked" => get(&ctx.api()?, &anim_path(w(0), w(1), "/baked")),
        "asset list" => {
            let mut assets = get(&ctx.api()?, &lib(""))?["assets"].clone();
            if let (Some(sprite), Some(list)) = (p.value("sprite"), assets.as_array_mut()) {
                list.retain(|a| a["sprite"].as_str() == Some(sprite));
            }
            Ok(json!({"assets": assets}))
        }
        "asset get" => get(&ctx.api()?, &lib(&format!("/assets/{}", enc(w(0))))),
        "asset image" => {
            let path = PathBuf::from(p.require("out")?);
            output::check_target(&path, force)?;
            let reply = ctx.api()?.call(
                Method::GET,
                &lib(&format!("/assets/{}/image", enc(w(0)))),
                Body::None,
            )?;
            save_binary(&reply, &path, force)
        }
        "asset put" => put_json(ctx, p, &lib(&format!("/assets/{}", enc(w(0)))), w(1), &[]),
        "asset upload" => {
            let id = p.require("id")?;
            let name = p.require("name")?;
            let bytes = image_file(w(0))?;
            let mut asset = json!({"name": name, "png": b64::encode(&bytes)});
            if let Some(sprite) = p.value("sprite") {
                asset["sprite"] = json!(sprite);
            }
            if let Some(grip) = p.value("grip") {
                asset["grip"] = point(grip)?;
            }
            if let Some(hull) = p.value("hull") {
                asset["hull"] = output::json_arg(hull)?;
            }
            let q = write_query(p, &[])?;
            json_result(&ctx.api()?.call(
                Method::PUT,
                &lib(&format!("/assets/{}{q}", enc(id))),
                Body::Json(asset),
            )?)
        }
        "asset delete" => {
            let extra: Vec<_> = if force {
                vec![("force", "true".to_owned())]
            } else {
                vec![]
            };
            delete(ctx, p, &lib(&format!("/assets/{}", enc(w(0)))), &extra)
        }
        "rule list" => Ok(json!({"rules": get(&ctx.api()?, &lib(""))?["rules"].clone()})),
        "rule set" => put_json(ctx, p, &lib(&format!("/rules/{}", enc(w(0)))), w(1), &[]),
        "rule delete" => delete(ctx, p, &lib(&format!("/rules/{}", enc(w(0)))), &[]),
        "reach" => get(
            &ctx.api()?,
            &lib(&format!(
                "/reach{}",
                query(&[("kind", w(0).into()), ("id", w(1).into())])
            )),
        ),
        "cut" => {
            let out = dir_arg(p)?;
            let sheet = image_file(w(0))?;
            let parts = p.value("parts").map(output::json_arg).transpose()?;
            let mut form = Multipart::new();
            form.file("sheet", &file_name(w(0)), "image/png", &sheet);
            if let Some(parts) = parts {
                form.text("parts", &parts.to_string());
            }
            let reply = ctx
                .api()?
                .call(Method::POST, "/v1/images/cut", Body::Multipart(form))?;
            tolerant::save_images(&reply, &out, force)
        }
        "fit" => {
            let out = dir_arg(p)?;
            let height = p.number::<u32>("height")?;
            let mut form = Multipart::new();
            form.file(
                "original",
                &file_name(w(0)),
                "image/png",
                &image_file(w(0))?,
            );
            for part in &words[1..] {
                form.file("parts", &file_name(part), "image/png", &image_file(part)?);
            }
            if let Some(height) = height {
                form.text("height", &height.to_string());
            }
            let reply = ctx
                .api()?
                .call(Method::POST, "/v1/images/fit", Body::Multipart(form))?;
            tolerant::save_images(&reply, &out, force)
        }
        "render" => {
            let path = PathBuf::from(p.require("out")?);
            let frame = p.number::<u32>("frame")?;
            if frame == Some(0) {
                return usage("--frame counts from 1");
            }
            output::check_target(&path, force)?;
            let q = frame
                .map(|f| vec![("frame", f.to_string())])
                .unwrap_or_default();
            let reply = ctx.api()?.call(
                Method::GET,
                &format!("{}{}", anim_path(w(0), w(1), "/render"), query(&q)),
                Body::None,
            )?;
            let mut result = save_binary(&reply, &path, force)?;
            result["frame"] = json!(frame);
            Ok(result)
        }
        "pose" => binary_get(
            ctx,
            p,
            &lib(&format!("/sprites/{}/default-pose", enc(w(0)))),
        ),
        "export" => binary_get(ctx, p, &lib(&format!("/sprites/{}/export", enc(w(0))))),
        "manual" => {
            let path = match words.first() {
                Some(topic)
                    if topic
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') =>
                {
                    format!("/v1/manual/{topic}")
                }
                Some(topic) => return usage(format!("invalid manual topic {topic:?}")),
                None => "/v1/manual".into(),
            };
            let q = p
                .value("query")
                .map(|q| vec![("q", q.to_owned())])
                .unwrap_or_default();
            Ok(tolerant::text_or_json(&ctx.api()?.call(
                Method::GET,
                &format!("{path}{}", query(&q)),
                Body::None,
            )?))
        }
        "skill install" => {
            let dir = match p.value("dir") {
                Some(dir) => PathBuf::from(dir),
                None => default_skill_dir()?,
            };
            let path = dir.join("SKILL.md");
            output::check_target(&path, force)?;
            let reply = ctx
                .api()?
                .call(Method::GET, "/v1/manual/skill", Body::None)?;
            let text = tolerant::skill_markdown(&reply)?;
            output::write_file(&path, text.as_bytes(), force)?;
            Ok(output::saved(&path, text.len()))
        }
        "version" => {
            Ok(json!({"version":env!("SPRITESMITH_VERSION"),"commit":env!("SPRITESMITH_REVISION")}))
        }
        other => Err(format!("command {other} is not implemented").into()),
    }
}

fn anim_path(sprite: &str, clip: &str, tail: &str) -> String {
    lib(&format!(
        "/sprites/{}/animations/{}{tail}",
        enc(sprite),
        enc(clip)
    ))
}

fn put_json(
    ctx: &Ctx,
    p: &Parsed,
    path: &str,
    file: &str,
    extra: &[(&str, String)],
) -> Result<Value> {
    let body = output::read_json(file)?;
    let q = write_query(p, extra)?;
    json_result(
        &ctx.api()?
            .call(Method::PUT, &format!("{path}{q}"), Body::Json(body))?,
    )
}

fn delete(ctx: &Ctx, p: &Parsed, path: &str, extra: &[(&str, String)]) -> Result<Value> {
    let q = write_query(p, extra)?;
    json_result(
        &ctx.api()?
            .call(Method::DELETE, &format!("{path}{q}"), Body::None)?,
    )
}

fn binary_get(ctx: &Ctx, p: &Parsed, path: &str) -> Result<Value> {
    let out = PathBuf::from(p.require("out")?);
    output::check_target(&out, p.has("force"))?;
    save_binary(
        &ctx.api()?.call(Method::GET, path, Body::None)?,
        &out,
        p.has("force"),
    )
}

fn default_skill_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .ok_or("cannot find your home directory; pass --dir DIR")?;
    Ok(PathBuf::from(home)
        .join(".claude")
        .join("skills")
        .join("spritesmith"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn longest_command_wins_and_rest_are_arguments() {
        let words: Vec<String> = ["anim", "source", "hero", "idle", "rig.ts"]
            .map(String::from)
            .to_vec();
        let (cmd, rest) = find(&words).unwrap();
        assert_eq!(
            (cmd.path, rest),
            (
                "anim source",
                vec!["hero".into(), "idle".into(), "rig.ts".into()]
            )
        );
        let words: Vec<String> = ["library"].map(String::from).to_vec();
        assert_eq!(find(&words).unwrap().0.path, "library");
        let words: Vec<String> = ["library", "export", "f.json"].map(String::from).to_vec();
        assert_eq!(find(&words).unwrap().0.path, "library export");
        assert!(find(&["sprite".to_owned()]).is_none());
        assert!(find(&["prompt".to_owned(), "a duck".into()]).is_none());
    }
    #[test]
    fn every_command_has_help_and_a_handler_name() {
        for cmd in COMMANDS {
            assert!(command_help(cmd).contains("usage: spritesmith"));
            assert!(!cmd.about.is_empty() && cmd.min <= cmd.max);
        }
        assert!(help().contains("never overwritten"));
    }
    #[test]
    fn encoding_and_queries() {
        assert_eq!(enc("a b/c"), "a%20b%2Fc");
        let p = Parsed::parse(&["--base-revision".into(), "7".into()]).unwrap();
        assert_eq!(
            write_query(&p, &[("force", "true".into())]).unwrap(),
            "?author=agent&base_revision=7&force=true"
        );
        assert_eq!(point("0.5, 0.9").unwrap(), json!([0.5, 0.9]));
        assert!(point("0.5").is_err() && point("a,b").is_err());
    }
}
