# MCP JSON Editor Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a JSON editing mode to Settings → Tools → MCP servers so users can paste the standard `mcpServers` snippets that MCP providers publish.

**Architecture:** A pure parse/serialize module (`src/lib/mcp-json.ts`) translates between the row list (`McpServerPref[]`) and the canonical `{"mcpServers": {...}}` text. `McpSection.tsx` gains a Form/JSON mode toggle; JSON mode is a textarea over the serialized list whose Save parses and writes through the existing `configSet('mcp.servers', rows)` whole-list chain. No Rust or IPC changes.

**Tech Stack:** React 19, TypeScript, Bun test + happy-dom, Tauri 2 webview (`apps/native`).

## Global Constraints

- Use `bun` for everything — run tests with `bun test` from `apps/native`, typecheck with `bun run check-types`.
- All webview tests live under `src/__tests__/` mirroring the source layout — never colocate.
- Cross-directory imports use the `@/` alias — never `../../`.
- Named exports only; arrow functions only.
- Storage stays `[[mcp.servers]]` in `config.toml` — do not add any file, command, or event.
- Server-side `validate_mcp_servers` stays authoritative — the client parser never duplicates name-charset/count validation.
- Spec: `docs/superpowers/specs/2026-12-03-mcp-json-editor-design.md`.

## File Structure

| File | Responsibility |
| --- | --- |
| `apps/native/src/lib/mcp-json.ts` (create) | Pure `serializeMcpServers` / `parseMcpServersJson` — the only code that knows the JSON shape |
| `apps/native/src/__tests__/lib/mcp-json.test.ts` (create) | Unit tests for the module |
| `apps/native/src/components/prefs/McpSection.tsx` (modify) | Form/JSON mode toggle, JSON editor textarea, save/cancel wiring |
| `apps/native/src/__tests__/components/prefs/McpSection.test.tsx` (modify) | Component tests for the mode; `writeError` hook in the invoke mock |

---

### Task 1: `mcp-json` parse/serialize module

**Files:**

- Create: `apps/native/src/lib/mcp-json.ts`
- Test: `apps/native/src/__tests__/lib/mcp-json.test.ts`

**Interfaces:**

- Consumes: `McpServerPref` from `@/lib/commands` — `{ name: string; command: string; args?: string[]; env?: Record<string, string> }`.
- Produces (Task 2 relies on these exact signatures):
  - `serializeMcpServers(rows: McpServerPref[]): string`
  - `parseMcpServersJson(text: string): { rows?: McpServerPref[]; error?: string }` — exactly one of `rows`/`error` is set; `rows` present means parse succeeded (possibly an empty array).

- [ ] **Step 1: Write the failing test**

Create `apps/native/src/__tests__/lib/mcp-json.test.ts`:

```ts
import { describe, expect, test } from 'bun:test';
import type { McpServerPref } from '@/lib/commands';
import { parseMcpServersJson, serializeMcpServers } from '@/lib/mcp-json';

const row = (
  name: string,
  command: string,
  args: string[] = [],
  env: Record<string, string> = {},
): McpServerPref => ({ name, command, args, env });

describe('serializeMcpServers', () => {
  test('wraps rows in the mcpServers object with name keys, omitting empty args/env', () => {
    const text = serializeMcpServers([
      row('fs', 'npx', ['-y', 'server'], { KEY: 'v' }),
      row('bare', 'uvx'),
    ]);
    expect(JSON.parse(text)).toEqual({
      mcpServers: {
        fs: { command: 'npx', args: ['-y', 'server'], env: { KEY: 'v' } },
        bare: { command: 'uvx' },
      },
    });
  });

  test('an empty list serializes as an empty mcpServers map', () => {
    expect(JSON.parse(serializeMcpServers([]))).toEqual({ mcpServers: {} });
  });
});

describe('parseMcpServersJson', () => {
  test('round-trips serialized rows', () => {
    const rows = [row('fs', 'npx', ['-y', 's'], { K: 'v' }), row('bare', 'uvx')];
    const { rows: parsed, error } = parseMcpServersJson(serializeMcpServers(rows));
    expect(error).toBeUndefined();
    expect(parsed).toEqual(rows);
  });

  test('accepts a provider snippet verbatim', () => {
    const snippet = JSON.stringify({
      mcpServers: {
        filesystem: {
          command: 'npx',
          args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
        },
      },
    });
    const { rows, error } = parseMcpServersJson(snippet);
    expect(error).toBeUndefined();
    expect(rows).toEqual([
      {
        name: 'filesystem',
        command: 'npx',
        args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
        env: {},
      },
    ]);
  });

  test('accepts a bare server map without the mcpServers wrapper', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'npx' } }),
    );
    expect(error).toBeUndefined();
    expect(rows).toEqual([{ name: 'fs', command: 'npx', args: [], env: {} }]);
  });

  test('ignores unknown keys like type and description', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({
        mcpServers: { fs: { type: 'stdio', command: 'npx', description: 'x' } },
      }),
    );
    expect(error).toBeUndefined();
    expect(rows).toHaveLength(1);
    expect(rows![0].command).toBe('npx');
  });

  test('an empty object clears the list', () => {
    expect(parseMcpServersJson('{}').rows).toEqual([]);
    expect(parseMcpServersJson('{"mcpServers":{}}').rows).toEqual([]);
  });

  test('malformed JSON reports the parse error and yields no rows', () => {
    const { rows, error } = parseMcpServersJson('{not json');
    expect(rows).toBeUndefined();
    expect(error).toContain('Invalid JSON');
  });

  test('non-object top level is rejected', () => {
    expect(parseMcpServersJson('[]').error).toContain('Expected an object');
    expect(parseMcpServersJson('"str"').error).toContain('Expected an object');
  });

  test('an entry without a string command names the server in the error', () => {
    const { rows, error } = parseMcpServersJson(JSON.stringify({ fs: { args: [] } }));
    expect(rows).toBeUndefined();
    expect(error).toContain('"fs"');
  });

  test('non-array args is rejected per server', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'x', args: 'nope' } }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"args" must be an array');
  });

  test('env with non-string values is rejected per server', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'x', env: { K: 1 } } }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"env"');
  });
});
```

- [ ] **Step 2: Run test to verify it fails**

Run: `cd apps/native && bun test src/__tests__/lib/mcp-json.test.ts`
Expected: FAIL — module `@/lib/mcp-json` does not exist.

- [ ] **Step 3: Write the implementation**

Create `apps/native/src/lib/mcp-json.ts`:

```ts
/**
 * mcp-json — serialize/parse the MCP server list in the standard
 * `{"mcpServers": {...}}` shape MCP providers publish, so a README
 * snippet pastes verbatim into the Settings JSON editor. Storage stays
 * `[[mcp.servers]]` in config.toml — this module is only the text
 * translation for the editor textarea; validation beyond shape
 * (name charset, count caps) stays server-side in validate_mcp_servers.
 */
import type { McpServerPref } from './commands';

/** Rows → canonical JSON: wrapped, 2-space indent, the server name as
 *  the object key, `args`/`env` omitted when empty — byte-comparable to
 *  what providers document. */
export const serializeMcpServers = (rows: McpServerPref[]): string => {
  const map: Record<string, unknown> = {};
  for (const row of rows) {
    const entry: Record<string, unknown> = { command: row.command };
    if (row.args && row.args.length > 0) entry.args = row.args;
    if (row.env && Object.keys(row.env).length > 0) entry.env = row.env;
    map[row.name] = entry;
  }
  return JSON.stringify({ mcpServers: map }, null, 2);
};

/** Textarea text → rows. Lenient unwrapping: a top-level `mcpServers`
 *  key is unwrapped (other top-level keys ignored), otherwise the
 *  top-level object IS the server map — providers sometimes document
 *  only the inner fragment. Shape errors name the server key; unknown
 *  keys (`type`, `description`, …) are ignored. */
export const parseMcpServersJson = (
  text: string,
): { rows?: McpServerPref[]; error?: string } => {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch (e) {
    return { error: `Invalid JSON: ${e instanceof Error ? e.message : String(e)}` };
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    return { error: 'Expected an object of servers, e.g. {"mcpServers": {...}}' };
  }
  let map = parsed as Record<string, unknown>;
  if ('mcpServers' in map) {
    const inner = map.mcpServers;
    if (typeof inner !== 'object' || inner === null || Array.isArray(inner)) {
      return { error: '"mcpServers" must be an object of servers' };
    }
    map = inner as Record<string, unknown>;
  }
  const rows: McpServerPref[] = [];
  for (const [name, entry] of Object.entries(map)) {
    if (typeof entry !== 'object' || entry === null || Array.isArray(entry)) {
      return { error: `"${name}" must be an object with a "command"` };
    }
    const e = entry as Record<string, unknown>;
    if (typeof e.command !== 'string' || e.command.trim() === '') {
      return { error: `"${name}" needs a non-empty string "command"` };
    }
    const args = e.args ?? [];
    if (!Array.isArray(args) || args.some((a) => typeof a !== 'string')) {
      return { error: `"${name}": "args" must be an array of strings` };
    }
    const env = e.env ?? {};
    if (
      typeof env !== 'object' ||
      env === null ||
      Array.isArray(env) ||
      Object.values(env).some((v) => typeof v !== 'string')
    ) {
      return { error: `"${name}": "env" must be an object of string values` };
    }
    rows.push({
      name,
      command: e.command,
      args: args as string[],
      env: env as Record<string, string>,
    });
  }
  return { rows };
};
```

- [ ] **Step 4: Run test to verify it passes**

Run: `cd apps/native && bun test src/__tests__/lib/mcp-json.test.ts`
Expected: PASS — all 11 tests.

- [ ] **Step 5: Typecheck**

Run: `cd apps/native && bun run check-types`
Expected: no errors.

- [ ] **Step 6: Commit**

```bash
git add apps/native/src/lib/mcp-json.ts apps/native/src/__tests__/lib/mcp-json.test.ts
git commit -m "prefs: mcp-json parse/serialize module for the standard mcpServers shape"
```

---

### Task 2: JSON editing mode in `McpSection`

**Files:**

- Modify: `apps/native/src/components/prefs/McpSection.tsx`
- Test: `apps/native/src/__tests__/components/prefs/McpSection.test.tsx`

**Interfaces:**

- Consumes: `serializeMcpServers`, `parseMcpServersJson` from `@/lib/mcp-json` (Task 1).
- Produces: nothing new — the section writes through the existing `configSet('mcp.servers', rows)`.

- [ ] **Step 1: Extend the invoke mock with a writeError hook**

In `apps/native/src/__tests__/components/prefs/McpSection.test.tsx`, add a module-level variable next to `let status` (line ~17):

```ts
let writeError: string | null = null;
```

Change the `config_set` branch of the invoke mock (lines 43-49) to reject before mutating when armed:

```ts
    if (command === 'config_set') {
      invocations.push(['config_set', args]);
      if (writeError) {
        const err = writeError;
        writeError = null;
        return Promise.reject(err);
      }
      if (args!.key === 'mcp.servers') {
        servers = args!.value as McpServerPref[];
      }
      return Promise.resolve({ mcp: wireMcp(servers) });
    }
```

Reset it in `beforeEach` alongside the other resets:

```ts
  writeError = null;
```

- [ ] **Step 2: Write the failing tests**

Append to `apps/native/src/__tests__/components/prefs/McpSection.test.tsx`. Note the `set` helper is lifted out of the existing editor test so all tests share it — move it to module level right after the `afterEach` block (it closes over `host`, which is fine since `host` is a module-level `let`):

```ts
/** Native setter + happy-dom Event — the exact MemoryTab.test.tsx
 *  pattern (`win.HTMLInputElement` — the bare globals don't exist in
 *  these tests): the patched React setter would update the input's
 *  value tracker and swallow the synthetic change. */
const set = async (label: string, value: string) => {
  const field = host.querySelector(`[aria-label="${label}"]`) as
    | HTMLInputElement
    | HTMLTextAreaElement;
  expect(field).toBeTruthy();
  const proto =
    field.tagName === 'TEXTAREA'
      ? win.HTMLTextAreaElement.prototype
      : win.HTMLInputElement.prototype;
  Object.getOwnPropertyDescriptor(proto, 'value')!.set!.call(field, value);
  await act(async () =>
    field.dispatchEvent(new win.Event('input', { bubbles: true }) as unknown as Event),
  );
};

const clickButton = async (text: string) => {
  const button = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === text,
  ) as HTMLButtonElement;
  expect(button).toBeTruthy();
  await act(async () => button.click());
};

const jsonToggle = () =>
  Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'JSON',
  ) as HTMLButtonElement;
```

(The existing test 'the editor parses args lines and KEY=VALUE env into the write' keeps working verbatim if its inline `set` definition is removed and it uses the module-level one — make that edit in the same commit.)

Then the new tests:

```ts
test('the JSON toggle serializes the confirmed list into the textarea', async () => {
  servers = [{ name: 'fs', command: 'npx', args: ['-y', 's'], env: { K: 'v' } }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea).toBeTruthy();
  expect(JSON.parse(textarea.value)).toEqual({
    mcpServers: { fs: { command: 'npx', args: ['-y', 's'], env: { K: 'v' } } },
  });
});

test('pasting a provider snippet writes the parsed rows and returns to form mode', async () => {
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const snippet = JSON.stringify(
    {
      mcpServers: {
        filesystem: {
          command: 'npx',
          args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
        },
      },
    },
    null,
    2,
  );
  await set('MCP servers JSON', snippet);
  await clickButton('Save');
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  expect(write).toBeTruthy();
  const args = write![1] as { key: string; value: McpServerPref[] };
  expect(args.key).toBe('mcp.servers');
  expect(args.value).toEqual([
    {
      name: 'filesystem',
      command: 'npx',
      args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
      env: {},
    },
  ]);
  // Success exits JSON mode — the row renders in the form list.
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeNull();
  expect(host.textContent).toContain('filesystem');
});

test('malformed JSON shows the error, writes nothing, and stays in JSON mode', async () => {
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  await set('MCP servers JSON', '{nope');
  await clickButton('Save');
  await act(async () => Promise.resolve());
  expect(host.textContent).toContain('Invalid JSON');
  expect(invocations.some(([c]) => c === 'config_set')).toBe(false);
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeTruthy();
});

test('a server-side rejection surfaces the error and keeps the draft', async () => {
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const draft = JSON.stringify({ mcpServers: { BAD: { command: 'x' } } });
  await set('MCP servers JSON', draft);
  writeError = 'invalid mcp server name "BAD" — 1–32 chars of a-z, 0-9, \'-\'';
  await clickButton('Save');
  await act(async () => Promise.resolve());
  expect(host.textContent).toContain('invalid mcp server name');
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea).toBeTruthy();
  expect(textarea.value).toBe(draft);
});

test('Cancel discards the draft and returns to form mode unchanged', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  await set('MCP servers JSON', '{"mcpServers":{}}');
  await clickButton('Cancel');
  expect(invocations.some(([c]) => c === 'config_set')).toBe(false);
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeNull();
  expect(host.textContent).toContain('fs');
});

test('a config-changed event while editing does not clobber the draft', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  await set('MCP servers JSON', '{"mcpServers":{}}');
  servers = [{ name: 'other', command: 'x', args: [], env: {} }];
  await act(async () => listeners.forEach((l) => l()));
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea.value).toBe('{"mcpServers":{}}');
});

test('the JSON toggle is disabled while a form edit is open', async () => {
  await act(async () => root.render(<McpSection />));
  expect(jsonToggle().disabled).toBe(false);
  // Open the form-mode Add-server editor (the bottom row's button).
  const add = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server' && !b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => add.click());
  expect(jsonToggle().disabled).toBe(true);
});
```

- [ ] **Step 3: Run tests to verify they fail**

Run: `cd apps/native && bun test src/__tests__/components/prefs/McpSection.test.tsx`
Expected: the 6 new tests FAIL (no 'JSON' button / no textarea); the pre-existing tests still PASS.

- [ ] **Step 4: Implement JSON mode in `McpSection.tsx`**

Four edits to `apps/native/src/components/prefs/McpSection.tsx`:

**Edit 1 — import** (add to the imports, after the `events` import):

```ts
import { parseMcpServersJson, serializeMcpServers } from '@/lib/mcp-json';
```

**Edit 2 — example placeholder constant** (module level, after the `INPUT` const):

```ts
/** What the empty textarea offers — the exact wrapper shape providers
 *  document, so a first paste is verbatim. */
const JSON_EXAMPLE = `{
  "mcpServers": {
    "fs": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "/path/to/dir"]
    }
  }
}`;
```

**Edit 3 — state + handlers** inside `McpSection`. Add state beside the existing `useState` calls:

```ts
  const [mode, setMode] = useState<'form' | 'json'>('form');
  const [jsonDraft, setJsonDraft] = useState('');
```

Add handlers after the existing `reload` const:

```ts
  /** Entering JSON mode snapshots the confirmed list — never the
   *  in-flight write state — so the textarea always opens from the same
   *  rows the form shows. */
  const enterJson = () => {
    setSaveError('');
    setJsonDraft(serializeMcpServers(confirmed.current));
    setMode('json');
  };

  const cancelJson = () => {
    setSaveError('');
    setMode('form');
  };

  /** Whole-list replace through the existing serialized chain — the
   *  JSON document IS the list, so the update ignores `current`.
   *  Server-side validate_mcp_servers stays authoritative; its
   *  rejection keeps the draft in JSON mode. */
  const saveJson = () => {
    const { rows, error: parseError } = parseMcpServersJson(jsonDraft);
    setSaveError(parseError ?? '');
    if (!rows) return;
    void write(() => rows)
      .then(() => setMode('form'))
      .catch((e) => setSaveError(typeof e === 'string' ? e : 'Save failed'));
  };
```

**Edit 4 — header toggle.** Replace the existing header block:

```tsx
      <div className='mt-6 mb-2 flex items-center justify-between'>
        <h3 className='text-[13px] font-[550]'>MCP servers</h3>
        <button
          type='button'
          aria-label='Reload MCP servers'
          className={cn(BTN_SM, BTN_OUTLINE, 'inline-flex items-center gap-1.5')}
          disabled={reloading}
          onClick={reload}>
          <RefreshCwIcon className='size-3' />
          {reloading ? 'Reloading…' : 'Reload'}
        </button>
      </div>
```

with:

```tsx
      <div className='mt-6 mb-2 flex items-center justify-between'>
        <h3 className='text-[13px] font-[550]'>MCP servers</h3>
        <span className='inline-flex items-center gap-2'>
          <span className='inline-flex rounded-lg border border-border p-0.5'>
            {(['form', 'json'] as const).map((m) => (
              <button
                key={m}
                type='button'
                className={cn(
                  'rounded-md px-2 py-0.5 text-[11px] transition-colors disabled:opacity-40',
                  mode === m ? 'bg-input-well text-foreground' : 'text-muted-foreground',
                )}
                disabled={mode === 'json' || (m === 'json' && editing !== null)}
                onClick={() => (m === 'json' ? enterJson() : setMode('form'))}>
                {m === 'form' ? 'Form' : 'JSON'}
              </button>
            ))}
          </span>
          <button
            type='button'
            aria-label='Reload MCP servers'
            className={cn(BTN_SM, BTN_OUTLINE, 'inline-flex items-center gap-1.5')}
            disabled={reloading}
            onClick={reload}>
            <RefreshCwIcon className='size-3' />
            {reloading ? 'Reloading…' : 'Reload'}
          </button>
        </span>
      </div>
```

**Edit 5 — JSON mode body.** Wrap the existing `<div className={PRF_ROWS}>…</div>` (the whole list block, ending before `{error && <p className={PROV_ERR}>{error}</p>}`) in a conditional. The structure becomes:

```tsx
      {mode === 'json' ? (
        <div className={PRF_ROWS}>
          <div className={cn(PRF_ROW, 'flex-col items-stretch gap-2.5 border-b-0')}>
            <textarea
              aria-label='MCP servers JSON'
              placeholder={JSON_EXAMPLE}
              spellCheck={false}
              className={cn(INPUT, 'min-h-56 resize-y font-mono text-[11.5px] leading-relaxed')}
              value={jsonDraft}
              onChange={(e) => setJsonDraft(e.target.value)}
            />
            <p className={PR_SUB}>
              Standard <code>mcpServers</code> format — paste a provider's snippet verbatim.
              Env values are plaintext in config.toml — no real secrets.
            </p>
            {saveError && <p className={PROV_ERR}>{saveError}</p>}
            <div className='flex justify-end gap-2'>
              <button type='button' className={cn(BTN_SM, BTN_OUTLINE)} onClick={cancelJson}>
                Cancel
              </button>
              <button type='button' className={cn(BTN_SM, BTN_PRIMARY)} onClick={saveJson}>
                Save
              </button>
            </div>
          </div>
        </div>
      ) : (
        <div className={PRF_ROWS}>
          …existing rows/empty-state/editor content, unchanged…
        </div>
      )}
```

(The `editing` form editor's own Cancel/Add-server/Save buttons stay inside the form branch exactly as they are — JSON mode replaces the whole list region.)

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd apps/native && bun test src/__tests__/components/prefs/McpSection.test.tsx`
Expected: PASS — all tests, old and new.

- [ ] **Step 6: Full verification**

Run from `apps/native`:

1. `bun test` — the whole webview suite passes.
2. `bun run check-types` — no TypeScript errors.

- [ ] **Step 7: Commit**

```bash
git add apps/native/src/components/prefs/McpSection.tsx apps/native/src/__tests__/components/prefs/McpSection.test.tsx
git commit -m "prefs: json editing mode for mcp servers — paste provider mcpServers snippets"
```

---

## Self-Review Notes

- **Spec coverage:** toggle (Edit 4), textarea + Cancel/Save (Edit 5), canonical format + lenient unwrap (Task 1 module), parse/server-side error behavior (handlers + tests), `{}` clears (lib test), no-clobber on config-changed (test; by construction since `refresh` never touches `jsonDraft`/`mode`), form-edit toggle disable (Edit 4 + test), YAGNI exclusions untouched. All spec rows covered.
- **Type consistency:** `serializeMcpServers`/`parseMcpServersJson` names and the `{rows?, error?}` result shape are identical in Tasks 1 and 2. `write(() => rows)` matches the existing `write(update: (current) => next)` signature — a zero-arg function is assignable.
