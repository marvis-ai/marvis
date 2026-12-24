import { GlobalWindow } from 'happy-dom';

// React DOM detects input event support once at import time. Install a DOM
// before any suite can import it, regardless of filesystem discovery order.
const win = new GlobalWindow();
Object.assign(globalThis, { window: win, document: win.document, navigator: win.navigator });
