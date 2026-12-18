import type { RigHelpers, RigModule } from "@spritesmith/authoring";

declare global {
  const rig: RigHelpers;
  const module: { exports: RigModule };
}

export {};
