// Where the camera of the world stands and what it may do: turn, tilt, come nearer and move
// over the water, each within bounds, so that the picture can always be found again.
//
// This is arithmetic only, and the same for who draws the picture and who places the signs
// over it: a point of the world goes through `project` to a point of the page.

export interface View {
  /** The point on the water the camera looks at. */
  x: number;
  z: number;
  /** Around the upright axis, in radians: nought looks from the front. */
  turn: number;
  /** Down from straight above, in radians. */
  tilt: number;
  /** How far the camera is from what it looks at. */
  away: number;
}

export interface Limits {
  readonly minX: number;
  readonly maxX: number;
  readonly minZ: number;
  readonly maxZ: number;
  readonly turn: readonly [number, number];
  readonly tilt: readonly [number, number];
  readonly away: readonly [number, number];
}

export interface Lens {
  /** The upright angle of view, in radians. */
  readonly fov: number;
  readonly width: number;
  readonly height: number;
}

export const AXES = ['x', 'z', 'turn', 'tilt', 'away'] as const;
export const FOV = (34 * Math.PI) / 180;
/** How the world is first seen: a little from the right, and from well above. */
export const HOME = { turn: 0.3, tilt: 0.8 } as const;
const TURN = 1.25;
const TILT: readonly [number, number] = [0.35, 1.05];
const NEAREST = 22;

export interface Box {
  readonly minX: number;
  readonly maxX: number;
  readonly minZ: number;
  readonly maxZ: number;
  readonly height: number;
}

type Vec = readonly [number, number, number];
const sub = (a: Vec, b: Vec): Vec => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const dot = (a: Vec, b: Vec): number => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const cross = (a: Vec, b: Vec): Vec => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a: Vec): Vec => {
  const length = Math.hypot(a[0], a[1], a[2]) || 1;
  return [a[0] / length, a[1] / length, a[2] / length];
};

/** Where the camera stands. */
export function eye(view: View): Vec {
  const flat = Math.sin(view.tilt) * view.away;
  return [view.x + Math.sin(view.turn) * flat, Math.cos(view.tilt) * view.away, view.z + Math.cos(view.turn) * flat];
}

export interface Seen {
  readonly x: number;
  readonly y: number;
  /** In front of the camera, and not behind it. */
  readonly ahead: boolean;
  /** How many pixels one unit of the world takes at that distance. */
  readonly scale: number;
}

/** Makes the function that says where a point of the world is on a page of the size of `lens`. */
export function projector(view: View, lens: Lens): (x: number, y: number, z: number) => Seen {
  const from = eye(view);
  const forward = unit(sub([view.x, 0, view.z], from));
  const right = unit(cross(forward, [0, 1, 0]));
  const up = cross(right, forward);
  const half = Math.tan(lens.fov / 2);
  return (x, y, z) => {
    const d = sub([x, y, z], from);
    const depth = dot(d, forward);
    const safe = Math.max(depth, 0.001);
    const scale = lens.height / (2 * half * safe);
    return { x: lens.width / 2 + dot(d, right) * scale, y: lens.height / 2 - dot(d, up) * scale, ahead: depth > 0.5, scale };
  };
}

/** The point of the water that is seen at a point of the page, if the water is seen there at all. */
export function waterAt(view: View, lens: Lens, x: number, y: number): { x: number; z: number } | undefined {
  const from = eye(view);
  const forward = unit(sub([view.x, 0, view.z], from));
  const right = unit(cross(forward, [0, 1, 0]));
  const up = cross(right, forward);
  const half = Math.tan(lens.fov / 2);
  const [across, down] = [((x - lens.width / 2) / (lens.height / 2)) * half, ((lens.height / 2 - y) / (lens.height / 2)) * half];
  const ray: Vec = [forward[0] + right[0] * across + up[0] * down, forward[1] + right[1] * across + up[1] * down, forward[2] + right[2] * across + up[2] * down];
  if (ray[1] > -0.02) {
    return undefined;
  }
  const far = -from[1] / ray[1];
  return { x: from[0] + ray[0] * far, z: from[2] + ray[2] * far };
}

const clamp = (value: number, [least, most]: readonly [number, number]): number => Math.max(least, Math.min(most, value));

/** The view that is nearest to `view` and inside the limits. */
export function bounded(view: View, limits: Limits): View {
  return { x: clamp(view.x, [limits.minX, limits.maxX]), z: clamp(view.z, [limits.minZ, limits.maxZ]), turn: clamp(view.turn, limits.turn), tilt: clamp(view.tilt, limits.tilt), away: clamp(view.away, limits.away) };
}

/**
 * The same while a hand pulls: past a limit the picture still follows, but only a third as
 * far and never far, so that one feels the end and nothing leaves the frame.
 */
export function pulled(view: View, limits: Limits): View {
  const soft = (value: number, range: readonly [number, number], most: number): number => {
    const inside = clamp(value, range);
    const over = value - inside;
    return inside + Math.sign(over) * Math.min(most, Math.abs(over) / 3);
  };
  const reach = limits.away[1] * 0.04;
  return { x: soft(view.x, [limits.minX, limits.maxX], reach), z: soft(view.z, [limits.minZ, limits.maxZ], reach), turn: soft(view.turn, limits.turn, 0.12), tilt: soft(view.tilt, limits.tilt, 0.06), away: soft(view.away, limits.away, limits.away[1] * 0.06) };
}

const corners = (box: Box): Vec[] => [box.minX, box.maxX].flatMap((x) => [0, box.height].flatMap((y) => [box.minZ, box.maxZ].map((z): Vec => [x, y, z])));

/** How much room the signs above things and at the edges take, in pixels. */
const EDGE = { side: 44, top: 34, bottom: 14 } as const;

/**
 * The view that shows all of these boxes of the world at an angle, as near as it goes: every
 * one of them whole, with room for the signs above what stands at the edges.
 */
export function whole(boxes: readonly Box[], lens: Lens, angle: { readonly turn: number; readonly tilt: number } = HOME): View {
  const points = boxes.flatMap(corners);
  const view: View = { x: (Math.min(...boxes.map((box) => box.minX)) + Math.max(...boxes.map((box) => box.maxX))) / 2, z: (Math.min(...boxes.map((box) => box.minZ)) + Math.max(...boxes.map((box) => box.maxZ))) / 2, turn: angle.turn, tilt: angle.tilt, away: 10 };
  if (points.length === 0) {
    return { ...view, x: 0, z: 0, away: 60 };
  }
  const room = { left: Math.min(EDGE.side, lens.width / 6), right: lens.width - Math.min(EDGE.side, lens.width / 6), top: Math.min(EDGE.top, lens.height / 6), bottom: lens.height - EDGE.bottom };
  const extent = (): { left: number; right: number; top: number; bottom: number; ahead: boolean } => {
    const see = projector(view, lens);
    const seen = points.map((corner) => see(...corner));
    return { left: Math.min(...seen.map((one) => one.x)), right: Math.max(...seen.map((one) => one.x)), top: Math.min(...seen.map((one) => one.y)), bottom: Math.max(...seen.map((one) => one.y)), ahead: seen.every((one) => one.ahead) };
  };
  const fits = (): boolean => {
    const seen = extent();
    return seen.ahead && seen.right - seen.left <= room.right - room.left && seen.bottom - seen.top <= room.bottom - room.top;
  };
  // Twice: once to find the distance, then, with the picture moved into the middle, once more.
  for (let pass = 0; pass < 3; pass += 1) {
    let [near, far] = [4, 4000];
    for (let step = 0; step < 40; step += 1) {
      view.away = (near + far) / 2;
      if (fits()) {
        far = view.away;
      } else {
        near = view.away;
      }
    }
    view.away = far;
    const seen = extent();
    const scale = projector(view, lens)(view.x, 0, view.z).scale;
    // What is off the middle on the page is moved there along the ground.
    const [across, down] = [((seen.left + seen.right) / 2 - (room.left + room.right) / 2) / scale, ((seen.top + seen.bottom) / 2 - (room.top + room.bottom) / 2) / scale / Math.max(0.2, Math.cos(view.tilt))];
    view.x += Math.cos(view.turn) * across + Math.sin(view.turn) * down;
    view.z += -Math.sin(view.turn) * across + Math.cos(view.turn) * down;
  }
  return view;
}

/** From how steep to how flat the whole may be looked at, steepest first. */
const TILTS = [0.7, 0.8, 0.9, 1] as const;

/**
 * The whole as it is best seen in a frame: from as steep as it goes, since rows that stand
 * behind one another are told apart best from above, and flatter where a low and wide frame
 * would otherwise show everything smaller than it has room for.
 */
export function wholeBest(boxes: readonly Box[], lens: Lens): View {
  const views = TILTS.map((tilt) => whole(boxes, lens, { turn: HOME.turn, tilt }));
  const nearest = Math.min(...views.map((view) => view.away));
  return views.find((view) => view.away <= nearest * 1.04) ?? whole(boxes, lens);
}

/** What the camera may do in a world of this size, seen whole as `home`. */
export function limitsFor(box: Box, home: View): Limits {
  return { minX: Math.min(box.minX, home.x), maxX: Math.max(box.maxX, home.x), minZ: Math.min(box.minZ, home.z), maxZ: Math.max(box.maxZ, home.z), turn: [HOME.turn - TURN, HOME.turn + TURN], tilt: TILT, away: [Math.min(NEAREST, home.away), home.away * 1.12] };
}

/** How a change of place runs: slowly out of the start, long into the end. */
export function ease(t: number): number {
  // cubic-bezier(0.32, 0.72, 0, 1), solved for its x.
  const [x1, y1, x2, y2] = [0.32, 0.72, 0, 1];
  const at = (a: number, b: number, s: number): number => 3 * a * s * (1 - s) * (1 - s) + 3 * b * s * s * (1 - s) + s * s * s;
  let [low, high] = [0, 1];
  for (let step = 0; step < 24; step += 1) {
    const middle = (low + high) / 2;
    if (at(x1, x2, middle) < t) {
      low = middle;
    } else {
      high = middle;
    }
  }
  return t <= 0 ? 0 : t >= 1 ? 1 : at(y1, y2, (low + high) / 2);
}

export const SPRING = { stiffness: 100, damping: 18 } as const;

/**
 * Moves `view` towards `goal` as a spring would in `dt` seconds, with `speed` kept between
 * calls. Says whether it still moves: once it does not, it is at the goal exactly.
 */
export function spring(view: View, goal: View, speed: View, dt: number): boolean {
  let moving = false;
  // Small steps: a long frame must not throw the spring past its goal.
  for (let left = Math.min(dt, 0.1); left > 0; left -= 1 / 120) {
    const step = Math.min(left, 1 / 120);
    for (const axis of AXES) {
      speed[axis] += ((goal[axis] - view[axis]) * SPRING.stiffness - speed[axis] * SPRING.damping) * step;
      view[axis] += speed[axis] * step;
    }
  }
  for (const axis of AXES) {
    const fine = axis === 'turn' || axis === 'tilt' ? 0.0004 : 0.004;
    if (Math.abs(goal[axis] - view[axis]) > fine || Math.abs(speed[axis]) > fine * 8) {
      moving = true;
    }
  }
  if (!moving) {
    Object.assign(view, goal);
    for (const axis of AXES) {
      speed[axis] = 0;
    }
  }
  return moving;
}

/** The view between two others, `t` of the way from the first. */
export function between(from: View, to: View, t: number): View {
  const mix = (a: number, b: number): number => a + (b - a) * t;
  return { x: mix(from.x, to.x), z: mix(from.z, to.z), turn: mix(from.turn, to.turn), tilt: mix(from.tilt, to.tilt), away: mix(from.away, to.away) };
}
