import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { parseSpriteSource, printSpriteSource, printSpriteVersionSource, SpriteSourceError, validateDocument } from "@spritesmith/authoring";

const fixture = readFileSync(new URL("../examples/beacon.sprite.ts", import.meta.url), "utf8");

test("round-trips the original example with its rig and manual edit intact", () => {
  const document = parseSpriteSource(fixture);
  assert.equal(document.id, "beacon");
  assert.equal(document.sprite.group, "Props");
  assert.equal(document.animations.idle.hit, null);
  assert.equal(document.animations.idle.edits.ms[0], 100);
  assert.match(document.animations.idle.source, /rig\.part/);
  assert.deepEqual(parseSpriteSource(printSpriteSource(document)), document);
  assert.deepEqual(parseSpriteSource(fixture.trim().slice(0, -1)), document);
});

test("converts a saved snapshot to editable source and recognizes deletion", () => {
  const document = parseSpriteSource(fixture);
  const snapshot = { version: 12, document, assets: [], rules: {} };
  assert.deepEqual(parseSpriteSource(printSpriteVersionSource(snapshot)), document);
  assert.equal(printSpriteVersionSource({ ...snapshot, document: null }), null);
});

test("validates without executing scripts and reports field paths", () => {
  const document = parseSpriteSource(fixture);
  document.animations.idle.source = "throw Error('only a renderer would execute this');";
  assert.deepEqual(validateDocument(document), []);
  assert.equal(parseSpriteSource(printSpriteSource(document)).animations.idle.source, document.animations.idle.source);
  document.animations.idle.edits = [];
  document.animations.idle.n = 121;
  assert.deepEqual(validateDocument(document).map(({ path }) => path), [
    '$.animations["idle"].n', '$.animations["idle"].edits',
  ]);
  assert.throws(() => parseSpriteSource(fixture + "console.log('invalid');"), SpriteSourceError);
  assert.throws(() => printSpriteSource(document), SpriteSourceError);
});

test("checks identity and preserves legacy hit markers", () => {
  const document = parseSpriteSource(fixture);
  document.animations.idle.hit = -1;
  assert.equal(parseSpriteSource(printSpriteSource(document)).animations.idle.hit, -1);
  document.sprite.id = "different";
  assert.deepEqual(validateDocument(document), [{ path: "$.sprite.id", message: "must match the document id" }]);
});

test("round-trips a shared frame and ignores an obsolete clip box when reading", () => {
  const document = parseSpriteSource(fixture);
  document.sprite.edge = { x0: -1.5, y0: 2.25, x1: 50.5, y1: 32.25 };
  const source = printSpriteSource(document);
  assert.deepEqual(parseSpriteSource(source).sprite.edge, document.sprite.edge);
  document.animations.idle.edits.box = { x0: 0, y0: 0, x1: 10, y1: 10 };
  assert.throws(() => printSpriteSource(document), /Use sprite.edge/);
  const old = parseSpriteSource(`export default defineSprite(${JSON.stringify(document)});`);
  assert.deepEqual(old.animations.idle.edits, parseSpriteSource(source).animations.idle.edits);
  document.sprite.edge = null;
  delete document.animations.idle.edits.box;
  assert.equal(parseSpriteSource(printSpriteSource(document)).sprite.edge, null);
});

test("validates output frame dimensions and coordinates", () => {
  const document = parseSpriteSource(fixture);
  for (const edge of [
    { x0: 0, y0: 0, x1: 32.5, y1: 32 },
    { x0: 0, y0: 0, x1: 32, y1: 2049 },
    { x0: 0, y0: 0, x1: 7, y1: 32 },
    { x0: 8180.5, y0: 0, x1: 8192.5, y1: 32 },
  ]) {
    document.sprite.edge = edge;
    assert.equal(validateDocument(document)[0].path, "$.sprite.edge");
  }
  document.sprite.edge = { x0: -2.1, y0: 3.1, x1: 5.9, y1: 2051.1 };
  assert.deepEqual(validateDocument(document), []);
});
