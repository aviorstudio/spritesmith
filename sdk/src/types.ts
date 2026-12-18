export type JsonValue = string | number | boolean | null | JsonObject | readonly JsonValue[];
export type JsonObject = { readonly [key: string]: JsonValue | undefined };
export type Point = readonly [x: number, y: number];

export type Bounds = JsonObject & { x0: number; y0: number; x1: number; y1: number };
export type SpriteMetadata = JsonObject & {
  id?: string;
  name?: string;
  group?: string;
  /** Dimensions of the rig canvas before cropping. */
  canvas?: Point;
  /** Rig anchor in canvas coordinates. */
  anchor?: Point;
  /** Shared output rectangle in rig canvas coordinates. Null or omitted uses the full canvas. */
  edge?: Bounds | null;
  body?: Body<Partial<PresetGeometry>, AssetReference> | null;
  loadout?: Loadout<AssetReference> | null;
};

export type TransformChannel = "X" | "Y" | "A" | "W" | "H";
export type TransformEdit = JsonObject & { v: number; rel?: boolean };
export type NodeEdits = Partial<Record<TransformChannel, TransformEdit>>;
export type FrameEdit = {
  [layer: string]: NodeEdits | readonly string[] | { g: Record<string, string>; m: Record<string, string> } | undefined;
  "@order"?: readonly string[];
  "@tree"?: { g: Record<string, string>; m: Record<string, string> };
};
/** Place one of the sprite's assets on every frame or on a single zero-based frame. */
export type AddedLayer = {
  k: `x:${string}`;
  a: string;
  x: number;
  y: number;
  w: number;
  h: number;
  at?: string;
  frame?: number;
};

export type AnimationEdits = JsonObject & {
  extras?: readonly AddedLayer[];
  /** Keys are zero-based frame indices. */
  specs?: Record<string, FrameEdit>;
  /** Duration overrides in milliseconds, keyed by zero-based frame index. */
  ms?: Record<string, number>;
  groups?: Record<string, string>;
  /** Set the shared frame with sprite.edge. */
  box?: never;
  anim?: {
    parts?: Record<string, { dx?: number; dy?: number; da?: number; ds?: number }>;
    order?: readonly string[];
  };
};

export type AnimationSource = {
  label: string;
  n: number;
  loop: boolean;
  /** Zero-based hit frame. A null value leaves the rig's hit event in effect. */
  hit: number | null;
  source: string;
  edits: AnimationEdits;
};
/** One sprite's metadata and animation source. Use a SpriteBundle to include its art. */
export type SpriteSource = {
  id: string;
  sprite: SpriteMetadata;
  animations: Record<string, AnimationSource>;
};

export type Ease = "linear" | "in" | "out" | "inout" | "back" | "hold";
export type Keyframe<T> = readonly [time: number, value: T, ease?: Ease];
export type PoseKeyframe = Keyframe<Partial<Pose>>;

export interface Pose {
  x: number;
  y: number;
  rot: number;
  sx: number;
  sy: number;
  hm: Point;
  ho: Point;
  hmr: number;
  hor: number;
  hms: string;
  hos: string;
  mz: number;
  oz: number;
  hw: readonly [blend: number, along: number];
  hg: number;
  fl: readonly [x: number, lift: number, turn: number];
  fr: readonly [x: number, lift: number, turn: number];
  w: number;
  wd: Point;
  wop: number;
  gc: number;
  wo: number;
  od: Point;
  oop: number;
  pp: Record<string, readonly [x?: number, y?: number, turn?: number, opacity?: number, scale?: number]>;
  op: number;
}

export type AssetInfo = JsonObject & { w: number; h: number; grip?: Point; hull?: readonly Point[] };
export type AssetReference = string | (JsonObject & { asset: string });
export type ResolvedPart = AssetInfo & { asset: string };
type Hand = { rest: Point; d: number; part?: string };
type PresetGeometry = {
  torso: { dx: number; hem: number; h: number };
  main: Hand;
  off: Hand;
};

export type Body<Geometry = Partial<PresetGeometry>, Part = ResolvedPart> = JsonObject &
  Geometry & {
    parts?: Record<string, Part>;
    rest?: Partial<Pose>;
    feet?: { left: number; right: number; w: number };
    shoulders?: readonly [main: Point, off: Point];
    cuff?: { part: string; dist: number; d: number };
    shapes?: Record<string, number>;
    worn?: readonly WornPart[];
  };
export type PuppetBody = Body<PresetGeometry> & { parts: Record<string, ResolvedPart> & { torso: ResolvedPart } };

type WornPart = JsonObject & {
  name: string;
  part: string;
  size: number;
  fit?: "h" | "w";
  at: Point;
  rot?: number;
  hang?: boolean;
  z: "front" | "back";
};

export type HeldPart<Part> = JsonObject & {
  name: string;
  part: string;
  size: number;
  fit?: "h" | "w";
  grip?: Point;
  at?: Point;
  rot?: number;
  over?: boolean;
  parts?: Record<string, Part>;
  rest?: Partial<Pose>;
  head?: { part: string; size: number; fit?: "h" | "w"; at: Point };
};
export type Loadout<Part = ResolvedPart> = { main?: HeldPart<Part>; off?: HeldPart<Part> };

export interface RigContext {
  B: Body;
  L: Loadout;
  s: number;
  rest: Pose;
  clip: string;
  n: number;
  parts: Record<string, ResolvedPart>;
  sprite: { id: string; canvas: Point; anchor: Point };
  /** Looks up a part owned by this sprite. */
  asset(id: string): AssetInfo | undefined;
  moveOf(): RigModule | undefined;
}

export interface DrawingGroup {
  move?: Point;
  rot?: number;
  about?: Point;
  sx?: number;
  sy?: number;
  op?: number;
}

export interface DrawingSurface {
  /** Draws a part owned by the current sprite. Unavailable IDs are skipped. */
  image(asset: string, x: number, y: number, w: number, h: number): void;
  group(options: DrawingGroup): { close(): void };
}

export interface PartOptions {
  x?: number;
  y?: number;
  rot?: number;
  sx?: number;
  sy?: number;
  op?: number;
  size?: number;
  fit?: "h" | "w";
  pivot?: Point;
  tip?: Point;
}

export interface PartPlacement {
  x: number;
  y: number;
  rot: number;
  w: number;
  h: number;
  tip: Point;
  at(fx: number, fy: number): Point;
}

export interface Segment extends Omit<PartOptions, "x" | "y" | "rot" | "size"> {
  asset: string;
  size: number;
}

export interface PuppetAnchors {
  hem: Point;
  top: Point;
  hm: Point;
  ho: Point;
  ground: number;
  grip?: Point;
  tip?: Point;
  butt?: Point;
  wang?: number;
  off?: Point;
  oang?: number;
  worn: Record<string, Point>;
  body(point: Point): Point;
  torsoBox: readonly [x: number, y: number, w: number, h: number];
}

export type RigAnchors = Partial<PuppetAnchors> & Record<string, unknown>;
export type FrameDurations = number | readonly number[] | ((n: number, c: RigContext) => readonly number[]);

/** One animation's import-free TypeScript module. Sample time t ranges from 0 to 1. */
export interface RigModule {
  kind?: "body" | "move";
  draw?(surface: DrawingSurface, t: number, context: RigContext): RigAnchors | void;
  keys?(context: RigContext): readonly PoseKeyframe[];
  pose?(t: number, rest: Pose, context: RigContext): Pose;
  layer?(clip: string, t: number, pose: Pose, context: RigContext): Partial<Pose>;
  fx?(surface: DrawingSurface, anchors: RigAnchors, pose: Partial<Pose>, t: number, context: RigContext, clip: string): void;
  /** Normalized time for the rig's hit event. */
  hit?: number;
  loop?: boolean;
  /** Playback duration per frame in milliseconds. */
  ms?: FrameDurations;
}

export interface RigHelpers {
  readonly RES: number;
  readonly REF_TORSO: number;
  readonly REST: Readonly<Pose>;
  readonly EASE: Readonly<Record<Ease, (u: number) => number>>;
  lerp(a: number, b: number, u: number): number;
  rad(degrees: number): number;
  deg(radians: number): number;
  rotp(point: Point, center: Point, degrees: number): Point;
  mix(a: Pose, b: Pose, u: number): Pose;
  sample(keys: readonly PoseKeyframe[], t: number, rest?: Partial<Pose>): Pose;
  layer(pose: Pose, offset: Partial<Pose>): Pose;
  scaled(pose: Partial<Pose>, scale: number): Partial<Pose>;
  scaleKeys(keys: readonly PoseKeyframe[], scale: number): PoseKeyframe[];
  bodyScale(body: { torso: { h: number } }): number;
  drawRig(surface: DrawingSurface, body: PuppetBody, loadout: Loadout, pose: Pose, x: number, ground: number): PuppetAnchors;
  idle(t: number, rest: Pose, scale?: number): Pose;
  walk(t: number, rest: Pose, scale?: number, glide?: boolean): Pose;
  hurt(scale?: number, extra?: Partial<Pose>, rest?: Pose): PoseKeyframe[];
  death(body: PuppetBody, scale?: number, down?: Partial<Pose>, rest?: Pose): PoseKeyframe[];
  restingFall(body: PuppetBody): { lean: number; lift(degrees: number): number };
  /** Selects an owned effect by `body.parts.fx_<name>`, `<sprite-id>_fx_<name>`, then `fx_<name>`. */
  sprite(surface: DrawingSurface, name: string, x: number, y: number, w: number, h: number, opacity: number, rot?: number): void;
  stamp(surface: DrawingSurface, name: string, x: number, y: number, size: number, opacity: number, rot?: number): void;
  streak(surface: DrawingSurface, from: Point, to: Point, opacity: number, width?: number): void;
  puff(surface: DrawingSurface, x: number, y: number, radius: number, opacity: number, kind?: "dust" | "smoke", rot?: number): void;
  burst(surface: DrawingSurface, x: number, y: number, radius: number, opacity: number, color?: string): void;
  hit(surface: DrawingSurface, x: number, y: number, radius: number, opacity: number, kind?: "blunt" | "cut" | "stab" | "ground", rot?: number): void;
  slam(surface: DrawingSurface, x: number, ground: number, radius: number, u: number, opacity: number, direction?: number): void;
  trail(surface: DrawingSurface, center: Point, radius: number, from: number, to: number, opacity: number): void;
  glow(surface: DrawingSurface, x: number, y: number, radius: number, color: string, opacity: number): void;
  bump(t: number, at: number, width?: number): number;
  tween<T extends JsonObject>(keys: readonly Keyframe<T>[], t: number): T;
  wave(t: number, index: number, options?: { amp?: number; freq?: number; phase?: number }): number;
  part(surface: DrawingSurface, assetId: string, options?: PartOptions): PartPlacement;
  chain(surface: DrawingSurface, segments: readonly Segment[], at: Pick<PartOptions, "x" | "y" | "rot">, angles?: readonly number[]): Point[];
  limb(surface: DrawingSurface, segments: readonly Segment[], from: Point, to: Point, options?: { bend?: 1 | -1; rot?: number }): Point[];
}

/** Editable art sent with the flattened PNG when putting an asset. */
export type ArtShape = {
  kind: "rect" | "ellipse" | "path";
  points: readonly { x: number; y: number; control?: { x: number; y: number } }[];
  closed: boolean;
  fill?: string | null;
  stroke?: string | null;
  width: number;
};

export type ArtSource = {
  version: 1;
  palette: readonly string[];
  shapes: readonly ArtShape[];
  effect?: {
    kind: "outline" | "shadow" | "sparks";
    color: string;
    size: number;
    seed: number;
    count: number;
  } | null;
} & ({ raster?: string; rasterDigest?: never } | { raster?: never; rasterDigest: string });

export type AssetInput = {
  name?: string;
  /** Required on creation. The owner cannot change when updating a part. */
  sprite?: string;
  grip?: Point | null;
  hull?: readonly Point[] | null;
  art?: ArtSource | null;
} & ({ png?: string; digest?: never } | { png?: never; digest: string });

export type AssetCreateInput = AssetInput & {
  name: string;
  sprite: string;
} & ({ png: string } | { digest: string });

/** Copies art, metadata and any asset rule. The destination ID is new within the library. */
export type AssetCopyOperation = {
  op: "asset.copy";
  from: string;
  sprite: string;
  id: string;
};

/** Editable export of one sprite, suitable for library import. */
export type SpriteBundle = {
  format: "spritesmith.library@1";
  sprites: readonly [SpriteMetadata & { id: string }];
  assets: readonly (AssetCreateInput & { id: string; png: string })[];
  animations: readonly (AnimationSource & { sprite: string; clip: string })[];
  rules: Record<string, JsonObject>;
};

/** A saved sprite version and the library changeset that produced it. */
export type SpriteVersion = {
  readonly version: number;
  readonly seq: number;
  readonly author: "agent" | "person" | "system";
  readonly actor: string;
  readonly actorUsername?: string | null;
  readonly writer: string;
  readonly batch: string;
  readonly summary: string;
  readonly created: string;
  readonly checkpoint: string | null;
  readonly restoredFrom: number | null;
  readonly deleted: boolean;
};

export type SpriteHistory = {
  readonly revision: number;
  readonly current: number;
  readonly nextBefore: number | null;
  readonly versions: readonly SpriteVersion[];
};

export type SpriteVersionAsset = {
  readonly id: string;
  readonly sprite: string;
  readonly name: string;
  readonly width: number;
  readonly height: number;
  readonly digest: string;
  readonly meta: JsonObject;
};

export type SpriteVersionSnapshot = {
  readonly version: number;
  /** Null represents a deletion. */
  readonly document: SpriteSource | null;
  readonly assets: readonly SpriteVersionAsset[];
  readonly rules: Readonly<Record<string, JsonObject>>;
};

/** The TOML data read by spritesmith sync. */
export type SpriteProject = {
  readonly workspace?: string;
  readonly sprites: Readonly<Record<string, { readonly output: string; readonly workspace?: string }>>;
};

export type SpriteProjectLock = {
  readonly schema: 1;
  readonly sprites: Readonly<Record<string, {
    readonly workspace: string;
    readonly version: number;
    readonly output: string;
    readonly sha256: string;
  }>>;
};

/** The owner controls sharing and navigation. Marks refer to the frozen picture,
 * with (0, 0) at its top left and (1, 1) at its bottom right. */
export type EditorContext = {
  session: string;
  revision: number;
  sprite: string;
  clip: string;
  frame: number;
  selection: readonly string[];
  properties: JsonObject;
  snapshot: string;
  annotations: readonly {
    sprite: string;
    clip: string;
    frame: number;
    text: string;
    mark?: { picture: string; strokes: readonly (readonly Point[])[] };
  }[];
  favorites: readonly { sprite: string; clip: string; version?: "draft" | "published" }[];
  recent?: readonly {
    revision: number;
    summary: string;
    author: "agent" | "person";
    touched: readonly string[];
    batch: string | null;
  }[];
};
