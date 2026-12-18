<!-- Generated from private documentation source. Do not edit directly. Source SHA256: 665a094ca03642108916fb8778acf621908792dd8af0006175f6bedb11933a6b -->

# spritesmith

Command-line client for your Spritesmith library. It lets your own coding agent (Claude Code, Codex, anything with a shell) create and edit sprites, parts and animations on the hosted API, and look at renders, while the web app shows each change live as an agent changeset.

Your agent makes originals and parts sheets with its own tools and uploads PNGs. Spritesmith prepares parts, runs animation rigs, renders previews and exports sprites. Sign the CLI into your Spritesmith account to access your hosted library.

## Install

Linux and macOS (x86_64 or arm64), using prebuilt binaries:

With curl:

```sh
curl -fsSL https://spritesmith.ai/install | sh
```

Or with mise:

```sh
mise use --global github:aviorstudio/spritesmith@latest
```

The shell installer installs to `~/.local/bin`; add that directory to your PATH if necessary. Mise manages its own installation directory and PATH through its shell activation. For Windows x86_64, download `spritesmith_Windows_x86_64.zip` from [GitHub Releases](https://github.com/aviorstudio/spritesmith/releases). Run `spritesmith --version` to check the installed build.

## Configure

Run `spritesmith login` and enter the displayed code on the verification page. For a remote terminal, run `spritesmith login --no-browser` and use the URL and code from that terminal in your browser. Run `spritesmith whoami` to confirm your account and `spritesmith logout` to revoke this device's session.

Use `spritesmith workspace list` to see your organizations and `spritesmith workspace use ID` to select one by ID or exact name. Use `spritesmith workspace use personal` to return to your personal library.

The API defaults to `https://api.spritesmith.ai`. Set `SPRITESMITH_API_BASE` for a shell or use `--api URL` for one command. An explicit `/orgs/ID` in the API base takes precedence over the saved workspace. Use HTTPS for hosted APIs or HTTP on loopback for local development.

## Use it with your agent

```sh
spritesmith skill install        # writes ~/.claude/skills/spritesmith/SKILL.md (--dir DIR for another agent)
spritesmith manual               # topic index; `manual TOPIC [--query TEXT]` reads one topic
```

The CLI installs the bundled skill offline. Use `--force` to update an existing copy. The hosted manual covers rigs, edits, parts and review. Every command has `--help`.

## Work on a sprite

```sh
spritesmith pull beacon                                   # writes beacon.spritesmith.ts
spritesmith push beacon --summary "Slow the idle bob"
spritesmith push beacon --propose --summary "Try a longer walk"
spritesmith proposals
```

`pull` writes an editable TypeScript working copy and records its revision and workspace in an adjacent `.spritesmith/` directory. Give each agent its own file with `--out FILE.ts`, and use `--force` to replace an existing working copy. `push` compares the file with what was pulled and commits only the changed sprite properties and clips. It holds editing reservations during a direct write and releases them afterwards. Reuse `--session ID --batch ID` to group changes across working copies. `--propose` sends the edits to Studio for review instead of committing them, and `proposals` lists the changes waiting for review. If a push conflicts, keep your file, pull a fresh copy to another path and reconcile the two.

## History and restore

```sh
spritesmith history beacon
spritesmith diff beacon v12 v15
spritesmith checkpoint beacon "Approved idle"
spritesmith restore beacon v12 --clip idle
spritesmith restore beacon v12 --clip idle --confirm --expected-revision 57
```

`history` lists saved versions with their authors, summaries and checkpoints; pass the returned `nextBefore` as `--before VERSION` for older entries and `--limit N` to page. `diff` compares sprite properties, animations, artwork and rules between two versions, written as `v12` or `12`. `restore` prints a preview by default. A whole-sprite restore is approved and applied in Studio History. For one clip (`--clip CLIP`) or one part with its rule (`--asset ASSET`), apply the previewed restore with `--confirm --expected-revision REV` using the revision from the preview. `undo BATCH SESSION --preview` lists the edits a batch undo would revert and later edits it would skip; apply it with `--expected-revision REV`.

## Pin exports in a game project

Add `spritesmith.toml` to the game's root, with a relative ZIP path for each sprite:

```toml
workspace = "personal"

[sprites.hero]
output = "assets/hero.zip"
```

Use an organization ID for an organization library. A sprite entry can set its own `workspace`.

```sh
spritesmith sync               # pins new entries, downloads exports and writes spritesmith.lock
spritesmith outdated           # lists sprites with newer saved versions
spritesmith update hero        # advances one pin (omit ID for all) and syncs
spritesmith sync --locked      # in CI: requires a matching lock and verifies every ZIP
```

Commit `spritesmith.toml` and `spritesmith.lock`, and keep `.spritesmith/` untracked. The lock records each export's workspace, saved version, output path and SHA-256. Sync replaces only outputs that it wrote itself and refuses to overwrite unrelated or locally edited files. Use `--dir DIR` to run these commands outside the project directory.

For CI, issue an export token in Studio **Export access** and store it as the secret `SPRITESMITH_EXPORT_TOKEN`. `spritesmith sync --locked` then downloads the exact saved exports with that token, so CI does not need to sign in. Other commands do not accept it.

## Edit sprite source

```sh
spritesmith sprite source pull beacon --out beacon.sprite.ts
spritesmith sprite source inspect beacon.sprite.ts
# Edit the file, then use the revision returned by pull.
spritesmith sprite source push beacon beacon.sprite.ts --base-revision 42
spritesmith render beacon idle --out beacon.png
```

A source file wraps a JSON object in `export default defineSprite(...)`. It contains the sprite properties and all its animations. Each animation carries its own TypeScript rig as a string and the artist's inline `edits` object. Keep those edits intact when changing rig timing. Inspect checks the document shape locally. The hosted API compiles the rig when you push.

Run `spritesmith context list` and `spritesmith context get SESSION` to read an editor session that is sharing context. For coordinated writes, reserve the animation with `spritesmith reservation acquire WRITER anim:beacon/idle`, pass `--session WRITER --batch BATCH` on the push, and release the reservation with `spritesmith reservation release WRITER anim:beacon/idle`. Repeating acquire renews the 60-second reservation. Use `spritesmith undo BATCH WRITER` to request undo for a batch.

## Set the shared sprite frame

```sh
spritesmith sprite frame beacon
spritesmith sprite frame beacon --width 64 --height 48 --anchor-x 32 --anchor-y 44
spritesmith sprite frame beacon --reset
```

Every animation uses the sprite's output frame. Set whole-pixel dimensions from 8 to 2048 and effective anchor coordinates, which can be fractional. Unspecified values stay as they are. Frame edits change the output crop while the rig canvas, rig anchor and artwork retain their original coordinates. The effective anchor is the rig anchor minus the frame origin. Reset restores the full rig canvas.

When editing sprite source, use the shared `sprite.edge` rectangle in rig canvas coordinates. To reset it in the source document, set it to `null`.

## Authoring SDK

With the contributor tools installed, `mise run build:sdk` builds `@spritesmith/authoring` into a package under `.artifacts/authoring`. Install the resulting local archive in a TypeScript project to use `parseSpriteSource`, `validateDocument`, and `printSpriteSource`. The package also provides ambient types at `@spritesmith/authoring/source` for sprite documents and `@spritesmith/authoring/rig` for import-free animation modules. Add the relevant entry to `compilerOptions.types` when checking those files. See the [sprite source example](sdk/examples/beacon.sprite.ts) and [standalone rig example](sdk/examples/beacon.rig.ts).

## Commands

| Command | Does |
| --- | --- |
| `login [--no-browser]`, `logout`, `whoami` | Browser sign-in, session revocation and account identification |
| `workspace list`, `workspace use ID\|NAME\|personal` | List memberships and choose the workspace for library commands |
| `library`, `search QUERY`, `changes [--since REV]` | Overview, search, changesets |
| `changeset FILE\|-` | Several operations as one changeset |
| `pull ID [--out FILE.ts]`, `push ID [FILE.ts] [--propose] [--summary TEXT]`, `proposals` | Working copies, direct pushes and proposals for review in Studio |
| `history ID [--before VERSION] [--limit N]`, `diff ID FROM TO`, `checkpoint ID NAME` | Saved versions of a sprite, comparisons and named checkpoints |
| `restore ID VERSION [--clip CLIP\|--asset ASSET] [--confirm --expected-revision REV]` | Preview a restore; apply a clip or part restore after approval |
| `sync [--locked]`, `outdated`, `update [ID]` with optional `--dir DIR` | Pinned game exports from `spritesmith.toml` and `spritesmith.lock` |
| `context list\|get [SESSION]`, `reservation acquire\|release SESSION RESOURCE`, `undo BATCH SESSION [--preview]` | Shared editor context, editing reservations and batch undo |
| `sprite list [--static]`, `sprite get\|put\|delete ID [FILE\|-]` | Sprite records. `--static` selects sprites with one single-frame animation. |
| `sprite frame SPRITE` with optional `--width`, `--height`, `--anchor-x`, `--anchor-y`, or `--reset` | Inspect or update the output frame shared by all animations |
| `sprite source pull ID --out FILE.ts`, `sprite source inspect FILE.ts`, `sprite source push ID FILE.ts --base-revision N` | One TypeScript document per sprite, with rigs and inline edits |
| `anim list\|get\|put\|delete`, `anim source SPRITE CLIP FILE.ts`, `anim baked` | Animations and rig source; compile errors come back verbatim |
| `asset list\|get\|put\|delete\|image`, `asset upload FILE.png --id ID --name NAME --sprite SPRITE` | Parts owned by individual sprites. Updates can omit `--sprite`. |
| `asset copy SOURCE --sprite DESTINATION --id NEW_ID` | Copy a part, including its art and rule, under a new library-unique ID. |
| `cut SHEET.png [--parts JSON] --out DIR`, `fit ORIGINAL.png PART.png... [--height N] --out DIR` | Stateless parts pipeline; returned PNGs are saved into DIR |
| `rule list\|set\|delete`, `reach KIND ID` | Asset rules and their reach |
| `layout get\|put` | Library layout |
| `render SPRITE CLIP [--frame N] --out FILE.png`, `pose SPRITE --out FILE.png` | Strip or one frame (frames count from 1) for the agent to look at |
| `sprite bundle SPRITE --out FILE.json`, `library export FILE`, `library import FILE\|-` | Editable bundles with source, art and edits |
| `export SPRITE --out FILE.zip` | Rendered PNG sheets and a timing manifest |
| `manual [TOPIC] [--query TEXT]`, `skill install [--dir DIR]` | Server guidance and the agent skill |
| `version`, `--version` | Version and source revision |

Sprite source pushes require `--base-revision N`. Other library write commands default to the latest revision. Changesets are sent as `author=agent` and return the committed changeset. If a rig fails to compile, the CLI displays the server's error text. Use `--force` to replace output files.

## Contributor verification

`mise.toml` pins Akros and the contributor tools. `akros.toml` declares the repository checks and dependency update policy.

```sh
mise run help
mise run setup
mise run build
mise run test
```

`mise run help` works offline before setup. `mise run setup` prepares the pinned tools and locked dependencies. `mise run build` builds the authoring SDK, compiles the executable, packages the native archive and verifies its source and output identity. `mise run test` runs lint, CLI and SDK unit tests, security checks and the declared integration journeys against the built artifacts. Run build again after changing source; tests do not install tools or build missing shipping artifacts.

Use `mise run fmt` to apply formatting, `mise run test:lint`, `mise run test:unit`, `mise run test:security` or `mise run test:integration` to select a group, and `mise run clean` to remove the declared generated outputs. The verified executable and its source checksum are written to `.artifacts/build`.

The verified executable is `.artifacts/build/spritesmith` (`spritesmith.exe` on Windows). CI retains all five published targets: Linux and macOS on x86_64 and arm64, and Windows x86_64. Published Linux binaries use musl, and Windows binaries include the C runtime. Release archives contain the executable, `README.md` and `LICENSE`, and keep their checksums and source-workflow build provenance. The separate `release.json` identifies the release tag and source revision. Integration journeys exercise the real client against a local fake API with disposable fixtures and verify the installer. They make no paid requests.

## Machine results and configuration

Every command prints exactly one JSON result on stdout: `{"v":1,"ok":true,"result":...}` or `{"v":1,"ok":false,"error":{"code":...,"message":...,"status":...}}`. Diagnostics use stderr. Invalid syntax exits 2; a failed operation exits 1. `--json` is accepted and changes nothing. `spritesmith --version` prints one plain line.

`SPRITESMITH_CONFIG_DIR` overrides the operating system's Spritesmith configuration directory. Sessions are isolated by API origin and stored in the OS credential store when available. On Unix systems without an available store, the CLI warns and saves the session to an owner-only file. Login shows the verification URL and one-time code on stderr. Account and workspace commands keep machine results free of credentials.

## License

The CLI and the authoring SDK are available under the [MIT License](LICENSE).
