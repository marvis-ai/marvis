import type { CSSProperties } from 'react';

/* Inline-style consts shared across the landing sections — keeps repeated
 * values (split-grid alignment, lead spacing) in one place instead of
 * duplicating the literals per file. The section stack gap lives in CSS
 * (.section-stack) so it can contract on smaller viewports. */

export const splitGrid: CSSProperties = { alignItems: 'start', gap: '64px' };

export const leadTop: CSSProperties = { marginTop: '20px' };

export const surfaceBg: CSSProperties = { background: 'var(--surface)' };
