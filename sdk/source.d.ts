import type { SpriteSource } from "@spritesmith/authoring";

declare global {
  function defineSprite<const T extends SpriteSource>(document: T): T;
}

export {};
