import type { AddedLayer, AssetCreateInput, EditorContext } from "@spritesmith/authoring";

/** A small glow with editable points. Supply the rendered PNG as base64. */
export function glowAsset(sprite: string, png: string): AssetCreateInput {
  return {
    name: "Warm glow",
    sprite,
    png,
    art: {
      version: 1,
      palette: ["#ffdd88"],
      shapes: [{
        kind: "ellipse", closed: true, width: 1, fill: "#ffdd88",
        points: [{ x: 1, y: 1 }, { x: 15, y: 15 }],
      }],
    },
  };
}

/** Append to the clip's edits.extras after uploading a glow owned by its sprite.
 * Use a unique layer key for each placement. */
export function glowLayer(context: EditorContext, asset: string): AddedLayer {
  return {
    k: `x:${asset}#${context.frame}`, a: asset, frame: context.frame,
    x: 32, y: 26, w: 16, h: 16,
  };
}
