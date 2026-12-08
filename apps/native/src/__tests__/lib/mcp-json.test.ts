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

  test('serialize emits disabled only when true', () => {
    const text = serializeMcpServers([
      { name: 'a', command: 'x', args: [], env: {}, disabled: true },
      { name: 'b', command: 'y', args: [], env: {} },
    ]);
    const parsed = JSON.parse(text);
    expect(parsed.mcpServers.a.disabled).toBe(true);
    expect('disabled' in parsed.mcpServers.b).toBe(false);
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

  test('Boolean disabled takes precedence; otherwise enabled false marks the row', () => {
    const { rows } = parseMcpServersJson(
      JSON.stringify({
        a: { command: 'x', disabled: true, enabled: true },
        b: { command: 'x', enabled: false },
        c: { command: 'x', disabled: false, enabled: false },
        d: { command: 'x' },
        e: { command: 'x', disabled: 'false', enabled: false },
      }),
    );
    expect(rows!.map((r) => r.disabled ?? false)).toEqual([true, true, false, false, true]);
  });

  test('names normalize to the lowercase hyphen charset', () => {
    const { rows, error } = parseMcpServersJson(
      JSON.stringify({ MiniMax: { command: 'x' }, 'My Server': { command: 'y' } }),
    );
    expect(error).toBeUndefined();
    expect(rows!.map((r) => r.name)).toEqual(['minimax', 'my-server']);
  });

  test('JSON round trips preserve existing tool namespaces', () => {
    const original = ['-local', 'local-', '---', 'local'].map((name) => row(name, 'x'));
    expect(parseMcpServersJson(serializeMcpServers(original))).toEqual({ rows: original });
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
});
