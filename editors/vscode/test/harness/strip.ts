// The strip above the chat, outside the editor: drawn from what the stand-in answers.

import { OverviewStrip } from '../../src/webview/overview';
import { readStrip } from '../../src/workbench/strip';
import type { StandIn } from '../standin/workbench';

const { standin } = (window as unknown as { harness: { standin: StandIn } }).harness;
const strip = new OverviewStrip();
document.getElementById('app')?.append(strip.element);
void readStrip(standin, '/work/shop/checkout-service', 'checkout-service').then((answer) => strip.show(answer.strip));
