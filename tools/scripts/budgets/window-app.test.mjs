// Tests of the folder handling and of the code that runs in the page, with stand-ins for its globals.
/* global window, document */
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterEach, beforeEach, describe, it } from 'node:test';
import { claimFolders, removeFolders, waitUntilUsable } from './window-app.mjs';
import { awaitIdle, awaitPicture, installProbe, mark } from './window-probe.mjs';

describe('the isolated folders', () => {
  let root;
  let dirs;
  beforeEach(() => {
    root = mkdtempSync(path.join(tmpdir(), 'gtp-budget-test-'));
    dirs = [path.join(root, 'config'), path.join(root, 'data')];
  });
  afterEach(() => rmSync(root, { recursive: true, force: true }));

  it('are made, taken again and removed', () => {
    claimFolders(dirs);
    claimFolders(dirs);
    removeFolders(dirs);
    assert.deepEqual(dirs.map(existsSync), [false, false]);
  });

  it('are refused and kept when one was made by something else', () => {
    claimFolders([dirs[0]]);
    mkdirSync(dirs[1]);
    writeFileSync(path.join(dirs[1], 'someone.txt'), 'theirs');
    assert.throws(() => claimFolders(dirs), /not made by this script/);
    removeFolders(dirs);
    assert.ok(existsSync(path.join(dirs[1], 'someone.txt')));
  });
});

describe('in the page', () => {
  const names = ['document', 'window', 'requestAnimationFrame', 'CanvasRenderingContext2D'];
  const before = names.map((name) => [name, globalThis[name]]);
  let visibility;
  let fetched;
  let heard;
  beforeEach(() => {
    visibility = 'visible';
    heard = [];
    globalThis.document = {
      get visibilityState() {
        return visibility;
      },
      addEventListener: (_, listener) => heard.push(listener),
      querySelector: () => null,
    };
    globalThis.window = { addEventListener: () => {}, fetch: () => fetched };
    globalThis.requestAnimationFrame = (callback) => setTimeout(callback, 0);
    globalThis.CanvasRenderingContext2D = class {
      putImageData() {}
    };
  });
  afterEach(() => {
    for (const [name, value] of before) {
      if (value === undefined) delete globalThis[name];
      else globalThis[name] = value;
    }
  });

  it('a request that failed counts as answered', async () => {
    fetched = Promise.reject(new Error('gone'));
    installProbe();
    await window.fetch('http://ipc.localhost/develop_render', { body: '{}' }).catch(() => {});
    assert.equal(window.budgetProbe.requests[0].ok, false);
    assert.equal(await awaitIdle(20, 1000), true);
  });

  it('a window hidden before the mark does not spoil what follows, one hidden after it does', async () => {
    installProbe();
    const turn = (state) => {
      visibility = state;
      for (const listener of heard) listener();
    };
    const want = { input: 'click', kind: 'preview' };
    turn('hidden');
    turn('visible');
    const from = mark();
    assert.deepEqual(await awaitPicture(from, want, 20), { problem: 'no such picture was drawn' });
    turn('hidden');
    turn('visible');
    assert.deepEqual(await awaitPicture(from, want, 20), { problem: 'the window was hidden' });
  });

  it('a view that never becomes usable ends the wait', async () => {
    await assert.rejects(waitUntilUsable(20), /did not become usable/);
  });

  it('an error in a later look ends the wait too', async () => {
    let looks = 0;
    document.querySelector = () => {
      looks += 1;
      if (looks > 1) throw new Error('broken page');
      return null;
    };
    await assert.rejects(waitUntilUsable(5000), /broken page/);
  });
});
