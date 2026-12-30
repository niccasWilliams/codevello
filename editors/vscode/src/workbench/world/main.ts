// The script of the world: loaded by the page of the workbench when the world is first
// chosen, and by nothing else. It leaves behind the one function the page asks for.

import { HOOK, type MakeWorld } from './contract';
import { WorldView } from './view';

const make: MakeWorld = (host) => new WorldView(host);
Object.assign(globalThis, { [HOOK]: make });
