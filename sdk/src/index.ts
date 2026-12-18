export type * from "./types.js";

import type { SpriteSource, SpriteVersionSnapshot } from "./types.js";

const opening = "export default defineSprite(";
const idPattern = /^[A-Za-z][A-Za-z0-9_-]{0,63}$/;
const sourceLimit = 256 * 1024;

export interface Diagnostic {
  readonly path: string;
  readonly message: string;
}

export class SpriteSourceError extends Error {
  constructor(readonly diagnostics: readonly Diagnostic[]) {
    super(diagnostics.map(({ path, message }) => `${path} ${message}`).join("\n"));
    this.name = "SpriteSourceError";
  }
}

function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function integer(value: unknown, minimum: number, maximum: number): boolean {
  return typeof value === "number" && Number.isInteger(value) && value >= minimum && value <= maximum;
}

/** Check the shared output rectangle in rig canvas coordinates. */
function validEdge(edge: unknown): boolean {
  if (edge === null) return true;
  if (!record(edge)) return false;
  const { x0, y0, x1, y1 } = edge;
  const coordinate = (value: unknown): value is number =>
    typeof value === "number" && Math.abs(value) <= 8192;
  if (!coordinate(x0) || !coordinate(y0) || !coordinate(x1) || !coordinate(y1)) return false;
  return [x1 - x0, y1 - y0].every((span) => {
    const pixels = Math.round(span);
    return pixels >= 8 && pixels <= 2048 && Math.abs(span - pixels) <= 1e-7;
  });
}

/** Check the source document shape while leaving the embedded rig as text. */
export function validateDocument(value: unknown): Diagnostic[] {
  const diagnostics: Diagnostic[] = [];
  const add = (path: string, message: string) => diagnostics.push({ path, message });
  if (!record(value)) {
    add("$", "must be an object");
    return diagnostics;
  }

  if (Object.keys(value).some((key) => !["id", "sprite", "animations"].includes(key))) {
    add("$", "may contain only id, sprite and animations");
  }
  if (typeof value.id !== "string" || !idPattern.test(value.id)) {
    add("$.id", "must start with a letter and use at most 64 letters, digits, hyphens or underscores");
  }
  if (!record(value.sprite)) {
    add("$.sprite", "must be an object");
  } else {
    if (value.sprite.id !== undefined && value.sprite.id !== value.id) {
      add("$.sprite.id", "must match the document id");
    }
    if (value.sprite.edge !== undefined && !validEdge(value.sprite.edge)) {
      add("$.sprite.edge", "must be null or four coordinates within ±8192 with whole-pixel dimensions from 8 to 2048");
    }
  }
  if (!record(value.animations)) {
    add("$.animations", "must be an object");
    return diagnostics;
  }

  for (const [clip, animation] of Object.entries(value.animations)) {
    const path = `$.animations[${JSON.stringify(clip)}]`;
    if (!idPattern.test(clip)) add(path, "has an invalid clip ID");
    if (!record(animation)) {
      add(path, "must be an object");
      continue;
    }
    if (Object.keys(animation).some((key) => !["label", "n", "loop", "hit", "source", "edits"].includes(key))) {
      add(path, "may contain only label, n, loop, hit, source and edits");
    }
    if (typeof animation.label !== "string") add(`${path}.label`, "must be a string");
    if (!integer(animation.n, 1, 120)) add(`${path}.n`, "must be a frame count from 1 to 120");
    if (typeof animation.loop !== "boolean") add(`${path}.loop`, "must be a boolean");
    if (animation.hit !== null && !integer(animation.hit, -(2 ** 31), 2 ** 31 - 1)) {
      add(`${path}.hit`, "must be null or a frame index");
    }
    if (typeof animation.source !== "string" || !animation.source.trim() || animation.source.includes("\0")
        || new TextEncoder().encode(animation.source).length > sourceLimit) {
      add(`${path}.source`, "must be a TypeScript module of at most 256 KiB");
    }
    if (!record(animation.edits)) {
      add(`${path}.edits`, "must be an object");
    } else if (Object.hasOwn(animation.edits, "box")) {
      add(`${path}.edits.box`, "is obsolete. Use sprite.edge to set the frame for all clips");
    }
  }
  return diagnostics;
}

/** Provide type inference for a document assembled in a TypeScript program. */
export function defineSprite<const T extends SpriteSource>(document: T): T {
  return document;
}

function checkDocument(document: unknown): SpriteSource {
  const diagnostics = validateDocument(document);
  if (diagnostics.length) throw new SpriteSourceError(diagnostics);
  return document as SpriteSource;
}

/** Read a literal without running the rig. Obsolete per-animation boxes are ignored. */
export function parseSpriteSource(source: string): SpriteSource {
  const literal = source.trim().replace(/;$/, "").trimEnd();
  if (!literal.startsWith(opening) || !literal.endsWith(")")) {
    throw new SpriteSourceError([{ path: "$", message: `must use ${opening}<JSON object>)` }]);
  }

  let document: unknown;
  try {
    document = JSON.parse(literal.slice(opening.length, -1));
  } catch (error) {
    const message = error instanceof Error ? error.message : "invalid JSON";
    throw new SpriteSourceError([{ path: "$", message }]);
  }
  if (record(document) && record(document.animations)) {
    for (const animation of Object.values(document.animations)) {
      if (record(animation) && record(animation.edits)) delete animation.edits.box;
    }
  }
  return checkDocument(document);
}

/** Write the file accepted by the CLI. */
export function printSpriteSource(document: SpriteSource): string {
  const text = JSON.stringify(document, null, 2);
  checkDocument(JSON.parse(text));
  return `${opening}${text});\n`;
}

/** Convert a saved version to an editable source file, if it contains a sprite. */
export function printSpriteVersionSource(snapshot: SpriteVersionSnapshot): string | null {
  return snapshot.document === null ? null : printSpriteSource(snapshot.document);
}
