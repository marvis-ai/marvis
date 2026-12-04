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

  test('explicit null args is rejected rather than treated as absent', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'x', args: null } }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"args" must be an array');
  });

  test('explicit null env is rejected rather than treated as absent', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'x', env: null } }),
    );
    expect(rows).toBeUndefined();
    expect(error).toContain('"env"');
  });

  test('a commandless entry with url errors as a remote server with the bridge hint', () => {
    // Remote (HTTP/SSE) MCP servers carry url/serverUrl instead of
    // command — Marvis is stdio-only, so the error must say THAT, not
    // the misleading "needs a command" the shape check would produce.
    for (const entry of [
      { url: 'https://api.elevenlabs.io/mcp' },
      { serverUrl: 'https://example.com/mcp' },
      { type: 'sse', url: 'https://example.com/mcp' },
      { transport: 'http' },
    ]) {
      const { rows, error } = parseMcpServersJson(JSON.stringify({ elevenlabs: entry }));
      expect(rows).toBeUndefined();
      expect(error).toContain('"elevenlabs"');
      expect(error).toContain('remote');
      expect(error).toContain('stdio');
      expect(error).toContain('mcp-remote');
    }
  });

  test('a remote entry with a valid command is not misclassified', () => {
    // command wins — a url key on an otherwise-valid stdio entry is
    // just an ignored unknown key.
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ fs: { command: 'npx', url: 'https://x' } }),
    );
    expect(error).toBeUndefined();
    expect(rows).toHaveLength(1);
  });

  test('array-form command splits into command plus leading args', () => {
    // Devin/Cursor shape: "command": ["npx", "nx", "mcp"].
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ 'nx-mcp': { command: ['npx', 'nx', 'mcp'] } }),
    );
    expect(error).toBeUndefined();
    expect(rows).toEqual([{ name: 'nx-mcp', command: 'npx', args: ['nx', 'mcp'], env: {} }]);
  });

  test('array-form command prepends to explicit args', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ x: { command: ['npx', '-y'], args: ['pkg'] } }),
    );
    expect(error).toBeUndefined();
    expect(rows![0].command).toBe('npx');
    expect(rows![0].args).toEqual(['-y', 'pkg']);
  });

  test('empty or non-string arrays are not valid commands', () => {
    expect(parseMcpServersJson(JSON.stringify({ x: { command: [] } })).error).toContain('"x"');
    expect(parseMcpServersJson(JSON.stringify({ x: { command: ['npx', 1] } })).error).toContain('"x"');
  });
});
