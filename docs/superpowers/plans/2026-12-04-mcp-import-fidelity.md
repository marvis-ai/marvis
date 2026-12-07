# MCP Import Fidelity & Per-Server Disable Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Paste a real-world agent-CLI MCP config into Marvis and have it import fully — remote entries auto-bridged, `disabled` states preserved — plus per-server enable/disable toggles end-to-end.

**Architecture:** Rust gains a `disabled` flag on `McpServerPref`; the lifecycle treats disabled rows as absent (reusing the removal machinery verbatim). The webview parser converts remote entries to `mcp-remote` bridge rows, collects all errors, normalizes names, and maps `disabled`/`enabled`. The UI gets a per-row switch. Spec: `docs/superpowers/specs/2026-12-04-mcp-import-fidelity-design.md`.

**Tech Stack:** Rust (Tauri 2), React 19 + TypeScript, Bun test + happy-dom, cargo test.

## Global Constraints

- `bun` for webview everything: tests `bun test` from `apps/native`, typecheck `bun run check-types`.
- Rust verification: `cargo test` from `apps/native/src-tauri`.
- Webview tests under `src/__tests__/` mirroring source layout; `@/` alias for cross-directory imports; named exports; arrow functions.
- `env`/`headers` values are plaintext in config.toml — never log or echo them.
- Servers still spawn lazily; edits apply on next Ask or Reload — this plan does not change spawn semantics.
- Server-side validation stays authoritative for name charset/length caps; the client parser normalizes but never re-validates.

## File Structure

| File | Responsibility |
| --- | --- |
| `apps/native/src-tauri/src/config/prefs.rs` | `disabled` field, cap 32 |
| `apps/native/src-tauri/src/tools/mcp.rs` | `ensure_all` disabled filtering, `status` disabled reporting + tests |
| `apps/native/src-tauri/src/config/tests.rs` | validation/serde tests |
| `apps/native/src/lib/commands.ts` | TS types: `disabled?` on pref, `'disabled'` in state union |
| `apps/native/src/lib/mcp-json.ts` | bridge/collect/normalize/disabled parsing + serialization |
| `apps/native/src/components/prefs/McpSection.tsx` | row switch, state line, draft fidelity |
| `apps/native/src/__tests__/lib/mcp-json.test.ts` | parser tests |
| `apps/native/src/__tests__/components/prefs/McpSection.test.tsx` | UI tests |

---

### Task 1: Rust — `disabled` field, lifecycle, status, cap

**Files:**

- Modify: `apps/native/src-tauri/src/config/prefs.rs`
- Modify: `apps/native/src-tauri/src/tools/mcp.rs`
- Test: `apps/native/src-tauri/src/config/tests.rs` and the test module inside `tools/mcp.rs`

**Interfaces:**

- Consumes: nothing new.
- Produces: `McpServerPref.disabled: bool` (serde: absent/false = live, `skip_serializing_if = "is_false"`); `mcp_status` rows with `state` ∈ `alive | dead | not_spawned | disabled`. Later tasks rely on both.

- [ ] **Step 1: Write the failing Rust tests**

In `apps/native/src-tauri/src/config/tests.rs`, extend the MCP section. The `server()` helper (around line 815) constructs `McpServerPref` literally — it and every other struct literal in the codebase will need `disabled: false` added once the field exists (compile errors will find them all; do that in Step 3). Add these tests:

```rust
#[test]
fn mcp_server_disabled_roundtrips_and_is_omitted_when_false() {
    // Wire shape: disabled appears only when true — absent means live,
    // so existing configs are unchanged.
    let mut on = server("fs", "npx");
    on.disabled = true;
    let v = serde_json::to_value(&on).unwrap();
    assert_eq!(v["disabled"], json!(true));
    let off = server("fs", "npx");
    assert!(serde_json::to_value(&off).unwrap().get("disabled").is_none());
    // Reading a row without the key defaults to live.
    let back: McpServerPref = serde_json::from_value(json!({"name": "fs", "command": "npx"})).unwrap();
    assert!(!back.disabled);
}

#[test]
fn mcp_servers_cap_is_32() {
    let rows: Vec<_> = (0..17).map(|i| server(&format!("s{i}"), "npx")).collect();
    assert!(validate_mcp_servers(rows).is_ok(), "17 rows — the real-world config — fits");
    let too_many: Vec<_> = (0..33).map(|i| server(&format!("s{i}"), "npx")).collect();
    assert!(validate_mcp_servers(too_many).is_err());
}
```

In `apps/native/src-tauri/src/tools/mcp.rs`'s test module — mirror the fixture style of the existing `reload_respawns_and_removed_servers_die` test (the `fake_row`/`python3_available` pattern). Add:

```rust
#[tokio::test]
async fn disabled_rows_never_spawn_and_kill_on_disable() {
    if !python3_available() {
        eprintln!("python3 missing — skipping");
        return;
    }
    let svc = McpService::new();
    let rows = vec![fake_row("fake")];
    svc.ensure_all(&rows, None).await;
    assert_eq!(svc.status(&rows)[0].state, "alive");

    // The same row, now disabled: the next ensure kills the child and
    // the status reads disabled — the removal machinery does the work.
    let mut disabled_rows = vec![fake_row("fake")];
    disabled_rows[0].disabled = true;
    svc.ensure_all(&disabled_rows, None).await;
    assert_eq!(svc.status(&disabled_rows)[0].state, "disabled");
    assert!(svc.specs().is_empty());

    // Re-enabling respawns lazily on the next ensure.
    svc.ensure_all(&rows, None).await;
    assert_eq!(svc.status(&rows)[0].state, "alive");
}

#[tokio::test]
async fn disabled_row_without_history_reports_disabled_not_spawned() {
    let svc = McpService::new();
    let mut rows = vec![row("off", "npx")];
    rows[0].disabled = true;
    svc.ensure_all(&rows, None).await;
    let st = svc.status(&rows);
    assert_eq!(st[0].state, "disabled");
    assert!(st[0].tools.is_empty());
}
```

(If the test module's helpers construct `McpServerPref` literally — `row()` at ~line 1338 and `fake_row` — they need `disabled: false` too.)

Run: `cd apps/native/src-tauri && cargo test mcp 2>&1 | tail -20`
Expected: FAIL to compile — no field `disabled` on `McpServerPref`.

- [ ] **Step 2: Add the field + validation cap in `prefs.rs`**

In the `McpServerPref` struct (after `env`):

```rust
    /// Toggled off in Settings — never spawned, killed on the next
    /// reconcile, tools stay unadvertised. Absent means live: existing
    /// configs need no migration.
    #[serde(skip_serializing_if = "is_false")]
    pub disabled: bool,
```

(The `is_false` helper already exists at ~line 726. Note the struct is `#[serde(default)]` at container level, so absent deserializes to false with no attribute needed on the field itself.)

In `validate_mcp_servers`, change the cap:

```rust
    if list.len() > 32 {
        return Err("at most 32 mcp servers".to_string());
    }
```

- [ ] **Step 3: Lifecycle + status in `tools/mcp.rs`**

**`ensure_all`** — at the very top of the method, before the removal reconcile, filter disabled rows out of the working set. The existing removal machinery then tombstones their slots and kills any live children for free:

```rust
    pub(crate) async fn ensure_all(&self, rows: &[McpServerPref], env_path: Option<&str>) {
        // Disabled rows reconcile as absent — the removal path below
        // tombstones their slots and kills any live child, and nothing
        // spawns them back. Re-enabling is just the row returning.
        let rows: Vec<McpServerPref> = rows.iter().filter(|r| !r.disabled).cloned().collect();
        let rows: &[McpServerPref] = &rows;
        // …existing body unchanged…
```

(Shadowing keeps the rest of the body byte-identical.)

**`status`** — in `McpService::status`, short-circuit disabled rows before the slot lookup:

```rust
        rows.iter()
            .map(|row| {
                let fallback = || McpServerStatus { /* unchanged */ };
                if row.disabled {
                    let mut s = fallback();
                    s.state = "disabled";
                    return s;
                }
                // …rest unchanged…
```

**Compile-fix constructors:** `cargo build`/`cargo test` will surface every `McpServerPref` struct literal missing the field — the test helpers in `tools/mcp.rs` (`row`, `fake_row` and its variants) and `config/tests.rs` (`server()`), plus any others. Add `disabled: false` to each.

- [ ] **Step 4: Run the tests**

Run: `cd apps/native/src-tauri && cargo test 2>&1 | tail -6`
Expected: PASS — the new tests plus the whole existing suite.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/config/prefs.rs apps/native/src-tauri/src/config/tests.rs apps/native/src-tauri/src/tools/mcp.rs
git commit -m "mcp: per-server disabled flag — filtered out of the reconcile, killed live, status reads disabled"
```

---

### Task 2: Webview — parser upgrades + TS types

**Files:**

- Modify: `apps/native/src/lib/commands.ts`
- Modify: `apps/native/src/lib/mcp-json.ts`
- Test: `apps/native/src/__tests__/lib/mcp-json.test.ts`

**Interfaces:**

- Consumes: Task 1's wire shape (`disabled` key optional on rows; `'disabled'` status state).
- Produces: same signatures as before — `serializeMcpServers(rows): string`, `parseMcpServersJson(text): { rows?: McpServerPref[]; error?: string }` — semantics extended per below. Task 3 relies on `McpServerPref.disabled?` in TS.

- [ ] **Step 1: Write the failing tests**

Append inside the `describe('parseMcpServersJson')` and `describe('serializeMcpServers')` blocks of `apps/native/src/__tests__/lib/mcp-json.test.ts` as appropriate:

```ts
  test('a url entry bridges to mcp-remote instead of erroring', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ elevenlabs: { serverUrl: 'https://elevenlabs.io/mcp' } }),
    );
    expect(error).toBeUndefined();
    expect(rows).toEqual([
      {
        name: 'elevenlabs',
        command: 'npx',
        args: ['-y', 'mcp-remote', 'https://elevenlabs.io/mcp'],
        env: {},
      },
    ]);
  });

  test('url and server_url keys bridge identically; transport/type markers bridge too', () => {
    for (const entry of [
      { url: 'http://localhost:8288/mcp' },
      { server_url: 'http://x/mcp' },
      { url: 'http://x/mcp', transport: 'http' },
      { url: 'http://x/mcp', type: 'sse' },
    ]) {
      const { rows, error } = parseMcpServersJson(JSON.stringify({ s: entry }));
      expect(error).toBeUndefined();
      expect(rows![0].command).toBe('npx');
      expect(rows![0].args!.slice(0, 2)).toEqual(['-y', 'mcp-remote']);
    }
  });

  test('remote markers without any url are the only remaining remote error', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ s: { transport: 'http' } }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"s"');
    expect(error).toContain('remote');
  });

  test('headers convert to --header args in order', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({
        mg: { url: 'https://mcp.example.com/mcp', headers: { 'x-access-token': 'abc', 'x-two': '2' } },
      }),
    );
    expect(error).toBeUndefined();
    expect(rows![0].args).toEqual([
      '-y', 'mcp-remote', 'https://mcp.example.com/mcp',
      '--header', 'x-access-token: abc',
      '--header', 'x-two: 2',
    ]);
  });

  test('headers with non-string values error naming the entry', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ mg: { url: 'http://x', headers: { k: 1 } } }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"mg"');
    expect(error).toContain('headers');
  });

  test('command plus url keeps the command — stdio wins', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'npx', url: 'https://x' } }),
    );
    expect(error).toBeUndefined();
    expect(rows![0].command).toBe('npx');
    expect(rows![0].args).toEqual([]);
  });

  test('remote entries keep their env and pass disabled through', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ r: { url: 'http://x/mcp', env: { A: '1' }, disabled: true } }),
    );
    expect(error).toBeUndefined();
    expect(rows![0].env).toEqual({ A: '1' });
    expect(rows![0].disabled).toBe(true);
  });

  test('disabled true and enabled false both mark the row; absent means live', () => {
    const { rows } = parseMcpServersJson(
      JSON.stringify({
        a: { command: 'x', disabled: true },
        b: { command: 'x', enabled: false },
        c: { command: 'x', enabled: true },
        d: { command: 'x' },
      }),
    );
    expect(rows!.map((r) => r.disabled ?? false)).toEqual([true, true, false, false]);
  });

  test('names normalize to the lowercase hyphen charset', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ MiniMax: { command: 'x' }, 'My Server': { command: 'y' } }),
    );
    expect(error).toBeUndefined();
    expect(rows!.map((r) => r.name)).toEqual(['minimax', 'my-server']);
  });

  test('names normalizing empty or colliding are errors naming the original keys', () => {
    expect(parseMcpServersJson(JSON.stringify({ '___': { command: 'x' } })).error).toContain('"___"');
    const dup = parseMcpServersJson(
      JSON.stringify({ 'My Server': { command: 'x' }, 'my-server': { command: 'y' } }),
    );
    expect(dup.rows).toBeUndefined();
    expect(dup.error).toContain('My Server');
  });

  test('multiple bad entries all surface in one error', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({
        good: { command: 'x' },
        bad1: { args: 'nope' },
        bad2: { command: 'x', args: 5 },
      }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"bad1"');
    expect(error).toContain('"bad2"');
  });

  test('serialize emits disabled only when true', () => {
    const text = serializeMcpServers([
      { name: 'a', command: 'x', args: [], env: {}, disabled: true },
      { name: 'b', command: 'y', args: [], env: {} },
    ]);
    const parsed = JSON.parse(text);
    expect(parsed.mcpServers.a.disabled).toBe(true);
    expect('disabled' in parsed.mcpServers.b).toBe(false);
  });
```

Also update the two pre-existing remote tests: 'a commandless entry with url errors as a remote server with the bridge hint' is now WRONG — url entries bridge. Replace it with the narrower behavior: remove that test entirely (the new tests cover the bridge), keeping only the assertion shape for `{ transport: 'http' }` without url — which the new 'remote markers without any url' test covers. Delete the obsolete test. The 'a remote entry with a valid command is not misclassified' test stays valid (it duplicates the new stdio-wins test — keep both, harmless).

Run: `cd apps/native && bun test src/__tests__/lib/mcp-json.test.ts 2>&1 | tail -5`
Expected: FAIL — the new tests fail (bridge/normalize/disabled/collection unimplemented).

- [ ] **Step 2: TS types in `commands.ts`**

In `McpServerPref` add after `env`:

```ts
  /** Toggled off in Settings — never spawned. Absent means live. */
  disabled?: boolean;
```

In `McpServerStatus`, extend the union:

```ts
  state: 'alive' | 'dead' | 'not_spawned' | 'disabled';
```

- [ ] **Step 3: Rewrite the parse logic in `mcp-json.ts`**

Replace the per-entry loop body and the result shape of `parseMcpServersJson` with collection semantics. Full replacement of the section from `const rows: McpServerPref[] = [];` to the end of the function:

```ts
  const rows: McpServerPref[] = [];
  const errors: string[] = [];
  const seen = new Map<string, string>(); // normalized name → original key
  for (const [rawName, entry] of Object.entries(map)) {
    const fail = (message: string) => {
      errors.push(message);
    };
    if (typeof entry !== 'object' || entry === null || Array.isArray(entry)) {
      fail(`"${rawName}" must be an object with a "command"`);
      continue;
    }
    const e = entry as Record<string, unknown>;

    // Name normalization: lowercase, invalid runs collapse to one
    // hyphen, edges trimmed. The namespace charset is machine-level —
    // pasting "My Server" should not be a spelling test.
    const name = rawName
      .toLowerCase()
      .replace(/[^a-z0-9-]+/g, '-')
      .replace(/^-+|-+$/g, '');
    if (!name) {
      fail(`"${rawName}" normalizes to an empty server name`);
      continue;
    }
    const clash = seen.get(name);
    if (clash !== undefined) {
      fail(`"${rawName}" and "${clash}" normalize to the same server name "${name}"`);
      continue;
    }

    // Array-form command (`["npx", "nx", "mcp"]` — the Devin/Cursor
    // shape) splits into the command plus leading args.
    let command = e.command;
    let leadingArgs: string[] = [];
    if (
      Array.isArray(command) &&
      command.length > 0 &&
      command.every((c) => typeof c === 'string')
    ) {
      [command, ...leadingArgs] = command as string[];
    }

    // Remote entries — url/serverUrl/server_url, or an http/sse
    // type/transport without a spawnable command — bridge through
    // mcp-remote: the same conversion users perform by hand. command
    // wins when present (a url key on a stdio entry is ignored).
    const url = [e.url, e.serverUrl, e.server_url].find((u) => typeof u === 'string') as
      | string
      | undefined;
    const remoteMarked =
      e.type === 'http' || e.type === 'sse' || e.type === 'streamable-http' ||
      e.transport === 'http' || e.transport === 'sse' || e.transport === 'streamable-http';
    let bridgedArgs: string[] | null = null;
    if ((typeof command !== 'string' || command.trim() === '') && (url !== undefined || remoteMarked)) {
      if (url === undefined || url.trim() === '') {
        fail(`"${rawName}" is a remote server but has no url to bridge`);
        continue;
      }
      let headerArgs: string[] = [];
      if (e.headers !== undefined) {
        const h = e.headers;
        if (typeof h !== 'object' || h === null || Array.isArray(h)) {
          fail(`"${rawName}": "headers" must be an object of string values`);
          continue;
        }
        const pairs = Object.entries(h as Record<string, unknown>);
        if (pairs.some(([, v]) => typeof v !== 'string')) {
          fail(`"${rawName}": "headers" must be an object of string values`);
          continue;
        }
        headerArgs = pairs.flatMap(([k, v]) => ['--header', `${k}: ${v as string}`]);
      }
      command = 'npx';
      bridgedArgs = ['-y', 'mcp-remote', url, ...headerArgs];
    }

    if (typeof command !== 'string' || command.trim() === '') {
      fail(`"${rawName}" needs a non-empty string "command"`);
      continue;
    }
    const args = e.args === undefined ? [] : e.args;
    if (!Array.isArray(args) || args.some((a) => typeof a !== 'string')) {
      fail(`"${rawName}": "args" must be an array of strings`);
      continue;
    }
    const env = e.env === undefined ? {} : e.env;
    if (
      typeof env !== 'object' ||
      env === null ||
      Array.isArray(env) ||
      Object.values(env).some((v) => typeof v !== 'string')
    ) {
      fail(`"${rawName}": "env" must be an object of string values`);
      continue;
    }
    // disabled wins; enabled:false is the same fact in the other dialect.
    const disabled = e.disabled === true || (e.disabled === undefined && e.enabled === false);
    seen.set(name, rawName);
    rows.push({
      name,
      command,
      // Remote entries' explicit args append after the bridge/header
      // args (lenient, preserves user data); stdio entries combine
      // array-command leading args with explicit args.
      args: bridgedArgs
        ? [...bridgedArgs, ...(args as string[])]
        : [...leadingArgs, ...(args as string[])],
      env: env as Record<string, string>,
      ...(disabled ? { disabled: true } : {}),
    });
  }
  if (errors.length > 0) {
    return { error: errors.join('\n') };
  }
  return { rows };
```

Note: the `...(disabled ? { disabled: true } : {})` spread keeps the wire lean (absent = live), matching serde.

- [ ] **Step 4: Serialization emits `disabled`**

In `serializeMcpServers`, inside the loop after the env lines:

```ts
    if (row.disabled) entry.disabled = true;
```

- [ ] **Step 5: Run tests + typecheck**

Run: `cd apps/native && bun test src/__tests__/lib/mcp-json.test.ts 2>&1 | tail -4` — all pass.
Run: `cd apps/native && bun run check-types` — clean.

- [ ] **Step 6: Commit**

```bash
git add apps/native/src/lib/commands.ts apps/native/src/lib/mcp-json.ts apps/native/src/__tests__/lib/mcp-json.test.ts
git commit -m "mcp-json: bridge remote entries, collect all errors, normalize names, map disabled/enabled"
```

---

### Task 3: Webview UI — row switch, state line, draft fidelity

**Files:**

- Modify: `apps/native/src/components/prefs/McpSection.tsx`
- Test: `apps/native/src/__tests__/components/prefs/McpSection.test.tsx`

**Interfaces:**

- Consumes: `Switch` from `./bits` — props `{ checked: boolean; onChange: (on: boolean) => void; disabled?: boolean; ariaLabel: string }`; `McpServerPref.disabled?` from Task 2.
- Produces: nothing new externally.

- [ ] **Step 1: Write the failing tests**

Append to `apps/native/src/__tests__/components/prefs/McpSection.test.tsx`:

```ts
test('the row switch writes the toggled disabled flag', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  const toggle = host.querySelector('button[role="switch"]') as HTMLButtonElement;
  expect(toggle).toBeTruthy();
  expect(toggle.getAttribute('aria-checked')).toBe('true'); // live by default
  await act(async () => toggle.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  const args = write![1] as { value: McpServerPref[] };
  expect(args.value[0].disabled).toBe(true);
});

test('a disabled row renders the disabled state line and an off switch', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  status = [
    { name: 'fs', command: 'npx', args: [], state: 'disabled', error: null, tools: [] },
  ];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('disabled');
  const toggle = host.querySelector('button[role="switch"]') as HTMLButtonElement;
  expect(toggle.getAttribute('aria-checked')).toBe('false');
});

test('editing a disabled row in the form preserves the flag', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  await act(async () => root.render(<McpSection />));
  const edit = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Edit',
  ) as HTMLButtonElement;
  await act(async () => edit.click());
  await set('Server command', 'uvx');
  const save = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Save' && b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => save.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  const args = write![1] as { value: McpServerPref[] };
  expect(args.value[0].command).toBe('uvx');
  expect(args.value[0].disabled).toBe(true);
});

test('json mode round-trips the disabled flag', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const textarea = host.querySelector('[aria-label="MCP servers JSON"]') as HTMLTextAreaElement;
  expect(JSON.parse(textarea.value).mcpServers.fs.disabled).toBe(true);
});
```

Run: `cd apps/native && bun test src/__tests__/components/prefs/McpSection.test.tsx 2>&1 | tail -5`
Expected: the new tests FAIL (no switch yet; draft drops the flag).

- [ ] **Step 2: Implement in `McpSection.tsx`**

**Edit 1 — import the Switch** (extend the `./bits` import):

```ts
import { PrefRow, Switch } from './bits';
```

**Edit 2 — draft fidelity.** The `Draft` interface gains the flag:

```ts
interface Draft {
  name: string;
  command: string;
  argsText: string;
  envText: string;
  /** Carried through hidden — the row switch owns this flag, but a
   *  form edit must not silently drop it. */
  disabled: boolean;
}
```

`draftFor` gains `disabled: s?.disabled ?? false,` and `parseDraft`'s row construction gains `disabled: draft.disabled || undefined` — hmm, cleaner: spread conditional like the parser: build the row then only include when true:

```ts
  return {
    row: {
      name: draft.name.trim(),
      command: draft.command.trim(),
      args,
      env,
      ...(draft.disabled ? { disabled: true } : {}),
    },
  };
```

**Edit 3 — state line.** In `stateLine`, before the not_spawned branch:

```ts
  if (s?.state === 'disabled') return 'disabled — enable to spawn on next use';
```

Hmm — also cover the case where the config row is disabled but no status row exists/loaded yet. The row itself knows: `stateLine` only receives status. Keep it simple — status rows always exist for configured rows server-side; nothing more needed.

**Edit 4 — the row switch.** Inside the server-row `PrefRow` children, BEFORE the Edit button:

```tsx
                <Switch
                  checked={!s.disabled}
                  ariaLabel={`${s.disabled ? 'Enable' : 'Disable'} ${s.name}`}
                  disabled={pendingWrites > 0}
                  onChange={() =>
                    void write((current) =>
                      current.map((x) =>
                        x.name === s.name
                          ? { ...x, ...(x.disabled ? {} : { disabled: true }), ...(x.disabled ? { disabled: undefined } : {}) }
                          : x,
                      ),
                    ).catch(() => {})
                  }
                />
```

WAIT — that toggling expression is convoluted. Implement it cleanly instead:

```tsx
                <Switch
                  checked={!s.disabled}
                  ariaLabel={`${s.disabled ? 'Enable' : 'Disable'} ${s.name}`}
                  disabled={pendingWrites > 0}
                  onChange={() =>
                    void write((current) =>
                      current.map((x) => {
                        if (x.name !== s.name) return x;
                        const next = { ...x };
                        if (next.disabled) delete next.disabled;
                        else next.disabled = true;
                        return next;
                      }),
                    ).catch(() => {})
                  }
                />
```

(Use this second version exactly — delete/assign keeps absent-means-live lean.)

**Edit 5 — multi-line error display.** The parser now newline-joins collected errors; the JSON-mode error paragraph must render the breaks. Find the error `<p>` shown in JSON mode (the `jsonError` render) and add `whitespace-pre-line` to its className.

- [ ] **Step 3: Run tests**

Run: `cd apps/native && bun test src/__tests__/components/prefs/McpSection.test.tsx 2>&1 | tail -4` — all pass.
Then full verification: `cd apps/native && bun test 2>&1 | tail -3` and `bun run check-types` — suite green, types clean.

- [ ] **Step 4: Commit**

```bash
git add apps/native/src/components/prefs/McpSection.tsx apps/native/src/__tests__/components/prefs/McpSection.test.tsx
git commit -m "prefs: per-server enable switch for mcp rows; form edits preserve the disabled flag"
```

---

## Self-Review Notes

- **Spec coverage:** disabled end-to-end (Tasks 1+3), auto-bridge + headers (Task 2), error collection (Task 2), normalization (Task 2), cap 32 (Task 1), form-draft fidelity (Task 3), JSON round-trip of disabled (Tasks 2+3). Docs check assigned to final review — README/AGENTS claims about stdio-only are a fast-follow note, not a task.
- **Type consistency:** `disabled?: boolean` TS ↔ `disabled: bool` Rust with absent=false; `'disabled'` added to the status union in the same task that serializes rows carrying it. `parseMcpServersJson`/`serializeMcpServers` signatures unchanged — Task 3 consumes them without adjustment.
