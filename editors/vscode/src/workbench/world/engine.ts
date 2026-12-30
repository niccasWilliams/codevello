// The world as it is drawn: islands, halls, containers and ships, built from a plan and
// handed to the graphics card. Nothing here knows what a job or an image is. It builds the
// forms the plan names where the plan puts them, and draws one picture when it is asked to.
//
// It is made to cost little. Everything that stands still is one mesh, every thing that can
// be picked is one more, and all of them share a handful of materials. A picture is drawn
// only when `render` is called, and shadows are worked out again only when something moved.

import {
  ACESFilmicToneMapping,
  BoxGeometry,
  BufferAttribute,
  BufferGeometry,
  Color,
  ConeGeometry,
  CylinderGeometry,
  DirectionalLight,
  ExtrudeGeometry,
  Fog,
  HemisphereLight,
  Matrix4,
  Mesh,
  MeshBasicMaterial,
  MeshStandardMaterial,
  PCFSoftShadowMap,
  PerspectiveCamera,
  PlaneGeometry,
  Quaternion,
  Raycaster,
  RingGeometry,
  Scene,
  Shape,
  SphereGeometry,
  Vector2,
  Vector3,
  WebGLRenderer,
} from 'three';
import { RoundedBoxGeometry } from 'three/examples/jsm/geometries/RoundedBoxGeometry.js';
import type { Ground, Lane, Thing, WorldPlan, WorldTone } from '../../shared/mapWorld';
import { eye, FOV, type View } from '../../shared/worldCamera';

/** The colours of the kinds, as the theme has them, and the one accent. */
export interface Palette {
  readonly component: string;
  readonly package: string;
  readonly image: string;
  readonly run: string;
  readonly module: string;
  readonly blocked: string;
  readonly accent: string;
}

const UP = new Vector3(0, 1, 0);
const ONE = new Vector3(1, 1, 1);
const SEA = -1.1;

/** Collects coloured forms into one geometry: one mesh and one draw for all of them. */
class Mold {
  private readonly positions: number[] = [];
  private readonly normals: number[] = [];
  private readonly colours: number[] = [];
  private readonly matrix = new Matrix4();
  private readonly turn = new Quaternion();
  private readonly place = new Vector3();

  get empty(): boolean {
    return this.positions.length === 0;
  }

  /** Takes a geometry in, moved by `matrix`, and frees it. */
  take(geometry: BufferGeometry, colour: Color, matrix: Matrix4): void {
    const flat = geometry.index === null ? geometry : geometry.toNonIndexed();
    if (flat !== geometry) {
      geometry.dispose();
    }
    flat.applyMatrix4(matrix);
    const [position, normal] = [flat.getAttribute('position'), flat.getAttribute('normal')];
    for (let index = 0; index < position.count; index += 1) {
      this.positions.push(position.getX(index), position.getY(index), position.getZ(index));
      this.normals.push(normal.getX(index), normal.getY(index), normal.getZ(index));
      this.colours.push(colour.r, colour.g, colour.b);
    }
    flat.dispose();
  }

  add(geometry: BufferGeometry, colour: Color, x: number, y: number, z: number, turn = 0): void {
    this.take(geometry, colour, this.matrix.compose(this.place.set(x, y, z), this.turn.setFromAxisAngle(UP, turn), ONE));
  }

  /** A box that stands on `y`, its corners rounded by `round`. */
  box(width: number, height: number, depth: number, colour: Color, x: number, y: number, z: number, round = 0, turn = 0): void {
    const r = Math.min(round, height / 2.1, width / 2.1, depth / 2.1);
    this.add(r > 0.01 ? new RoundedBoxGeometry(width, height, depth, 1, r) : new BoxGeometry(width, height, depth), colour, x, y + height / 2, z, turn);
  }

  cylinder(top: number, bottom: number, height: number, colour: Color, x: number, y: number, z: number, sides = 10): void {
    this.add(new CylinderGeometry(top, bottom, height, sides), colour, x, y + height / 2, z);
  }

  cone(radius: number, height: number, colour: Color, x: number, y: number, z: number, sides = 8, turn = 0): void {
    this.add(new ConeGeometry(radius, height, sides), colour, x, y + height / 2, z, turn);
  }

  ball(radius: number, colour: Color, x: number, y: number, z: number): void {
    this.add(new SphereGeometry(radius, 10, 8), colour, x, y, z);
  }

  /** A roof with a ridge along `z`, on top of walls `width` by `depth`. */
  gable(width: number, depth: number, rise: number, colour: Color, x: number, y: number, z: number): void {
    const shape = new Shape([new Vector2(-width / 2 - 0.2, 0), new Vector2(width / 2 + 0.2, 0), new Vector2(0, rise)]);
    this.add(new ExtrudeGeometry(shape, { depth: depth + 0.3, bevelEnabled: false }), colour, x, y, z - (depth + 0.3) / 2);
  }

  /** A stretch of a way through the air, from one point to another. */
  rod(from: Vector3, to: Vector3, radius: number, colour: Color): void {
    const along = new Vector3().subVectors(to, from);
    const length = along.length();
    if (length < 0.001) {
      return;
    }
    this.take(new CylinderGeometry(radius, radius, length, 6, 1, true), colour, this.matrix.compose(new Vector3().addVectors(from, to).multiplyScalar(0.5), this.turn.setFromUnitVectors(UP, along.normalize()), ONE));
  }

  /** The head of an arrow at `at`, pointing along `towards`. */
  head(at: Vector3, towards: Vector3, radius: number, colour: Color): void {
    this.take(new ConeGeometry(radius, radius * 2.6, 8), colour, this.matrix.compose(at, this.turn.setFromUnitVectors(UP, towards.clone().normalize()), ONE));
  }

  geometry(): BufferGeometry {
    const geometry = new BufferGeometry();
    geometry.setAttribute('position', new BufferAttribute(new Float32Array(this.positions), 3));
    geometry.setAttribute('normal', new BufferAttribute(new Float32Array(this.normals), 3));
    geometry.setAttribute('color', new BufferAttribute(new Float32Array(this.colours), 3));
    geometry.computeBoundingSphere();
    return geometry;
  }
}

const paint = (colour: string): Color => new Color(colour);
const WALL = paint('#f4eee2');
const WALL_OFF = paint('#d6cfc5');
const SLAB = paint('#5a6871');
const DARK = paint('#3f4c55');
const POLE = paint('#3c464e');
const SAND = paint('#e6d09d');
const GRASS = paint('#79b356');
const PAVED = paint('#c9c5b8');
const ROCK = paint('#a59e97');
const WOOD = paint('#7a5636');
const LEAF = [paint('#3f8a4c'), paint('#357a45')] as const;
const WHITE = paint('#f7f7f4');
const HULL = paint('#b8412f');
const BOARD = paint('#f1e8d2');

interface Paints {
  readonly tone: Readonly<Record<WorldTone, Color>>;
  readonly accent: Color;
}

/** A part of a picked thing: what shows it, and what glows in it at night. */
interface Built {
  readonly thing: Thing;
  readonly body: Mesh;
  readonly glass?: Mesh;
  readonly alarm?: Mesh;
}

interface Ship {
  readonly mesh: Mesh;
  readonly to: string;
  readonly path: readonly [Vector3, Vector3, Vector3];
}

const curve = (a: Vector3, b: Vector3, c: Vector3, t: number, into = new Vector3()): Vector3 => into.set((1 - t) * (1 - t) * a.x + 2 * (1 - t) * t * b.x + t * t * c.x, (1 - t) * (1 - t) * a.y + 2 * (1 - t) * t * b.y + t * t * c.y, (1 - t) * (1 - t) * a.z + 2 * (1 - t) * t * b.z + t * t * c.z);

function building(thing: Thing, colours: Paints): { body: Mold; glass: Mold; alarm: Mold } {
  const [body, glass, alarm] = [new Mold(), new Mold(), new Mold()];
  const tone = colours.tone[thing.tone];
  const shade = tone.clone().multiplyScalar(0.72);
  const light = tone.clone().lerp(WHITE, 0.55);
  const windows = (x: number, y: number, z: number, count: number, apart: number): void => {
    for (let index = 0; index < count; index += 1) {
      glass.box(0.38, 0.5, 0.06, WHITE, x - ((count - 1) * apart) / 2 + index * apart, y, z, 0.03);
    }
  };
  const moduleBlock = (y: number, colour: Color): void => {
    body.box(2.3, 0.75, 1.9, colour, 0, y, 0, 0.14);
    for (const x of [-0.6, 0.6]) {
      body.cylinder(0.27, 0.27, 0.2, colour.clone().lerp(WHITE, 0.3), x, y + 0.75, 0, 12);
    }
  };
  const hall = (roof: Color): void => {
    const blocked = thing.tone === 'blocked';
    body.box(3.3, 2.2, 3, blocked ? WALL_OFF : WALL, 0, 0, 0, 0.1);
    body.box(3.55, 0.22, 3.25, roof, 0, 2.2, 0, 0.06);
    body.box(1.15, 1.35, 0.08, DARK, -0.75, 0, 1.52, 0.03);
    windows(0.75, 1, 1.52, 2, 0.6);
    if (blocked) {
      // A red light on the roof: this job cannot start.
      body.cylinder(0.06, 0.08, 0.5, POLE, -1.3, 2.42, 1.2, 6);
      alarm.ball(0.2, colours.tone.blocked, -1.3, 3.05, 1.2);
    }
    if (thing.makes === true) {
      body.cylinder(0.3, 0.38, 1.5, paint('#b9553c'), 1, 2.42, -0.8, 10);
    }
    if (thing.roof === true) {
      moduleBlock(2.42, colours.tone.component);
    }
  };
  switch (thing.form) {
    case 'hall':
      hall(SLAB);
      break;
    case 'yard':
      hall(tone);
      break;
    case 'module':
      moduleBlock(0, tone);
      break;
    case 'files':
      body.box(2.3, 0.42, 1.9, tone, 0, 0, 0, 0.08);
      body.box(1.9, 0.14, 1.5, light, 0, 0.42, 0, 0.03);
      break;
    case 'unit':
      body.box(1.9, 1, 1.9, tone, 0, 0, 0, 0.1);
      body.box(1, 0.5, 1, light, 0, 1, 0, 0.06);
      break;
    case 'parcel':
      body.box(1.4, 1.15, 1.4, tone, 0, 0, 0, 0.06);
      body.box(0.26, 1.17, 1.42, light, 0, 0, 0, 0.02);
      break;
    case 'mast':
      body.cylinder(0.5, 0.7, 0.4, ROCK, 0, 0, 0, 8);
      body.cylinder(0.05, 0.08, 2.1, POLE, 0, 0.4, 0, 6);
      body.ball(0.22, WHITE, 0, 2.5, 0);
      break;
    case 'container': {
      body.box(2.6, 1.15, 1.15, tone, 0, 0, 0, 0.05);
      for (let index = 0; index < 6; index += 1) {
        for (const side of [-1, 1]) {
          body.box(0.09, 0.95, 0.05, shade, -1.05 + index * 0.42, 0.1, side * 0.585, 0.02);
        }
      }
      if (thing.part?.built === true) {
        // Built here: a light band along the top, where one that is only taken has none.
        body.box(2.62, 0.14, 0.5, light, 0, 1.08, 0, 0.02);
      }
      break;
    }
    case 'depot':
      body.box(3, 1.5, 2.6, WALL, 0, 0, 0, 0.08);
      body.gable(3, 2.6, 0.9, tone, 0, 1.5, 0);
      body.box(1.1, 1.1, 0.08, DARK, 0, 0, 1.32, 0.03);
      windows(0, 1.05, -1.32, 2, 1.5);
      if (thing.tone === 'blocked') {
        alarm.ball(0.2, colours.tone.blocked, 0, 2.6, 1.2);
      }
      break;
    case 'town': {
      const houses: readonly (readonly [number, number, number, string])[] = [[-1.8, 0.2, 2.4, '#f4d9bd'], [0, -0.3, 3.6, '#e8eef0'], [1.8, 0.2, 1.9, '#e6cbdb']];
      for (const [x, z, height, wall] of houses) {
        body.box(1.6, height, 1.6, paint(wall), x, 0, z, 0.08);
        body.box(1.74, 0.2, 1.74, tone, x, height, z, 0.05);
        for (let y = 0.5; y < height - 0.6; y += 0.85) {
          windows(x, y, z + 0.82, 2, 0.7);
        }
      }
      break;
    }
    case 'plant':
      body.box(4.6, 0.3, 3.4, PAVED, 0, 0, 0, 0.06);
      for (const [x, z, height] of [[-1.4, -0.5, 1.5], [0.1, -0.7, 1.8], [1.5, -0.4, 1.2]] as const) {
        body.box(1.1, height, 1.1, tone, x, 0.3, z, 0.1);
        body.box(0.9, 0.08, 0.9, light, x, 0.3 + height, z, 0.02);
      }
      body.cylinder(0.42, 0.42, 0.8, shade, -1.2, 0.3, 1, 12);
      body.cylinder(0.42, 0.42, 0.8, shade, -0.1, 0.3, 1, 12);
      break;
    case 'more':
      body.cylinder(0.06, 0.08, 1.2, POLE, 0, 0, 0, 6);
      body.box(1.7, 0.8, 0.12, BOARD, 0, 1.1, 0, 0.05);
      break;
  }
  return { body, glass, alarm };
}

/** An island: sand below, and what it is covered with on top. Its top is at nought. */
function island(mold: Mold, ground: Ground): void {
  const layer = (grow: number, height: number, y: number, colour: Color): void => {
    const shape = new Shape();
    const points = 44;
    for (let index = 0; index < points; index += 1) {
      const angle = (index / points) * Math.PI * 2;
      const [c, s] = [Math.cos(angle), Math.sin(angle)];
      const k = 1 / Math.pow(Math.pow(Math.abs(c), 4) + Math.pow(Math.abs(s), 4), 0.25);
      // The edge wavers a little, by where the island lies: no two are cut from the same sheet.
      const waver = 1 + Math.sin(angle * 5 + ground.x * 0.7 + ground.z) * 0.014;
      const [x, y2] = [c * k * (ground.width / 2 + grow) * waver, s * k * (ground.depth / 2 + grow) * waver];
      if (index === 0) {
        shape.moveTo(x, y2);
      } else {
        shape.lineTo(x, y2);
      }
    }
    const geometry = new ExtrudeGeometry(shape, { depth: height, bevelEnabled: true, bevelSize: 0.18, bevelThickness: 0.14, bevelSegments: 2 });
    geometry.rotateX(-Math.PI / 2);
    mold.add(geometry, colour, ground.x, y, ground.z);
  };
  layer(0.9, 0.62, -1.56, SAND);
  layer(0.2, 0.5, -0.66, ground.kind === 'store' ? PAVED : ground.kind === 'outside' ? ROCK : GRASS);
}

function tree(mold: Mold, x: number, z: number, size: number): void {
  mold.cylinder(0.09 * size, 0.13 * size, 0.7 * size, WOOD, x, -0.05, z, 6);
  for (let index = 0; index < 3; index += 1) {
    mold.cone((0.72 - index * 0.17) * size, 0.95 * size, LEAF[index % 2] ?? LEAF[0], x, (0.55 + index * 0.48) * size, z, 7, index);
  }
}

export interface Lit {
  readonly selected: string | undefined;
  /** The things that step back: everything else keeps its colours. */
  readonly dim: ReadonlySet<string>;
  /** The ways that are shown. */
  readonly lanes: ReadonlySet<string>;
}

/** Whether pictures are worked out by the processor here, and not by a graphics card. */
function bySoftware(): boolean {
  const context = document.createElement('canvas').getContext('webgl2');
  const names = context?.getExtension('WEBGL_debug_renderer_info');
  const renderer: unknown = context === null || names === null || names === undefined ? '' : context.getParameter(names.UNMASKED_RENDERER_WEBGL);
  context?.getExtension('WEBGL_lose_context')?.loseContext();
  return /swiftshader|llvmpipe|softpipe|software/i.test(String(renderer));
}

export class Engine {
  readonly canvas: HTMLCanvasElement;
  private readonly renderer: WebGLRenderer;
  private readonly scene = new Scene();
  private readonly camera = new PerspectiveCamera((FOV * 180) / Math.PI, 1, 1, 2000);
  private readonly sky = new HemisphereLight(0xffffff, 0x6d8a6a, 1.5);
  private readonly sun = new DirectionalLight(0xfff0d2, 3.2);
  private readonly solid = new MeshStandardMaterial({ vertexColors: true, roughness: 0.8 });
  private readonly faded = new MeshStandardMaterial({ roughness: 0.9 });
  private readonly glass = new MeshStandardMaterial({ color: '#7fb6d0', roughness: 0.25, emissive: '#ffc56b', emissiveIntensity: 0 });
  private readonly glassFaded = new MeshStandardMaterial({ color: '#6f8794', roughness: 0.6 });
  private readonly lamps = new MeshStandardMaterial({ color: '#ffd98a', emissive: '#ffb648', emissiveIntensity: 0.05 });
  private readonly alarm = new MeshStandardMaterial({ vertexColors: true, emissive: '#ff2a1a', emissiveIntensity: 1.1 });
  private readonly sea = new MeshStandardMaterial({ color: '#3aa5c4', roughness: 0.34, metalness: 0.05, flatShading: true });
  private readonly bright = new MeshBasicMaterial({ vertexColors: true, toneMapped: false });
  private readonly ring = new MeshBasicMaterial({ color: '#ffb13b', toneMapped: false });
  /** Everything that was built for the plan in sight, to be freed with it. */
  private made: Mesh[] = [];
  private things = new Map<string, Built>();
  private lanes = new Map<string, Mesh>();
  private ships: Ship[] = [];
  private mark: Mesh | undefined;
  private plan: WorldPlan | undefined;
  private night = false;
  private readonly ray = new Raycaster();
  private readonly pointer = new Vector2();
  private size = { width: 1, height: 1 };
  /** Given back: what the graphics card says from here on is no longer news. */
  private gone = false;
  /** How many pictures were drawn: nothing is drawn while this stands still. */
  frames = 0;

  /** Throws where the window cannot draw in three dimensions. */
  constructor(lost: () => void, restored: () => void) {
    // Smoothed edges cost a machine that draws with its processor a third of its pictures.
    this.renderer = new WebGLRenderer({ antialias: !bySoftware(), powerPreference: 'low-power' });
    this.canvas = this.renderer.domElement;
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    this.renderer.shadowMap.enabled = true;
    this.renderer.shadowMap.type = PCFSoftShadowMap;
    // The shadows of a world that stands still are worked out once.
    this.renderer.shadowMap.autoUpdate = false;
    this.renderer.toneMapping = ACESFilmicToneMapping;
    this.sun.castShadow = true;
    this.sun.shadow.mapSize.set(2048, 2048);
    this.sun.shadow.normalBias = 0.05;
    this.scene.add(this.sky, this.sun, this.sun.target);
    this.canvas.addEventListener('webglcontextlost', (event) => {
      // Said to be handled, the picture may come back: otherwise it is gone for good.
      event.preventDefault();
      if (!this.gone) {
        // What was made belongs to the picture that is gone: it is let go now, and made anew
        // by whoever is told that the picture is back.
        this.release();
        lost();
      }
    });
    this.canvas.addEventListener('webglcontextrestored', () => {
      if (!this.gone) {
        restored();
      }
    });
  }

  private clear(): void {
    for (const mesh of this.made) {
      this.scene.remove(mesh);
      mesh.geometry.dispose();
    }
    this.made = [];
    this.things = new Map();
    this.lanes = new Map();
    this.ships = [];
    this.mark = undefined;
  }

  private put(geometry: BufferGeometry, material: Mesh['material'], shadows = true): Mesh {
    const mesh = new Mesh(geometry, material);
    mesh.castShadow = shadows;
    mesh.receiveShadow = shadows;
    this.scene.add(mesh);
    this.made.push(mesh);
    return mesh;
  }

  /** Builds the world of a plan in place of the one before. */
  build(plan: WorldPlan, palette: Palette, night: boolean): void {
    this.clear();
    this.plan = plan;
    const colours: Paints = {
      tone: { component: paint(palette.component), package: paint(palette.package), module: paint(palette.module), image: paint(palette.image), run: paint(palette.run), blocked: paint(palette.blocked), job: SLAB, plain: ROCK },
      accent: paint(palette.accent),
    };
    this.ring.color.copy(colours.accent);
    const { bounds } = plan;
    const reach = Math.max(bounds.maxX - bounds.minX, bounds.maxZ - bounds.minZ);

    // ----- the water, in facets that do not move -----
    const water = new PlaneGeometry(reach * 6, reach * 6, 64, 64);
    const at = water.getAttribute('position');
    for (let index = 0; index < at.count; index += 1) {
      at.setZ(index, Math.sin(at.getX(index) * 0.45) * 0.13 + Math.cos(at.getY(index) * 0.38) * 0.13);
    }
    water.rotateX(-Math.PI / 2);
    water.computeVertexNormals();
    const sea = this.put(water, this.sea);
    sea.castShadow = false;
    sea.position.set((bounds.minX + bounds.maxX) / 2, SEA, (bounds.minZ + bounds.maxZ) / 2);

    // ----- what stands still: islands, trees, the belt, lamps, buoys -----
    const [land, lamps, lights] = [new Mold(), new Mold(), new Mold()];
    const taken = (x: number, z: number): boolean => plan.things.some((thing) => Math.abs(thing.x - x) < thing.width / 2 + 1 && Math.abs(thing.z - z) < thing.depth / 2 + 1);
    for (const ground of plan.grounds) {
      island(land, ground);
      if (ground.house === true) {
        // The workshop of the repository the building blocks come from.
        const [x, z] = [ground.x - ground.width / 2 + 2.6, ground.z - 0.3];
        land.box(3, 1.9, 2.6, WALL, x, 0, z, 0.1);
        land.gable(3, 2.6, 1.1, paint('#7b6a5c'), x, 1.9, z);
        land.box(0.9, 1.2, 0.08, DARK, x, 0, z + 1.32, 0.03);
      }
      if (ground.divider !== undefined) {
        land.box(0.12, 0.04, ground.depth - 1.6, WHITE, ground.divider, 0, ground.z);
      }
      if (ground.kind !== 'store' && ground.kind !== 'outside') {
        // A tree or two where nothing stands, always the same for the same island.
        const corners: readonly (readonly [number, number])[] = [[-1, -1], [1, -1], [1, 1], [-1, 1]];
        corners.forEach(([sx, sz], index) => {
          const [x, z] = [ground.x + sx * (ground.width / 2 - 0.9), ground.z + sz * (ground.depth / 2 - 0.9)];
          const pick = Math.abs(Math.sin(ground.x * 12.9898 + ground.z * 78.233 + index * 37.719));
          if (pick > 0.42 && !taken(x, z) && !(ground.kind === 'home' && sz > 0)) {
            tree(land, x, z, 0.8 + pick * 0.45);
          }
        });
      }
    }
    if (plan.belt !== undefined) {
      const { from, to, z } = plan.belt;
      land.box(to - from, 0.3, 1.2, paint('#46525b'), (from + to) / 2, 0, z, 0.06);
      for (let x = from + 0.5; x < to; x += 1) {
        land.box(0.12, 0.04, 1, paint('#7b8992'), x, 0.3, z);
      }
      const home = plan.grounds.find((ground) => ground.kind === 'home');
      if (home !== undefined) {
        for (let x = from + 1.6; x < to; x += 6.6) {
          land.cylinder(0.05, 0.07, 1.7, POLE, x, 0, home.z + home.depth / 2 - 0.9, 6);
          lamps.ball(0.17, WHITE, x, 1.78, home.z + home.depth / 2 - 0.9);
        }
      }
    }
    if (plan.barrier !== undefined) {
      const { x, from, to } = plan.barrier;
      const count = Math.max(2, Math.round((to - from) / 2.6));
      for (let index = 0; index <= count; index += 1) {
        const z = from + ((to - from) * index) / count;
        land.cylinder(0.42, 0.62, 1.3, index % 2 === 0 ? colours.tone.blocked : WHITE, x, SEA + 0.1, z, 10);
        lights.ball(0.2, colours.tone.blocked, x, SEA + 1.6, z);
      }
    }
    if (plan.quay !== undefined) {
      // The pier ships leave from, and one at every island they land at.
      land.box(2.4, 0.5, 3.4, PAVED, plan.quay.x - 0.4, -0.5, plan.quay.z, 0.05);
      for (const pier of plan.piers.values()) {
        land.box(2.4, 0.5, 2.2, PAVED, pier.x + 2.7, -0.5, pier.z, 0.05);
      }
    }
    this.put(land.geometry(), this.solid);
    if (!lamps.empty) {
      this.put(lamps.geometry(), this.lamps, false);
    }
    if (!lights.empty) {
      this.put(lights.geometry(), this.alarm, false);
    }

    // ----- what can be picked: one mesh each, and what glows in it -----
    for (const thing of plan.things) {
      const built = building(thing, colours);
      const body = this.put(built.body.geometry(), this.solid);
      body.position.set(thing.x, 0, thing.z);
      body.userData['id'] = thing.id;
      const extra = (mold: Mold, material: Mesh['material']): Mesh | undefined => {
        if (mold.empty) {
          return undefined;
        }
        const mesh = this.put(mold.geometry(), material, false);
        mesh.position.copy(body.position);
        return mesh;
      };
      const [glass, alarm] = [extra(built.glass, this.glass), extra(built.alarm, this.alarm)];
      this.things.set(thing.id, { thing, body, ...(glass === undefined ? {} : { glass }), ...(alarm === undefined ? {} : { alarm }) });
    }

    // ----- the ways, shown only where they are lit -----
    for (const lane of plan.lanes) {
      const mesh = lane.ship ? this.seaLane(lane, colours) : this.airLane(lane, colours, plan);
      if (mesh !== undefined) {
        mesh.visible = false;
        this.lanes.set(lane.id, mesh);
      }
    }
    if (plan.quay !== undefined) {
      const quay = plan.quay;
      const targets = [...new Set(plan.lanes.filter((lane) => lane.ship).map((lane) => lane.to))];
      this.ships = targets.flatMap((to) => {
        const pier = plan.piers.get(to);
        if (pier === undefined) {
          return [];
        }
        const [from, end] = [new Vector3(quay.x + 2.8, SEA + 0.12, quay.z), new Vector3(pier.x, SEA + 0.12, pier.z)];
        const mesh = this.put(this.hull().geometry(), this.solid);
        // Out into the open water first, then in to the island.
        return [{ mesh, to, path: [from, new Vector3((from.x + end.x) / 2 + 1, SEA + 0.12, (from.z + end.z) / 2 + (end.z > from.z ? -1 : 1) * 2), end] as const }];
      });
      this.sail(new Map());
    }

    const mark = this.put(new RingGeometry(0.86, 1, 48), this.ring, false);
    mark.rotation.x = -Math.PI / 2;
    mark.visible = false;
    this.mark = mark;

    // The sun stands so that the whole world is inside what it throws shadows over.
    const middle = new Vector3((bounds.minX + bounds.maxX) / 2, 0, (bounds.minZ + bounds.maxZ) / 2);
    this.sun.position.copy(middle).add(new Vector3(-0.55, 0.85, 0.5).multiplyScalar(reach));
    this.sun.target.position.copy(middle);
    const half = reach * 0.72;
    Object.assign(this.sun.shadow.camera, { left: -half, right: half, top: half, bottom: -half, near: 1, far: reach * 3 });
    this.sun.shadow.camera.updateProjectionMatrix();
    this.look(palette, night);
  }

  private hull(): Mold {
    const mold = new Mold();
    const shape = new Shape([new Vector2(-1.6, -0.6), new Vector2(0.9, -0.6), new Vector2(1.8, 0), new Vector2(0.9, 0.6), new Vector2(-1.6, 0.6)]);
    const geometry = new ExtrudeGeometry(shape, { depth: 0.6, bevelEnabled: true, bevelSize: 0.08, bevelThickness: 0.06, bevelSegments: 1 });
    geometry.rotateX(-Math.PI / 2);
    mold.add(geometry, HULL, 0, 0, 0);
    mold.box(0.7, 0.8, 0.9, WALL, -1.05, 0.66, 0, 0.08);
    mold.cylinder(0.13, 0.16, 0.5, DARK, -1.1, 1.46, 0, 8);
    return mold;
  }

  /** A way through the air, in an arc from the top of one thing to the top of another. */
  private airLane(lane: Lane, colours: Paints, plan: WorldPlan): Mesh | undefined {
    const [from, to] = [new Vector3(lane.start.x, lane.start.y + 0.25, lane.start.z), new Vector3(lane.end.x, lane.end.y + 0.25, lane.end.z)];
    const far = from.distanceTo(to);
    const over = new Vector3().addVectors(from, to).multiplyScalar(0.5).setY(Math.max(from.y, to.y) + Math.min(7, 2 + far * 0.16));
    const colour = colours.tone[lane.tone];
    const mold = new Mold();
    const steps = Math.max(12, Math.min(40, Math.round(far * 1.4)));
    const [a, b] = [new Vector3(), new Vector3()];
    // What jobs cannot reach comes as far as the buoys and no farther.
    const stop = lane.blocked && plan.barrier !== undefined ? plan.barrier.x : undefined;
    let last = 1;
    for (let step = 0; step < steps; step += 1) {
      curve(from, over, to, step / steps, a);
      curve(from, over, to, (step + 1) / steps, b);
      if (stop !== undefined && (a.x - stop) * (from.x - stop) < 0) {
        last = step / steps;
        break;
      }
      // A guess is dashed: every other stretch is left out.
      if (!lane.guessed || step % 2 === 0) {
        mold.rod(a, b, lane.main ? 0.13 : 0.1, colour);
      }
    }
    if (stop === undefined) {
      const end = curve(from, over, to, 1);
      mold.head(end, new Vector3().subVectors(end, curve(from, over, to, 0.94)), 0.3, colour);
    } else {
      const end = curve(from, over, to, last);
      mold.box(0.16, 1.4, 1.4, colour, end.x, end.y - 0.7, end.z);
    }
    return mold.empty ? undefined : this.put(mold.geometry(), this.bright, false);
  }

  /** The course of a ship, as a row of marks on the water. */
  private seaLane(lane: Lane, colours: Paints): Mesh | undefined {
    const plan = this.plan;
    const pier = plan?.piers.get(lane.to);
    if (plan?.quay === undefined || pier === undefined) {
      return undefined;
    }
    const [from, end] = [new Vector3(plan.quay.x + 2.8, SEA + 0.2, plan.quay.z), new Vector3(pier.x, SEA + 0.2, pier.z)];
    const over = new Vector3((from.x + end.x) / 2 + 1, SEA + 0.2, (from.z + end.z) / 2 + (end.z > from.z ? -1 : 1) * 2);
    const mold = new Mold();
    const steps = Math.max(8, Math.round(from.distanceTo(end) * 0.9));
    const [a, b] = [new Vector3(), new Vector3()];
    for (let step = 0; step < steps; step += 2) {
      curve(from, over, end, step / steps, a);
      curve(from, over, end, (step + 1) / steps, b);
      mold.rod(a, b, 0.09, colours.tone.run);
    }
    return mold.empty ? undefined : this.put(mold.geometry(), this.bright, false);
  }

  /** Day or night, and the colours of the theme. */
  look(palette: Palette, night: boolean): void {
    this.night = night;
    const air = new Color(night ? '#0d1b2c' : '#a9d8ea');
    this.scene.background = air;
    const reach = this.plan === undefined ? 100 : Math.max(this.plan.bounds.maxX - this.plan.bounds.minX, this.plan.bounds.maxZ - this.plan.bounds.minZ);
    this.scene.fog = new Fog(air, reach * 1.6, reach * 4.2);
    this.sky.intensity = night ? 1.9 : 1.5;
    this.sky.color.set(night ? '#c3cde0' : '#ffffff');
    this.sky.groundColor.set(night ? '#3a4d66' : '#6d8a6a');
    this.sun.intensity = night ? 1.6 : 3.2;
    this.sun.color.set(night ? '#c6d3f2' : '#fff0d2');
    this.sea.color.set(night ? '#33485a' : '#3aa5c4');
    this.lamps.emissiveIntensity = night ? 2.4 : 0.05;
    this.glass.emissiveIntensity = night ? 1.3 : 0;
    // What steps back keeps its form and loses its colour: nearer to the air around it.
    this.faded.color.set(night ? '#4d5868' : '#b4c3c8');
    this.glassFaded.color.set(night ? '#434d5c' : '#a3b3b9');
    this.ring.color.set(palette.accent);
  }

  /** Whether the world is shown by night. */
  get isNight(): boolean {
    return this.night;
  }

  resize(width: number, height: number): void {
    this.size = { width: Math.max(1, width), height: Math.max(1, height) };
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2));
    // The page says how large the canvas is shown: only what is drawn into it is set here.
    this.renderer.setSize(this.size.width, this.size.height, false);
    this.camera.aspect = this.size.width / this.size.height;
    this.camera.updateProjectionMatrix();
  }

  /** What is picked, what steps back and which ways are shown. */
  light(lit: Lit): void {
    for (const [id, built] of this.things) {
      const dim = lit.dim.has(id);
      built.body.material = dim ? this.faded : this.solid;
      if (built.glass !== undefined) {
        built.glass.material = dim ? this.glassFaded : this.glass;
      }
    }
    for (const [id, mesh] of this.lanes) {
      mesh.visible = lit.lanes.has(id);
    }
    const selected = lit.selected === undefined ? undefined : this.things.get(lit.selected)?.thing;
    if (this.mark !== undefined) {
      this.mark.visible = selected !== undefined;
      if (selected !== undefined) {
        const radius = Math.max(selected.width, selected.depth) / 2 + 0.7;
        this.mark.scale.setScalar(radius);
        this.mark.position.set(selected.x, 0.06, selected.z);
      }
    }
  }

  /**
   * Where the ships are: by the id of the environment, how far each has come, from nought at
   * the quay to one at its island. One that is not named lies at the quay, and only the
   * first of them is seen there.
   */
  sail(trips: ReadonlyMap<string, number>): void {
    const at = new Vector3();
    const ahead = new Vector3();
    this.ships.forEach((ship, index) => {
      const t = trips.get(ship.to);
      ship.mesh.visible = t !== undefined || (index === 0 && trips.size === 0);
      const far = Math.max(0, Math.min(1, t ?? 0));
      curve(...ship.path, far, at);
      curve(...ship.path, Math.min(1, far + 0.02), ahead).sub(curve(...ship.path, Math.max(0, far - 0.02)));
      ship.mesh.position.copy(at);
      ship.mesh.rotation.y = Math.atan2(-ahead.z, ahead.x);
    });
    this.renderer.shadowMap.needsUpdate = true;
  }

  /** The id of the thing that is seen at a point of the canvas. */
  pick(x: number, y: number): string | undefined {
    this.pointer.set((x / this.size.width) * 2 - 1, 1 - (y / this.size.height) * 2);
    this.ray.setFromCamera(this.pointer, this.camera);
    const hit = this.ray.intersectObjects([...this.things.values()].map((built) => built.body), false)[0];
    const id: unknown = hit?.object.userData['id'];
    return typeof id === 'string' ? id : undefined;
  }

  /** Draws one picture, seen as `view` says. */
  render(view: View, shadows = false): void {
    const from = eye(view);
    this.camera.position.set(from[0], from[1], from[2]);
    this.camera.lookAt(view.x, 0, view.z);
    this.camera.near = Math.max(0.5, view.away / 60);
    this.camera.far = view.away * 12 + 400;
    this.camera.updateProjectionMatrix();
    if (shadows) {
      this.renderer.shadowMap.needsUpdate = true;
    }
    this.renderer.render(this.scene, this.camera);
    this.frames += 1;
  }

  /** How much the last picture took: for who measures. */
  get cost(): { readonly calls: number; readonly triangles: number } {
    return { calls: this.renderer.info.render.calls, triangles: this.renderer.info.render.triangles };
  }

  /** Lets go of what was made for the picture. The materials make themselves anew when they are next drawn with. */
  private release(): void {
    this.clear();
    for (const material of [this.solid, this.faded, this.glass, this.glassFaded, this.lamps, this.alarm, this.sea, this.bright, this.ring]) {
      material.dispose();
    }
    this.sun.shadow.map?.dispose();
    this.sun.shadow.map = null;
  }

  /** Gives everything back: the geometry, the materials and the context itself. */
  dispose(): void {
    this.gone = true;
    this.release();
    this.renderer.dispose();
    this.renderer.forceContextLoss();
    this.canvas.remove();
  }
}
