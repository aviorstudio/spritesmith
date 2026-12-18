//! A game keeps selected ZIP exports at content-verified, saved sprite versions.
use crate::{
    Result,
    args::Parsed,
    client::{Api, Body, sha256, workspace_id},
    commands::{Ctx, get},
    history, output,
    working_copy::{local_lock, optional_file, sprite_id, state_dir},
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const MANIFEST: &str = "spritesmith.toml";
const LOCK: &str = "spritesmith.lock";
const PENDING: &str = "sync-pending.json";
const RECEIPT: &str = "installed-exports.json";

fn personal() -> String {
    "personal".into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default = "personal")]
    workspace: String,
    sprites: BTreeMap<String, Sprite>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sprite {
    workspace: Option<String>,
    output: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    workspace: String,
    version: u64,
    output: String,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    schema: u32,
    sprites: BTreeMap<String, Pin>,
}

impl Lock {
    fn empty() -> Self {
        Self {
            schema: 1,
            sprites: BTreeMap::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    previous: Option<Lock>,
    next: Lock,
}

type Receipt = BTreeMap<String, String>;

struct Network<'a> {
    ctx: &'a Ctx,
    apis: BTreeMap<String, Api>,
    token: Option<String>,
    token_binding: Option<String>,
}

impl Network<'_> {
    fn api(&mut self, workspace: &str) -> Result<&Api> {
        if !self.apis.contains_key(workspace) {
            let scope = (workspace != "personal").then_some(workspace);
            let api = if let Some(token) = &self.token {
                Api::export_token(self.ctx.base()?, token, self.token_binding.as_deref())?
            } else {
                self.ctx.api()?
            };
            self.apis.insert(workspace.to_owned(), api.scoped(scope));
        }
        Ok(&self.apis[workspace])
    }

    fn current(&mut self, workspace: &str, id: &str) -> Result<u64> {
        history::current(&get(self.api(workspace)?, &history::path(id, ""))?)
    }

    fn download(&mut self, id: &str, pin: &Pin) -> Result<Vec<u8>> {
        let reply = self.api(&pin.workspace)?.call(
            Method::GET,
            &history::path(id, &format!("/{}/export", pin.version)),
            Body::None,
        )?;
        if !matches!(
            reply.media_type().as_str(),
            "application/zip" | "application/octet-stream"
        ) || !(reply.body.starts_with(b"PK\x03\x04") || reply.body.starts_with(b"PK\x05\x06"))
        {
            return Err(format!(
                "the API did not return a ZIP export for {id} v{}",
                pin.version
            )
            .into());
        }
        Ok(reply.body)
    }
}

fn find_project(dir: Option<&str>) -> Result<PathBuf> {
    if let Some(dir) = dir {
        return Ok(fs::canonicalize(dir)?);
    }
    let cwd = std::env::current_dir()?;
    for dir in cwd.ancestors() {
        if optional_file(&dir.join(MANIFEST))?.is_some() {
            return Ok(dir.to_owned());
        }
    }
    Err("no spritesmith.toml found in this directory or its parents".into())
}

fn valid_path(output: &str) -> bool {
    output.ends_with(".zip")
        && output.len() <= 240
        && output.split('/').all(|component| {
            let base = component
                .split('.')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let device = ["con", "prn", "aux", "nul", "conin$", "conout$"].contains(&base.as_str())
                || ["com", "lpt"].into_iter().any(|p| {
                    base.strip_prefix(p).is_some_and(|n| {
                        matches!(
                            n,
                            "0" | "1"
                                | "2"
                                | "3"
                                | "4"
                                | "5"
                                | "6"
                                | "7"
                                | "8"
                                | "9"
                                | "¹"
                                | "²"
                                | "³"
                        )
                    })
                });
            !device
                && !component.is_empty()
                && !component.ends_with(['.', ' '])
                && !component.starts_with(' ')
                && !matches!(
                    component.to_ascii_lowercase().as_str(),
                    ".git" | ".spritesmith"
                )
                && !component
                    .chars()
                    .any(|ch| ch.is_control() || "<>:\"\\|?*".contains(ch))
        })
}

fn validate_entries<'a>(entries: impl Iterator<Item = (&'a str, &'a str, &'a str)>) -> Result<()> {
    let mut paths = BTreeSet::new();
    for (id, workspace, output) in entries {
        sprite_id(id)?;
        if !workspace_id(workspace) {
            return Err(
                format!("invalid workspace for {id}; use an organization ID or personal").into(),
            );
        }
        if !valid_path(output) {
            return Err(format!(
                "{id} output must be a safe relative .zip path inside the project"
            )
            .into());
        }
        if !paths.insert(output.to_lowercase()) {
            return Err(format!("multiple sprites share output {output}").into());
        }
    }
    for path in &paths {
        if path
            .match_indices('/')
            .any(|(offset, _)| paths.contains(&path[..offset]))
        {
            return Err(format!("sprite output {path} is inside another sprite output").into());
        }
    }
    Ok(())
}

impl Manifest {
    fn entries(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.sprites.iter().map(|(id, sprite)| {
            (
                id.as_str(),
                sprite.workspace.as_deref().unwrap_or(&self.workspace),
                sprite.output.as_str(),
            )
        })
    }
}

impl Lock {
    fn validate(&self) -> Result<()> {
        if self.schema != 1 {
            return Err(format!("unsupported spritesmith.lock schema {}", self.schema).into());
        }
        validate_entries(
            self.sprites
                .iter()
                .map(|(id, pin)| (id.as_str(), pin.workspace.as_str(), pin.output.as_str())),
        )?;
        for (id, pin) in &self.sprites {
            if pin.version == 0
                || pin.sha256.len() != 64
                || !pin
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(
                    format!("invalid version or SHA-256 for {id} in spritesmith.lock").into(),
                );
            }
        }
        Ok(())
    }

    fn matches(&self, manifest: &Manifest) -> bool {
        self.sprites.len() == manifest.sprites.len()
            && manifest.entries().all(|(id, workspace, output)| {
                self.sprites
                    .get(id)
                    .is_some_and(|pin| pin.workspace == workspace && pin.output == output)
            })
    }
}

fn read_toml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = output::read_text(
        path.to_str()
            .ok_or("game manifests require a UTF-8 project path")?,
    )?;
    toml::from_str(&text).map_err(|e| format!("invalid {}: {e}", path.display()).into())
}

fn destination(root: &Path, relative: &str, create: bool) -> Result<PathBuf> {
    let mut target = root.to_path_buf();
    let mut segments = relative.split('/').peekable();
    while let Some(segment) = segments.next() {
        target.push(segment);
        if segments.peek().is_none() {
            optional_file(&target)?;
            break;
        }
        match target.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => return Err(format!("{} must be a real directory", target.display()).into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if create {
                    match fs::create_dir(&target) {
                        Ok(()) => {}
                        Err(e)
                            if e.kind() == io::ErrorKind::AlreadyExists
                                && target.symlink_metadata()?.is_dir() => {}
                        Err(e) => return Err(e.into()),
                    }
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(target)
}

fn file_hash(path: &Path) -> Result<Option<String>> {
    if optional_file(path)?.is_none() {
        return Ok(None);
    }
    let mut context = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA256);
    let mut file = fs::File::open(path)?;
    let mut chunk = [0; 64 << 10];
    loop {
        let n = file.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        context.update(&chunk[..n]);
    }
    Ok(Some(
        context
            .finish()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
    ))
}

fn output_state(
    target: &Path,
    output: &str,
    wanted_hash: &str,
    original: &BTreeSet<(&str, &str)>,
) -> Result<(bool, Option<String>)> {
    let existing = file_hash(target)?;
    let correct = existing.as_deref() == Some(wanted_hash);
    if !correct
        && existing
            .as_deref()
            .is_some_and(|hash| !original.contains(&(output, hash)))
    {
        return Err(format!(
            "{} contains untracked or locally changed bytes. Move it aside before syncing",
            target.display()
        )
        .into());
    }
    Ok((correct, existing))
}

struct Install {
    id: String,
    output: String,
    existing: Option<String>,
    staged: NamedTempFile,
}

fn prepare(
    root: &Path,
    manifest: &Manifest,
    existing: &Lock,
    receipt: &Receipt,
    resume: Option<&Lock>,
    network: &mut Network<'_>,
    update: Option<Option<&str>>,
) -> Result<(Lock, Vec<Install>)> {
    let originals: BTreeSet<_> = existing
        .sprites
        .values()
        .map(|p| (p.output.as_str(), p.sha256.as_str()))
        .chain(
            receipt
                .iter()
                .map(|(path, digest)| (path.as_str(), digest.as_str())),
        )
        .collect();
    let mut plan = Lock::empty();
    let mut installs = Vec::new();
    for (id, workspace, output) in manifest.entries() {
        let mut pin = if let Some(resume) = resume {
            resume.sprites[id].clone()
        } else {
            let old = existing
                .sprites
                .get(id)
                .filter(|p| p.workspace == workspace);
            let advance = update.is_some_and(|target| target.is_none_or(|target| target == id));
            let version = match old.filter(|_| !advance) {
                Some(p) => p.version,
                None => network.current(workspace, id)?,
            };
            if old.is_some_and(|p| version < p.version) {
                return Err(format!("the current version of {id} is older than its pin. Check the API base and workspace").into());
            }
            Pin {
                workspace: workspace.to_owned(),
                version,
                output: output.to_owned(),
                sha256: old
                    .filter(|p| p.version == version)
                    .map(|p| p.sha256.clone())
                    .unwrap_or_default(),
            }
        };
        let target = destination(root, output, false)?;
        let (correct, previous) = if pin.sha256.is_empty() {
            (false, None)
        } else {
            output_state(&target, output, &pin.sha256, &originals)?
        };
        if !correct {
            let bytes = network.download(id, &pin)?;
            let digest = sha256(&bytes);
            if !pin.sha256.is_empty() && pin.sha256 != digest {
                return Err(format!(
                    "SHA-256 mismatch for {id} v{}; expected {}, got {digest}",
                    pin.version, pin.sha256
                )
                .into());
            }
            let (already_installed, previous) = if pin.sha256.is_empty() {
                output_state(&target, output, &digest, &originals)?
            } else {
                (false, previous)
            };
            pin.sha256 = digest;
            if !already_installed {
                let target = destination(root, output, true)?;
                let mut staged =
                    NamedTempFile::new_in(target.parent().expect("project output parent"))?;
                staged.write_all(&bytes)?;
                staged.as_file().sync_all()?;
                installs.push(Install {
                    id: id.to_owned(),
                    output: output.to_owned(),
                    existing: previous,
                    staged,
                });
            }
        }
        plan.sprites.insert(id.to_owned(), pin);
    }
    Ok((plan, installs))
}

fn install_outputs(root: &Path, installs: Vec<Install>) -> Result<Vec<String>> {
    let mut installed = Vec::new();
    for item in installs {
        let target = destination(root, &item.output, false)?;
        if file_hash(&target)? != item.existing {
            return Err(format!("{} changed during sync", target.display()).into());
        }
        if item.existing.is_some() {
            item.staged.persist(&target)?;
        } else {
            item.staged.persist_noclobber(&target)?;
        }
        #[cfg(unix)]
        fs::File::open(target.parent().expect("project output parent"))?.sync_all()?;
        installed.push(item.id);
    }
    Ok(installed)
}

pub fn run(command: &str, ctx: &Ctx, flags: &Parsed, selected: Option<&str>) -> Result<Value> {
    let root = find_project(flags.value("dir"))?;
    let manifest_path = root.join(MANIFEST);
    let lock_path = root.join(LOCK);
    optional_file(&manifest_path)?
        .ok_or_else(|| format!("{} is missing", manifest_path.display()))?;
    let original_manifest = file_hash(&manifest_path)?;
    let manifest: Manifest = read_toml(&manifest_path)?;
    validate_entries(manifest.entries())?;
    if let Some(id) = selected
        && !manifest.sprites.contains_key(id)
    {
        return output::usage(format!("{id:?} is not in the project manifest"));
    }
    let token = if command == "sync" {
        match std::env::var("SPRITESMITH_EXPORT_TOKEN") {
            Ok(token) if flags.has("locked") => Some(token),
            Ok(_) => {
                return output::usage(
                    "use SPRITESMITH_EXPORT_TOKEN with spritesmith sync --locked",
                );
            }
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("SPRITESMITH_EXPORT_TOKEN has an invalid format".into());
            }
            Err(std::env::VarError::NotPresent) => None,
        }
    } else {
        None
    };
    let mut network = Network {
        ctx,
        apis: BTreeMap::new(),
        token,
        token_binding: std::env::var("SPRITESMITH_EXPORT_TOKEN_API_BASE").ok(),
    };
    if command == "outdated" {
        let existing =
            load_lock(&lock_path)?.ok_or("spritesmith.lock is missing. Run spritesmith sync")?;
        if !existing.matches(&manifest) {
            return Err(
                "spritesmith.lock does not match spritesmith.toml. Run spritesmith sync".into(),
            );
        }
        let mut outdated = Vec::new();
        for (id, pin) in &existing.sprites {
            let latest = network.current(&pin.workspace, id)?;
            if latest > pin.version {
                outdated.push(json!({"id":id,"workspace":pin.workspace,"pinned":pin.version,"current":latest}));
            }
        }
        return Ok(json!({"outdated":outdated}));
    }

    let state = state_dir(&root)?;
    let _guard = local_lock(&state, "project.lock")?;
    let loaded = load_lock(&lock_path)?;
    let existing = loaded.clone().unwrap_or_else(Lock::empty);
    let locked = flags.has("locked");
    if locked && (loaded.is_none() || !existing.matches(&manifest)) {
        return Err("spritesmith.lock does not match spritesmith.toml. Run spritesmith sync without --locked locally".into());
    }
    let pending_path = state.join(PENDING);
    let receipt_path = state.join(RECEIPT);
    let receipt = if optional_file(&receipt_path)?.is_some() {
        serde_json::from_slice(&fs::read(&receipt_path)?)?
    } else {
        Receipt::new()
    };
    let pending = if optional_file(&pending_path)?.is_some() {
        let pending: Pending = serde_json::from_slice(&fs::read(&pending_path)?)?;
        pending.next.validate()?;
        if loaded.as_ref() == Some(&pending.next) {
            fs::remove_file(&pending_path)?;
            None
        } else if pending.previous == loaded && pending.next.matches(&manifest) && !locked {
            Some(pending)
        } else {
            return Err("an interrupted sync needs its original manifest and lock. Restore them and run spritesmith sync".into());
        }
    } else {
        None
    };
    let (plan, installs) = prepare(
        &root,
        &manifest,
        &existing,
        &receipt,
        pending.as_ref().map(|p| &p.next),
        &mut network,
        (command == "update").then_some(selected),
    )?;
    if file_hash(&manifest_path)? != original_manifest || load_lock(&lock_path)? != loaded {
        return Err(
            "the game manifest or lock changed during sync. Run sync again for the current files"
                .into(),
        );
    }
    let lock_changed = loaded.as_ref() != Some(&plan);
    if lock_changed && pending.is_none() {
        let pending = Pending {
            previous: loaded.clone(),
            next: plan.clone(),
        };
        output::write_atomic(&pending_path, &serde_json::to_vec(&pending)?, false)?;
    }
    let installed = install_outputs(&root, installs)?;
    if lock_changed {
        let data = toml::to_string_pretty(&plan)?;
        output::write_atomic(&lock_path, data.as_bytes(), loaded.is_some())?;
        fs::remove_file(pending_path)?;
    }
    let installed_receipt = plan
        .sprites
        .values()
        .map(|p| (p.output.clone(), p.sha256.clone()))
        .collect::<Receipt>();
    if installed_receipt != receipt {
        output::write_atomic(
            &receipt_path,
            &serde_json::to_vec(&installed_receipt)?,
            true,
        )?;
    }
    Ok(
        json!({"lock":LOCK,"lock_changed":lock_changed,"installed":installed,"sprites":plan.sprites}),
    )
}

fn load_lock(path: &Path) -> Result<Option<Lock>> {
    if optional_file(path)?.is_none() {
        return Ok(None);
    }
    let lock: Lock = read_toml(path)?;
    lock.validate()?;
    Ok(Some(lock))
}
