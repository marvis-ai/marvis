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
    if (typeof command !== 'string' || command.trim() === '') {
      // Remote (HTTP/SSE) servers carry url/serverUrl — or an http/sse
      // type/transport — instead of a spawnable command. Marvis is
      // stdio-only, so say THAT: the bare "needs a command" reads as a
      // paste mistake and leaves the user stuck.
      if (
        typeof e.url === 'string' ||
        typeof e.serverUrl === 'string' ||
        typeof e.server_url === 'string' ||
        e.type === 'http' ||
        e.type === 'sse' ||
        e.transport === 'http' ||
        e.transport === 'sse'
      ) {
        return {
          error:
            `"${name}" is a remote server — Marvis supports stdio servers only. ` +
            `Bridge it with command "npx" and args "-y", "mcp-remote", "<the server url>"`,
        };
      }
      return { error: `"${name}" needs a non-empty string "command"` };
    }
    const args = e.args === undefined ? [] : e.args;
    if (!Array.isArray(args) || args.some((a) => typeof a !== 'string')) {
      return { error: `"${name}": "args" must be an array of strings` };
    }
    const env = e.env === undefined ? {} : e.env;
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
      command,
      args: [...leadingArgs, ...(args as string[])],
      env: env as Record<string, string>,
    });
  }
  return { rows };
};
