/// <reference types="bun-types" />
import { describe, expect, test } from 'bun:test';
import {
  CLI_BINS,
  compatApiMode,
  compatGenerationPath,
  orderedProviders,
  providerFor,
  PROVIDERS,
} from '@/lib/providers';

describe('agent cli providers', () => {
  test('catalog gains the six cli defs after compatible', () => {
    expect(PROVIDERS.map((p) => p.id)).toEqual([
      'openai', 'anthropic', 'gemini', 'openrouter', 'ollama',
      'compatible', 'claude-code', 'codex', 'opencode',
      'gemini-cli', 'devin', 'pi',
    ]);
    for (const id of [
      'claude-code', 'codex', 'opencode', 'gemini-cli', 'devin', 'pi',
    ]) {
      expect(providerFor(id)?.cli).toBe(true);
      expect(providerFor(id)?.keyOptional).toBe(true);
    }
  });

  test('codex exposes the corrected effort union and live-model surface', () => {
    const codex = providerFor('codex');
    // `codex debug models` (2026-11): minimal exists nowhere; terra alone
    // carries ultra, so the static picker surface is the union.
    expect(codex?.effortOptions).toEqual([
      'low', 'medium', 'high', 'xhigh', 'max', 'ultra',
    ]);
    expect(codex?.liveModels).toBe(true);
    expect(codex?.badges).toEqual(['OpenAI', 'effort', 'live models']);
  });

  test('pi is a cli def with a PATH fallback binary and effort options', () => {
    const pi = providerFor('pi');
    expect(pi).toBeDefined();
    expect(pi?.cli).toBe(true);
    expect(CLI_BINS.pi).toBe('pi');
    expect(pi?.effortOptions).toEqual([
      'off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max',
    ]);
  });

  test('orderedProviders keeps config order and appends missing ids', () => {
    const ordered = orderedProviders(['devin', 'openai']);
    expect(ordered[0].id).toBe('devin');
    expect(ordered[1].id).toBe('openai');
    expect(ordered).toHaveLength(PROVIDERS.length);
    // Unknown ids skip; agents present even before first reorder.
    expect(ordered.some((d) => d.id === 'claude-code')).toBe(true);
    // `pi` is the catalog tail — an order missing it appends it last.
    expect(ordered[ordered.length - 1]?.id).toBe('pi');
  });
});

describe('compatible endpoint api mode helpers', () => {
  test('compatApiMode keeps the two explicit modes and normalizes fallback values to auto', () => {
    expect(compatApiMode('responses')).toBe('responses');
    expect(compatApiMode('chat')).toBe('chat');
    expect(compatApiMode('auto')).toBe('auto');
    expect(compatApiMode(undefined)).toBe('auto');
    expect(compatApiMode('bogus')).toBe('auto');
  });

  test('compatGenerationPath posts auto/responses to Responses and chat to chat completions', () => {
    expect(compatGenerationPath('auto')).toBe('responses');
    expect(compatGenerationPath('responses')).toBe('responses');
    expect(compatGenerationPath('chat')).toBe('chat/completions');
  });
});
