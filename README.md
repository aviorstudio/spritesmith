<!-- Generated from private documentation source. Do not edit directly. Source SHA256: 2530cc615980c58d070aaa78722525e5cca65b9ed09c677190c4254aa5ed2286 -->

# spritesmith

Command-line client for your Spritesmith library. It lets your own coding agent (Claude Code, Codex, anything with a shell) create and edit sprites, parts and animations on the hosted API, and look at renders, while the web app shows each change live as an agent changeset.

Spritesmith does not run a model or generate images. Your agent makes originals and parts sheets with its own tools and uploads PNGs; Spritesmith keeps the deterministic parts pipeline (cut, fit), rigs, edits, rendering and export. The client needs an account token. It contains no renderer and no authoring guidance: the guidance is served by the API, so it always matches the deployed renderer.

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

The shell installer installs to `~/.local/bin`; add that directory to your PATH if necessary. Mise manages its own installation directory and PATH through its shell activation.

## Configure

Set `SPRITESMITH_API_TOKEN` to your account's Clerk API key. The API defaults to `https://api.spritesmith.ai`; `SPRITESMITH_API_BASE` or `--api URL` overrides it. The token can also live in a private `spritesmith/token` file under your operating system's user configuration directory. Run `spritesmith --help` to see its path. Token files must not be accessible to other users.

Hosted tokens require HTTPS. Loopback HTTP is supported for local development.

## Use it with your agent

```sh
spritesmith skill install        # writes ~/.claude/skills/spritesmith/SKILL.md (--dir DIR for another agent)
spritesmith manual               # topic index; `manual TOPIC [--query TEXT]` reads one topic
```

Install the skill once and your agent learns the workflow from the server. Every command has `--help` that explains it.

| Command | Does |
| --- | --- |
| `library`, `search QUERY`, `changes [--since REV]` | Overview, search, changesets |
| `changeset FILE\|-` | Several operations as one changeset |
| `sprite get\|put\|delete ID [FILE\|-]` | Sprites; `put` reads JSON from a file or stdin |
| `anim list\|get\|put\|delete`, `anim source SPRITE CLIP FILE.ts`, `anim baked` | Animations and rig source; compile errors come back verbatim |
| `asset list\|get\|put\|delete\|image`, `asset upload FILE.png --id ID --name NAME [--sprite ID] [--grip X,Y] [--hull JSON]` | Parts library |
| `cut SHEET.png [--parts JSON] --out DIR`, `fit ORIGINAL.png PART.png... [--height N] --out DIR` | Stateless parts pipeline; returned PNGs are saved into DIR |
| `rule list\|set\|delete`, `reach KIND ID` | Asset rules and their reach |
| `layout get\|put` | Library layout |
| `render SPRITE CLIP [--frame N] --out FILE.png`, `pose SPRITE --out FILE.png` | Strip or one frame (frames count from 1) for the agent to look at |
| `export SPRITE --out FILE.zip`, `library export FILE`, `library import FILE\|-` | Exports and bundles |
| `manual [TOPIC] [--query TEXT]`, `skill install [--dir DIR]` | Server guidance and the agent skill |

Writes are sent as `author=agent`, apply to the latest revision unless you pass `--base-revision N`, and return the committed changeset. A rig that does not compile is rejected with the server's error text, unchanged, so the agent can fix its code and run again. Output files are never overwritten unless `--force`.

## Contributor verification

`mise.toml` pins Akros and the contributor tools. `akros.toml` declares the repository checks and dependency update policy.

```sh
mise run help
mise run setup
mise run build
mise run test
```

`mise run help` works offline before setup. `mise run setup` prepares the pinned tools and locked dependencies. `mise run build` compiles the executable, packages the native archive and verifies its source and output identity. `mise run test` runs lint, deterministic native unit tests, security checks and the declared integration journeys against those verified artifacts. Run build again after changing source; tests do not install tools or build missing shipping artifacts.

Use `mise run fmt` to apply formatting, `mise run test:lint`, `mise run test:unit`, `mise run test:security` or `mise run test:integration` to select a group, and `mise run clean` to remove the declared generated outputs. The verified executable and its source checksum are written to `.artifacts/build`.

The verified executable is `.artifacts/build/spritesmith` (`spritesmith.exe` on Windows). CI retains all five published targets: Linux and macOS on x86_64 and arm64, and Windows x86_64. Published Linux binaries use musl, and Windows binaries include the C runtime. Release archives retain their existing contents, checksums and source-workflow build provenance. The separate `release.json` identifies the release tag and source revision. Integration journeys exercise the real client against a local fake API with disposable fixtures and verify the installer. They make no paid requests.

## Machine results and configuration

Every command prints exactly one JSON result on stdout: `{"v":1,"ok":true,"result":...}` or `{"v":1,"ok":false,"error":{"code":...,"message":...,"status":...}}`. Diagnostics use stderr. Invalid syntax exits 2; a failed operation exits 1. `--json` is accepted and changes nothing. `spritesmith --version` prints one plain line.

`SPRITESMITH_CONFIG_DIR` overrides the OS configuration directory and contains the `token` file. Without it, the platform's existing application configuration path is used. `SPRITESMITH_API_TOKEN` takes precedence over the file. No token appears in command arguments or machine results.
