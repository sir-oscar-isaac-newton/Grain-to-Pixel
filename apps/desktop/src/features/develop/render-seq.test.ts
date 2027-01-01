import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

/** A counter of its own, as a newly loaded window has. */
async function load() {
  vi.resetModules();
  return (await import('./render-seq')).nextRenderSeq;
}

describe('render sequence numbers', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(5000);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('starts at the clock', async () => {
    const next = await load();
    expect(next()).toBe(5000);
  });

  it('always rises, within one millisecond and as the clock moves on', async () => {
    const next = await load();
    expect([next(), next(), next()]).toEqual([5000, 5001, 5002]);
    vi.setSystemTime(9000);
    expect(next()).toBe(9000);
  });

  it('keeps rising when the clock is set back', async () => {
    const next = await load();
    next();
    vi.setSystemTime(1000);
    expect([next(), next()]).toEqual([5001, 5002]);
  });

  it('goes on higher after the window is reloaded', async () => {
    const before = (await load())();
    vi.setSystemTime(6000);
    expect((await load())()).toBeGreaterThan(before);
  });
});
