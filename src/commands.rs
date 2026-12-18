//! The command table (also the source of every `--help` text) and one handler per command.
use crate::{
    Result,
    args::Parsed,
    b64,
    client::{Api, ApiBase, Body, Multipart},
    frame, history, login,
    output::{self, usage},
    project,
    session::Store,
    skill, source, tolerant, working_copy,
};
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::BTreeMap;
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

const WRITE: &str = "Every write is sent as author=agent, so the web editor shows it as an agent changeset. By default it applies on top of the latest library revision; --base-revision N applies it against revision N and the server checks for conflicting edits since that revision. The answer is the committed changeset.";
const INPUT: &str = "FILE is a path to a JSON file, or - to read standard input.";

pub const COMMANDS: &[Cmd] = &[
    Cmd {
        path: "login",
        args: "",
        min: 0,
        max: 0,
        flags: &["no-browser"],
        about: "Sign in through the browser",
        help: "Opens the verification page and displays a one-time code on stderr. Approve the request using your Spritesmith account. Use --no-browser to print the URL and code on a remote terminal.",
    },
    Cmd {
        path: "logout",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "Revoke and remove the saved sign-in",
        help: "Revokes the saved session with Spritesmith and removes it from this device. If the API is unreachable, run it again when the connection returns.",
    },
    Cmd {
        path: "whoami",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "Show your signed-in account",
        help: "Shows the username, workspace memberships and expiration of your session.",
    },
    Cmd {
        path: "workspace list",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "List organizational workspaces and show the current selection",
        help: "Lists the organizations associated with this account and shows which workspace commands use.",
    },
    Cmd {
        path: "workspace use",
        args: "ID|NAME|personal",
        min: 1,
        max: 1,
        flags: &[],
        about: "Select a personal or organizational workspace",
        help: "Select an organization by ID or exact name, or personal for your own workspace. An explicit organization in --api or SPRITESMITH_API_BASE takes precedence.",
    },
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
        about: "Import an editable library or sprite bundle",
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
        path: "pull",
        args: "ID [--out FILE.ts]",
        min: 1,
        max: 1,
        flags: &["out", "force"],
        about: "Pull a sprite into an editable working copy",
        help: "Writes ID.spritesmith.ts (or --out FILE.ts) and remembers its source, workspace and revision locally. Use --force to replace an existing working copy.",
    },
    Cmd {
        path: "push",
        args: "ID [FILE.ts]",
        min: 1,
        max: 2,
        flags: &["batch", "session", "summary", "propose"],
        about: "Push changes from a pulled working copy",
        help: "Commits changed sprite metadata and clips from ID.spritesmith.ts (or FILE.ts). Use --propose to send the edits to the Studio for review. Uses the workspace and revision recorded by pull and releases short reservations after a direct write. Reuse --batch ID and --session ID to group changes across working copies. --summary TEXT appears in history.",
    },
    Cmd {
        path: "proposals",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "List sprite changes awaiting review",
        help: "Lists proposals in the selected workspace. Review them in Studio.",
    },
    Cmd {
        path: "history",
        args: "ID [--before VERSION] [--limit N]",
        min: 1,
        max: 1,
        flags: &["before", "limit"],
        about: "List saved versions of a sprite",
        help: "Prints versions, authors, summaries, checkpoints and the current library revision. Pass the returned nextBefore as --before to see older entries.",
    },
    Cmd {
        path: "diff",
        args: "ID FROM TO",
        min: 3,
        max: 3,
        flags: &[],
        about: "Compare two saved versions of a sprite",
        help: "Compares sprite properties, animations, artwork and rules. Versions use the form v12 or 12.",
    },
    Cmd {
        path: "checkpoint",
        args: "ID NAME",
        min: 2,
        max: 2,
        flags: &["session"],
        about: "Name the current version of a sprite",
        help: "Adds a checkpoint name to the current saved version.",
    },
    Cmd {
        path: "restore",
        args: "ID VERSION",
        min: 2,
        max: 2,
        flags: &["clip", "asset", "confirm", "expected-revision", "session"],
        about: "Preview or restore a saved version of a sprite",
        help: "Prints a dry-run by default. Approve and apply a whole-sprite restore in Studio History. For a partial restore, select --clip CLIP or --asset ASSET, then pass --confirm --expected-revision REV once the person has approved that preview.",
    },
    Cmd {
        path: "sync",
        args: "[--locked]",
        min: 0,
        max: 0,
        flags: &["locked", "dir"],
        about: "Sync game exports at the versions in spritesmith.lock",
        help: "Finds spritesmith.toml in this project or --dir DIR. Creates pins for new entries and verifies each export's SHA-256. Use --locked in CI to require an existing lock that matches the manifest.",
    },
    Cmd {
        path: "outdated",
        args: "",
        min: 0,
        max: 0,
        flags: &["dir"],
        about: "Show game exports with newer saved versions",
        help: "Compares spritesmith.lock with current workspace versions without changing files. Use --dir DIR to select a project.",
    },
    Cmd {
        path: "update",
        args: "[ID]",
        min: 0,
        max: 1,
        flags: &["dir"],
        about: "Advance game export pins and sync the resulting files",
        help: "Pins current versions for all configured sprites, or for ID, and syncs the resulting exports. Use --dir DIR to select a project.",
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
        flags: &["base-revision", "batch", "session"],
        about: "Commit several operations as one changeset",
        help: "Posts a changeset: JSON {\"summary\": TEXT, \"ops\": [...], \"base_revision\": N}. base_revision defaults to the latest revision (or --base-revision). \"author\":\"agent\" is added for you. Use --batch ID to group related writes and --session ID to identify your writer session.",
    },
    Cmd {
        path: "context list",
        args: "",
        min: 0,
        max: 0,
        flags: &[],
        about: "List editor sessions sharing context",
        help: "Lists the editor sessions that are sharing context with your account.",
    },
    Cmd {
        path: "context get",
        args: "SESSION",
        min: 1,
        max: 1,
        flags: &[],
        about: "Read an editor session's shared context",
        help: "Reads the selected editor session's shared context without moving its view.",
    },
    Cmd {
        path: "reservation acquire",
        args: "SESSION RESOURCE",
        min: 2,
        max: 2,
        flags: &[],
        about: "Acquire or refresh an editing reservation",
        help: "Acquires a 60-second reservation for a writer session. Repeat the command with the same session and resource to renew it. An animation resource is named like anim:hero/walk.",
    },
    Cmd {
        path: "reservation release",
        args: "SESSION RESOURCE",
        min: 2,
        max: 2,
        flags: &[],
        about: "Release your editing reservation",
        help: "Releases a writer session's reservation for RESOURCE, for example anim:hero/walk.",
    },
    Cmd {
        path: "undo",
        args: "BATCH SESSION",
        min: 2,
        max: 2,
        flags: &["preview", "expected-revision"],
        about: "Undo a batch of changes",
        help: "Requests undo for the specified batch using your writer session and the agent author. --preview lists entries that can be undone and later edits that would be skipped. Use --expected-revision REV to apply against the revision from a preview.",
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
        path: "sprite list",
        args: "[--static]",
        min: 0,
        max: 0,
        flags: &["static"],
        about: "List sprites in the library",
        help: "Lists sprite records. Use --static for sprites with exactly one animation containing exactly one frame, labeled Static in Studio.",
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
        path: "sprite frame",
        args: "SPRITE [--width PX] [--height PX] [--anchor-x X] [--anchor-y Y] [--reset]",
        min: 1,
        max: 1,
        flags: &[
            "width",
            "height",
            "anchor-x",
            "anchor-y",
            "reset",
            "base-revision",
        ],
        about: "Read or set the output frame shared by every animation",
        help: "With no options, prints the output size, effective anchor and current revision. Change any dimension or effective anchor coordinate to update the shared output frame. Dimensions are whole pixels from 8 to 2048 and anchor coordinates can be fractional. Use --reset to restore the full rig canvas. The frame changes where artwork is cropped, while the original rig canvas and anchor still control drawing.",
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
        about: "Delete a sprite, its parts and its animations",
        help: "Deletes the sprite, its parts and its animations.",
    },
    Cmd {
        path: "sprite bundle",
        args: "ID --out FILE.json",
        min: 1,
        max: 1,
        flags: &["out", "force"],
        about: "Download an editable sprite bundle",
        help: "Saves a spritesmith.library@1 JSON bundle with the sprite, its parts and their artwork and rules, and its animation source and frame edits. Use `library import` to load the bundle. Use --force to replace an existing local file.",
    },
    Cmd {
        path: "sprite source pull",
        args: "ID --out FILE.ts",
        min: 1,
        max: 1,
        flags: &["out", "force"],
        about: "Save sprite source and report the revision",
        help: "Saves a sprite and all its animations as one TypeScript document, including frame edits. The result includes the library revision to use when pushing. Use --force to replace an existing local file.",
    },
    Cmd {
        path: "sprite source push",
        args: "ID FILE.ts|- --base-revision N",
        min: 2,
        max: 2,
        flags: &["base-revision", "batch", "session"],
        about: "Commit sprite source against the revision you read",
        help: "Validates the source document and submits it against the revision from pull. Use --batch ID to group related writes and --session ID to identify your writer session. The result is the committed changeset.",
    },
    Cmd {
        path: "sprite source inspect",
        args: "FILE.ts|-",
        min: 1,
        max: 1,
        flags: &[],
        about: "Inspect a local sprite source document",
        help: "Validates the file shape and prints the sprite and its animation definitions as JSON. This runs offline and reads the document without evaluating the rig code.",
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
        help: "Lists the parts (assets) from the library overview. Use --sprite ID to list only that sprite's parts.",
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
        help: "Creates or updates an asset from JSON. New assets require a name, sprite and base64 PNG or an accessible image digest. Updates keep the existing sprite and any omitted fields. An explicit null clears grip or hull. Use `asset upload` to send a PNG file instead.",
    },
    Cmd {
        path: "asset upload",
        args: "FILE.png",
        min: 1,
        max: 1,
        flags: &["id", "name", "sprite", "grip", "hull", "base-revision"],
        about: "Upload a PNG file as an asset",
        help: "Uploads FILE.png (real alpha) as asset --id ID with display --name NAME. New parts require --sprite SPRITE_ID. Updating an image keeps its sprite, so you may omit --sprite. Set --grip X,Y as fractions of the picture or --hull as a JSON array of [x,y] points, inline or as a file path.",
    },
    Cmd {
        path: "asset copy",
        args: "SOURCE --sprite DESTINATION --id NEW_ID",
        min: 1,
        max: 1,
        flags: &["sprite", "id", "base-revision", "session"],
        about: "Copy a part to a sprite under a new ID",
        help: "Creates a part owned by DESTINATION with the source part's image, editable art, metadata and rule. NEW_ID must be unique in the library. Edit the copy independently and use its ID in the destination's rigs or frame edits. Use --session ID to identify your writer session.",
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
        about: "Which clips use a sprite's part",
        help: "Use `reach asset ID` to see the clips affected by changes to a part or its rule.",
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
        about: "Export rendered sprite sheets as a zip",
        help: "Saves the sprite's PNG sheets and timing manifest to --out FILE.zip (required). Use --force to replace an existing local file.",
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
        about: "Install the bundled agent skill as SKILL.md",
        help: "Writes the bundled skill to DIR/SKILL.md offline. DIR defaults to ~/.claude/skills/spritesmith. An existing SKILL.md is never overwritten unless --force (use it to update).",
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
    if cmd.flags.contains(&"base-revision") && cmd.path != "sprite source push" {
        text.push_str(&format!("\n{WRITE}\n"));
    }
    if cmd.args.contains("FILE|-") {
        text.push_str(&format!("\n{INPUT}\n"));
    }
    if cmd.args.contains("FILE.ts|-") || cmd.path == "anim source" {
        text.push_str("\nFILE.ts is a path to a TypeScript file, or - to read standard input.\n");
    }
    text.push_str("\nOutput: one JSON result on stdout; diagnostics on stderr; exit 2 for bad syntax, 1 for failure.\n");
    text
}

pub fn help() -> String {
    let mut text = String::from(
        "usage: spritesmith COMMAND [args] [flags]\n\nspritesmith manages your Spritesmith library from the shell, so your own coding agent can create and edit sprites, parts and animations. Images come from you: make originals and parts sheets with your own tools, then upload PNGs. Run `spritesmith skill install` to install the bundled workflow offline and `spritesmith manual` for hosted rig, edit, parts and review guidance.\n\nCommands (run `spritesmith COMMAND --help` for details):\n",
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
        "  help [COMMAND]  show this text, or one command's help\n\nFlags on every command:\n  --json                      accepted for compatibility; every command prints JSON\n  --api URL                   API base (default {default}; SPRITESMITH_API_BASE overrides the default)\n  --help, -h                  help for a command\n\nFlags may appear anywhere. FILE arguments take a path, or - for standard input. `--` ends flags.\n\nOutput:\n  Every command prints one JSON result on stdout: {{\"v\":1,\"ok\":true,\"result\":...}} or\n  {{\"v\":1,\"ok\":false,\"error\":{{\"code\":...,\"message\":...}}}}. Diagnostics go to stderr.\n  Exit status 0 success, 1 failure, 2 bad syntax. Server error text (for example rig compile\n  errors) is passed through verbatim.\n  Use --force to replace an existing command output. Project sync verifies lockfile hashes. Frames are numbered from 1.\n\nAuthentication:\n  Run `spritesmith login` to approve the CLI in a browser. On a remote terminal use\n  `spritesmith login --no-browser` and visit the URL on another device.\n  Use `spritesmith whoami` to confirm your account and `spritesmith logout` to revoke this session.\n  SPRITESMITH_CONFIG_DIR overrides the local configuration directory.\n\nTypical session:\n  spritesmith login\n  spritesmith skill install\n  spritesmith manual\n  spritesmith library\n  spritesmith pull hero\n  spritesmith sprite source inspect hero.spritesmith.ts\n  spritesmith push hero --propose\n  spritesmith render hero idle --out idle.png\n",
        default = crate::client::DEFAULT_API
    ));
    text
}

/// Where a command's API connection comes from; created only after local inputs have been read.
pub struct Ctx {
    pub api: Option<String>,
}
impl Ctx {
    pub fn base(&self) -> Result<ApiBase> {
        let base = self
            .api
            .clone()
            .or_else(|| {
                std::env::var("SPRITESMITH_API_BASE")
                    .ok()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_else(|| crate::client::DEFAULT_API.into());
        ApiBase::parse(&base)
    }

    pub fn api(&self) -> Result<Api> {
        let base = self.base()?;
        let session = Store::new(&base.origin)?.load()?;
        Api::new(base, session)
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

pub fn get(api: &Api, path: &str) -> Result<Value> {
    json_result(&api.call(Method::GET, path, Body::None)?)
}

fn collaboration_fields(body: &mut Value, flags: &Parsed) -> Result<()> {
    for name in ["batch", "session"] {
        if flags.value(name).is_some() {
            body[name] = json!(flags.require(name)?);
        }
    }
    Ok(())
}

fn commit_changeset(ctx: &Ctx, p: &Parsed, mut body: Value) -> Result<Value> {
    if !body.is_object() {
        return Err("the changeset must be a JSON object with ops".into());
    }
    body["author"] = json!("agent");
    collaboration_fields(&mut body, p)?;
    let base_revision = p.number::<i64>("base-revision")?;
    let api = ctx.api()?;
    if body["base_revision"].is_null() {
        body["base_revision"] = match base_revision {
            Some(n) => json!(n),
            None => get(&api, &lib(""))?["revision"].clone(),
        };
    }
    json_result(&api.call(Method::POST, &lib("/changesets"), Body::Json(body))?)
}

fn list_sprites(mut library: Value, static_only: bool) -> Result<Value> {
    if static_only {
        let animations = library["animations"]
            .as_array()
            .ok_or("the API answered without animation metadata")?;
        let mut static_sprites = BTreeMap::new();
        for animation in animations {
            if let Some(sprite) = animation["sprite"].as_str() {
                static_sprites
                    .entry(sprite)
                    .and_modify(|is_static| *is_static = false)
                    .or_insert(animation["n"].as_u64() == Some(1));
            }
        }
        let sprites = library["sprites"]
            .as_array()
            .ok_or("the API answered without sprite metadata")?;
        let filtered: Vec<_> = sprites
            .iter()
            .filter(|sprite| {
                sprite["id"]
                    .as_str()
                    .is_some_and(|id| static_sprites.get(id) == Some(&true))
            })
            .collect();
        return Ok(json!({"sprites": filtered}));
    }
    Ok(json!({"sprites": library["sprites"].take()}))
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
        "login" => login::login(ctx.base()?, p.has("no-browser")),
        "logout" => login::logout(ctx.base()?),
        "whoami" => login::whoami(ctx.base()?),
        "workspace list" => login::workspace(ctx.base()?, None),
        "workspace use" => login::workspace(ctx.base()?, Some(w(0))),
        "library" => get(&ctx.api()?, &lib("")),
        "pull" => working_copy::pull(ctx, p, w(0)),
        "push" => working_copy::push(ctx, p, w(0), words.get(1).map(String::as_str)),
        "proposals" => get(&ctx.api()?, &lib("/proposals")),
        "history" | "diff" | "checkpoint" | "restore" => history::run(cmd.path, ctx, p, words),
        "sync" | "outdated" | "update" => {
            project::run(cmd.path, ctx, p, words.first().map(String::as_str))
        }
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
        "changeset" => commit_changeset(ctx, p, output::read_json(w(0))?),
        "context list" => get(&ctx.api()?, &lib("/context")),
        "context get" => get(
            &ctx.api()?,
            &lib(&format!("/context{}", query(&[("session", w(0).into())]))),
        ),
        "reservation acquire" | "reservation release" => {
            let method = if cmd.path == "reservation acquire" {
                Method::POST
            } else {
                Method::DELETE
            };
            json_result(&ctx.api()?.call(
                method,
                &lib("/reservations"),
                Body::Json(json!({"session": w(0), "resource": w(1)})),
            )?)
        }
        "undo" => {
            let mut body = json!({"batch": w(0), "session": w(1), "author": "agent"});
            if p.has("preview") {
                body["preview"] = json!(true);
            }
            if let Some(revision) = p.number::<u64>("expected-revision")? {
                if p.has("preview") {
                    return usage("--expected-revision applies when committing the undo");
                }
                body["base_revision"] = json!(revision);
            }
            json_result(
                &ctx.api()?
                    .call(Method::POST, &lib("/undo"), Body::Json(body))?,
            )
        }
        "layout get" => get(&ctx.api()?, &lib("/layout")),
        "layout put" => put_json(ctx, p, &lib("/layout"), w(0), &[]),
        "sprite list" => list_sprites(get(&ctx.api()?, &lib(""))?, p.has("static")),
        "sprite get" => get(&ctx.api()?, &lib(&format!("/sprites/{}", enc(w(0))))),
        "sprite frame" => sprite_frame(ctx, p, w(0)),
        "sprite put" => put_json(ctx, p, &lib(&format!("/sprites/{}", enc(w(0)))), w(1), &[]),
        "sprite delete" => delete(ctx, p, &lib(&format!("/sprites/{}", enc(w(0)))), &[]),
        "sprite bundle" => binary_get(ctx, p, &lib(&format!("/sprites/{}/bundle", enc(w(0))))),
        "sprite source pull" => {
            let path = Path::new(p.require("out")?);
            output::check_target(path, force)?;
            let reply = get(&ctx.api()?, &sprite_source_path(w(0)))?;
            let source = reply["source"]
                .as_str()
                .ok_or("the API answered without sprite source text")?;
            let revision = reply["revision"]
                .as_i64()
                .filter(|n| *n >= 0)
                .ok_or("the API answered without a valid library revision")?;
            output::write_file(path, source.as_bytes(), force)?;
            let mut result = output::saved(path, source.len());
            result["revision"] = json!(revision);
            Ok(result)
        }
        "sprite source push" => {
            p.require("base-revision")?;
            let q = write_query(p, &[])?;
            let source = output::read_text(w(1))?;
            let document = source::validate_write(&source)?;
            if document["id"].as_str() != Some(w(0)) {
                return Err(format!(
                    "sprite source id {} does not match {:?}",
                    document["id"],
                    w(0)
                )
                .into());
            }
            let mut body = json!({"source": source});
            collaboration_fields(&mut body, p)?;
            json_result(&ctx.api()?.call(
                Method::PUT,
                &format!("{}{q}", sprite_source_path(w(0))),
                Body::Json(body),
            )?)
        }
        "sprite source inspect" => source::inspect(&output::read_text(w(0))?),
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
        "asset copy" => {
            let source = w(0);
            let sprite = p.require("sprite")?;
            let id = p.require("id")?;
            commit_changeset(
                ctx,
                p,
                json!({
                    "summary": format!("Copy part {source} to {sprite} as {id}"),
                    "ops": [{"op": "asset.copy", "from": source, "sprite": sprite, "id": id}]
                }),
            )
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
            output::write_file(&path, skill::MARKDOWN.as_bytes(), force)?;
            Ok(output::saved(&path, skill::MARKDOWN.len()))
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

fn sprite_frame(ctx: &Ctx, p: &Parsed, id: &str) -> Result<Value> {
    let edit = frame::Edit::parse(p)?;
    let requested_revision = p.number::<i64>("base-revision")?;
    if !edit.changes_frame() && requested_revision.is_some() {
        return usage("--base-revision requires a frame change");
    }
    let api = ctx.api()?;
    let library = get(&api, &lib(""))?;
    let revision = library["revision"]
        .as_i64()
        .filter(|revision| *revision >= 0)
        .ok_or("the API answered without a valid library revision")?;
    let mut sprite = library["sprites"]
        .as_array()
        .ok_or("the API answered without sprite records")?
        .iter()
        .find(|sprite| sprite["id"].as_str() == Some(id))
        .cloned()
        .ok_or_else(|| format!("sprite {id:?} was not found in the library"))?;
    let mut frame = frame::Frame::read(&sprite)?;
    if !edit.changes_frame() {
        return Ok(frame.result(id, revision));
    }
    frame.apply(edit)?;
    sprite["edge"] = frame.edge_json();
    let record = sprite.as_object_mut().expect("validated sprite record");
    record.remove("revision");
    record.remove("updated");
    let base_revision = requested_revision.unwrap_or(revision);
    let q = query(&[
        ("author", "agent".into()),
        ("base_revision", base_revision.to_string()),
    ]);
    let saved = json_result(&api.call(
        Method::PUT,
        &lib(&format!("/sprites/{}{q}", enc(id))),
        Body::Json(sprite),
    )?)?;
    let revision = saved["revision"]
        .as_i64()
        .filter(|revision| *revision >= 0)
        .ok_or("the API committed the frame without returning a valid revision")?;
    let mut result = frame.result(id, revision);
    result["changeset"] = saved;
    Ok(result)
}

pub fn sprite_source_path(sprite: &str) -> String {
    lib(&format!("/sprites/{}/source", enc(sprite)))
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
        assert!(help().contains("Project sync verifies lockfile hashes"));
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
