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
});
