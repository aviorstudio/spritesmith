// Bundled Spritesmith agent guidance.
// Source SHA256: e5530ea270ea97eb00b6694b149a28d614c7bd6cabf14eadba24d9767e389877
pub const MARKDOWN: &str = r##"---
name: spritesmith
description: Use the Spritesmith CLI to inspect a shared editor session, edit hosted sprite or animation source, and review rendered results.
---

# Spritesmith

Use `spritesmith library` or `spritesmith search QUERY` to find the target. The CLI uses the person's browser-approved session. Run `spritesmith whoami` and `spritesmith workspace list` to confirm the account and selected workspace when needed. If sign-in is required, have the person run `spritesmith login` and approve it in their browser. They can use `spritesmith login --no-browser` in a remote terminal. Leave credential storage and verification codes to the person and the CLI. Commands print one JSON result.

The Editor labels a sprite **Static** when it has exactly one animation with exactly one frame. Use `spritesmith sprite list --static` to find those sprites.

## Edit an existing sprite

1. When the person asks about something open in the Editor, run `spritesmith context list` and `spritesmith context get SESSION`. Use the session the person wants to share. Treat its current selection and playhead as reference.
2. Run `spritesmith pull SPRITE` to save `SPRITE.spritesmith.ts`. The CLI remembers the original document, workspace, revision, writer session and batch in the adjacent `.spritesmith/` directory. Give separate agents separate working copies with `--out FILE.ts`.
3. Inspect with `spritesmith sprite source inspect SPRITE.spritesmith.ts`. The document wraps a JSON object in `export default defineSprite(...)`. Each clip has a TypeScript string in `source` and inline manual frame `edits`. Preserve the artist's edits and other clips unless the task requires changing them. Read `spritesmith manual rigs` for rig callbacks and `spritesmith manual edits` before editing frame overrides. A timing-only change can update the rig's `ms` without changing sampled poses.
4. Run `spritesmith push SPRITE --summary "Describe the edit"`. For a custom pull path, pass the path after SPRITE. Push sends changed fields and clips against the remembered revision and holds reservations during the write. Reuse `--batch BATCH --session WRITER` across related working copies to group changes. If the person wants to review first, use `spritesmith push SPRITE --propose`; the person can review it in Studio. Use `spritesmith proposals` to see submitted proposals.
5. On a conflict, keep the edited file and run `spritesmith pull SPRITE --out current.spritesmith.ts` to compare with the current source. Discuss overlapping edits with the person before choosing which to keep.
6. Render a preview after a change is accepted with `spritesmith render SPRITE CLIP --out preview.png`. Use `--frame N` to inspect a particular frame. CLI render frames start at 1. Stored edit indices start at 0. Report the preview and accepted changes to the person.

## History and recovery

- Use `spritesmith history SPRITE` and `spritesmith diff SPRITE v12 v15` to inspect saved versions. Use `spritesmith checkpoint SPRITE "Name"` to name the current version.
- Run `spritesmith restore SPRITE v12` to preview a restore. The person approves and applies whole-sprite restores in Studio History. For a deleted sprite, open **Recently deleted** in the Studio Library and select **Review history**. Add `--clip CLIP` or `--asset ASSET` to preview a partial restore from the CLI. Show the person the scope and changes. After they approve, repeat the partial restore command with `--confirm --expected-revision REV` from the preview. If the revision changes, show a new preview and get fresh approval.
- Run `spritesmith undo BATCH WRITER --preview` to see what can be undone and what would be skipped. Apply an approved undo with `spritesmith undo BATCH WRITER --expected-revision REV`.

## Sprite frame

- Run `spritesmith sprite frame SPRITE` before changing the shared output dimensions or anchor. The output shows the rig canvas and anchor, the frame size, and the effective anchor measured from the frame's top-left corner.
- Set the desired size and effective anchor with `--width`, `--height`, `--anchor-x` and `--anchor-y`. Pass the read revision as `--base-revision` when following up on a specific frame snapshot. The change applies to all animations. Use `--reset` to restore the full rig canvas.
- In sprite source, use `sprite.edge` for the shared frame. Keep the rig canvas, rig anchor and artwork in their original coordinates when the task only changes the output frame.

## Parts and exports

- Upload a new part with `spritesmith asset upload FILE.png --id ID --name NAME --sprite SPRITE`. Each part belongs to one sprite. Use `spritesmith asset list --sprite SPRITE` to see the IDs available to its rigs and frame edits. Run `spritesmith manual parts` for cutting and fitting guidance.
- To reuse artwork, run `spritesmith asset copy SOURCE --sprite DESTINATION --id NEW_ID`. Choose a library-unique ID and use it in the destination's rig or edits. The copy carries its own art, metadata and rule.
- Save an editable copy with `spritesmith sprite bundle SPRITE --out sprite.json`. It includes the sprite's parts, animation source, rules and edits. Load it with `spritesmith library import sprite.json`. For game-ready PNG sheets and a timing manifest, run `spritesmith export SPRITE --out sprite.zip`.

## Game projects

In the game root, define each sprite and its relative ZIP destination in `spritesmith.toml`.

```toml
workspace = "personal"

[sprites.hero]
output = "assets/hero.zip"
```

Use the organization ID for an organizational workspace. A sprite can set its own `workspace`. Run `spritesmith sync` to create pins and download exports. Commit `spritesmith.toml` and `spritesmith.lock` and keep local `.spritesmith/` state untracked. Use `spritesmith sync --locked` in CI. Supply a project export token with `SPRITESMITH_EXPORT_TOKEN` when the project uses machine credentials. Use `spritesmith outdated` to see newer versions and `spritesmith update SPRITE` to advance a deliberate game dependency.
"##;
