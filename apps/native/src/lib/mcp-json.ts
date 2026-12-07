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
    if (row.disabled) entry.disabled = true;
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
};
