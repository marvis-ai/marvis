/// <reference types="bun-types" />
import { describe, expect, test } from 'bun:test';
import { orderedProviders, providerFor, PROVIDERS } from '@/lib/providers';

describe('agent cli providers', () => {
  test('catalog gains the five cli defs after compatible', () => {
    expect(PROVIDERS.map((p) => p.id)).toEqual([
      'openai', 'anthropic', 'gemini', 'openrouter', 'ollama',
      'compatible', 'claude-code', 'codex', 'opencode',
      'gemini-cli', 'devin',
    ]);
    for (const id of ['claude-code', 'codex', 'opencode', 'gemini-cli', 'devin']) {
      expect(providerFor(id)?.cli).toBe(true);
      expect(providerFor(id)?.keyOptional).toBe(true);
    }
  });

  test('orderedProviders keeps config order and appends missing ids', () => {
    const ordered = orderedProviders(['devin', 'openai']);
    expect(ordered[0].id).toBe('devin');
    expect(ordered[1].id).toBe('openai');
    expect(ordered).toHaveLength(PROVIDERS.length);
    // Unknown ids skip; agents present even before first reorder.
    expect(ordered.some((d) => d.id === 'claude-code')).toBe(true);
  });
});
