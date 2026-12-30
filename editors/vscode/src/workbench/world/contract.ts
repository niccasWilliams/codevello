// What the page of the workbench and the world agree on. The world is a script of its own
// that is loaded when somebody first chooses it: the page knows it only through this.

import type { Part, WorksModel } from '../../shared/mapWorks';
import type { WorksLayout } from '../../shared/mapWorksLayout';
import type { Extra, Marked, SceneHost } from '../page/scene';

export interface WorldHost extends SceneHost {
  /** The picture is gone and did not come back: the page says so in its place. */
  failed(): void;
}

export interface World {
  readonly element: HTMLElement;
  /** Builds the world of these works: what is folded away in them is folded away in it. */
  draw(model: WorksModel, laid: WorksLayout, extra: (part: Part) => Extra, said: string): void;
  mark(marked: Marked): void;
  /** Brings what is picked into sight. */
  reveal(id: string): void;
  zoomBy(factor: number): void;
  turnBy(angle: number): void;
  /** All of it in sight again, as it was first seen. */
  fit(): void;
  /** The colours of the editor changed: day or night, and the colours of the kinds. */
  look(): void;
  /** Gives back everything it holds. It cannot be used afterwards. */
  dispose(): void;
}

export type MakeWorld = (host: WorldHost) => World;

/** Where the script of the world leaves the function that makes one. */
export const HOOK = 'codevelloWorld';
