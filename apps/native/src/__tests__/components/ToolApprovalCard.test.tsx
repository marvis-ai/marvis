/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

/** `askToolRespond` invocations — [run, callId, decision]. */
const respondCalls: [number, string, string][] = [];
mock.module('@/lib/commands', () => ({
  askToolRespond: (run: number, callId: string, decision: string) => {
    respondCalls.push([run, callId, decision]);
    return Promise.resolve();
  },
}));
const { ToolApprovalCard } = await import('@/components/ToolApprovalCard');

const pending = {
  call_id: 'call_1',
  tool: 'clipboard_write',
  summary: '{\n  "text": "hello"\n}',
  run: 7,
};

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  respondCalls.length = 0;
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

const button = (label: string) =>
  [...host.querySelectorAll('button')].find((b) => b.textContent === label)!;

test('renders the tool name and its arg summary', async () => {
  await act(async () =>
    root.render(<ToolApprovalCard pending={pending} onDone={() => {}} />),
  );

  expect(host.textContent).toContain('clipboard_write');
  expect(host.textContent).toContain('wants to run');
  expect(host.textContent).toContain('"text": "hello"');
});

test('each decision answers askToolRespond with the run + call id, then retires', async () => {
  // The card is controlled — `onDone` is the parent's cue to drop the
  // entry; the invoke itself is fire-and-forget.
  const done: string[] = [];
  await act(async () =>
    root.render(
      <ToolApprovalCard
        pending={pending}
        onDone={(id) => done.push(id)}
      />,
    ),
  );

  await act(async () => button('Allow once').click());
  expect(respondCalls).toEqual([[7, 'call_1', 'allow_once']]);
  expect(done).toEqual(['call_1']);

  await act(async () => button('Always allow').click());
  expect(respondCalls[1]).toEqual([7, 'call_1', 'always']);

  await act(async () => button('Deny').click());
  expect(respondCalls[2]).toEqual([7, 'call_1', 'deny']);
  expect(done).toHaveLength(3);
});

test('a runless pending still retires without answering — nothing keys it', async () => {
  // `ask_tool_respond` keys on `run:call_id`; a payload that lost its
  // run can't be answered, but the pending dies with its run anyway —
  // hiding is the same outcome as a failed invoke.
  const done: string[] = [];
  await act(async () =>
    root.render(
      <ToolApprovalCard
        pending={{ ...pending, run: undefined }}
        onDone={(id) => done.push(id)}
      />,
    ),
  );

  await act(async () => button('Allow once').click());
  expect(respondCalls).toHaveLength(0);
  expect(done).toEqual(['call_1']);
});
