// Runs in the page: watches the Develop view from outside the app, for measure-window.mjs. Every
// function here is sent to the window by itself and may use only its globals.
//
// Where the clock stops, and why it is the new picture: the app draws a preview or a 1:1 region
// with `putImageData` from the answer's own bytes, whose header holds the request's sequence number
// (`shared/ipc.ts`). The probe wraps `fetch`, which Tauri's IPC uses, to note each request, and
// `putImageData`, to note which request's picture went onto which canvas. A picture counts only if
// its request was sent after the user's action, and its time is that of the next animation frame.
/* global document, window, requestAnimationFrame, CanvasRenderingContext2D */

export function installProbe() {
  if (window.budgetProbe) return;
  const probe = { inputs: [], requests: [], pictures: [], hidden: false };
  window.budgetProbe = probe;
  probe.hidden = document.visibilityState !== 'visible';
  document.addEventListener('visibilitychange', () => {
    probe.hidden ||= document.visibilityState !== 'visible';
  });

  // The user's input, at the time the browser created the event.
  const types = ['dblclick', 'click', 'keydown', 'pointerdown', 'pointermove', 'pointerup'];
  for (const type of [...types, 'mousemove']) {
    window.addEventListener(
      type,
      (event) => {
        if (type === 'mousemove' && event.buttons === 0) return;
        probe.inputs.push({ type, at: event.timeStamp });
      },
      true,
    );
  }

  const send = window.fetch;
  window.fetch = function (url, options) {
    const at = performance.now();
    const answer = send.apply(this, arguments);
    const cmd = /ipc\.localhost\/(develop_[a-z_]+)$/.exec(String(url))?.[1];
    if (cmd) {
      const body = typeof options?.body === 'string' ? JSON.parse(options.body) : {};
      const request = {
        cmd,
        at,
        seq: body.seq,
        maxEdge: body.maxEdge,
        answered: null,
        ok: null,
      };
      probe.requests.push(request);
      answer.then(
        (response) => {
          request.answered = performance.now();
          request.ok = response.headers.get('Tauri-Response') === 'ok';
        },
        () => {
          request.answered = performance.now();
          request.ok = false;
        },
      );
    }
    return answer;
  };

  const put = CanvasRenderingContext2D.prototype.putImageData;
  CanvasRenderingContext2D.prototype.putImageData = function (image, ...rest) {
    put.call(this, image, ...rest);
    // A preview's pixels start after a 16 byte header, a 1:1 region's after a 32 byte one.
    const offset = image.data.byteOffset;
    if (offset !== 16 && offset !== 32) return;
    const head = new DataView(image.data.buffer);
    const picture = {
      kind: offset === 16 ? 'preview' : 'detail',
      seq: Number(head.getBigUint64(0, true)),
      width: image.width,
      height: image.height,
      drawn: performance.now(),
      frame: null,
      covers: false,
    };
    if (picture.kind === 'detail') {
      picture.x = head.getUint32(16, true);
      picture.y = head.getUint32(20, true);
      // The region shows the whole stage, so it is not the tiny one that only asks for the size.
      const own = this.canvas.getBoundingClientRect();
      const stage = this.canvas.parentElement.getBoundingClientRect();
      // 2 px of slack: the stage's box has its border, and the region may end at the picture's edge.
      picture.covers =
        own.left <= stage.left + 2 &&
        own.top <= stage.top + 2 &&
        own.right >= stage.right - 2 &&
        own.bottom >= stage.bottom - 2;
    }
    probe.pictures.push(picture);
    requestAnimationFrame(() => {
      picture.frame = performance.now();
    });
  };
}

/** Where the logs are now, to look only at what follows, a hidden window included. */
export function mark() {
  window.budgetProbe.hidden = document.visibilityState !== 'visible';
  const { inputs, requests, pictures } = window.budgetProbe;
  return { inputs: inputs.length, requests: requests.length, pictures: pictures.length };
}

/**
 * Waits for the first picture after `from` that is what `want` describes (`kind`, `maxEdge`, `below`
 * an edge, `covers`) and was asked for after the first `want.input` event, and returns both with the
 * times on the way. `{problem}` when none is drawn.
 */
export function awaitPicture(from, want, timeoutMs) {
  const probe = window.budgetProbe;
  const deadline = performance.now() + timeoutMs;
  const look = () => {
    const input = probe.inputs.slice(from.inputs).find((i) => i.type === want.input);
    if (!input) return null;
    const requests = probe.requests.slice(from.requests).filter((r) => r.at >= input.at);
    for (const picture of probe.pictures.slice(from.pictures)) {
      if (picture.frame === null || picture.kind !== want.kind) continue;
      if (want.covers && !picture.covers) continue;
      const cmd = want.kind === 'preview' ? 'develop_render' : 'develop_render_detail';
      const request = requests.find((r) => r.cmd === cmd && r.seq === picture.seq);
      if (!request || (want.maxEdge && request.maxEdge !== want.maxEdge)) continue;
      if (want.below && request.maxEdge >= want.below) continue;
      const open = requests.find((r) => r.cmd === 'develop_open');
      return { input, open, request, picture, all: requests };
    }
    return null;
  };
  return new Promise((resolve) => {
    const poll = () => {
      const seen = look();
      if (probe.hidden) resolve({ problem: 'the window was hidden' });
      else if (seen) resolve(seen);
      else if (performance.now() > deadline) resolve({ problem: 'no such picture was drawn' });
      else setTimeout(poll, 4);
    };
    poll();
  });
}

/** Waits until nothing was done by the user, asked for, answered or drawn for `quietMs`. */
export function awaitIdle(quietMs, timeoutMs) {
  const probe = window.budgetProbe;
  const deadline = performance.now() + timeoutMs;
  return new Promise((resolve) => {
    const poll = () => {
      const now = performance.now();
      const last = Math.max(
        0,
        // A debounced request comes only some time after the last input.
        probe.inputs.at(-1)?.at ?? 0,
        ...probe.requests.slice(-20).map((r) => r.answered ?? now),
        ...probe.pictures.slice(-5).map((p) => p.frame ?? now),
      );
      if (now - last >= quietMs) resolve(true);
      else if (now > deadline) resolve(false);
      else setTimeout(poll, 20);
    };
    poll();
  });
}

/** What the logs hold since `from`. */
export function since(from) {
  const { inputs, requests, pictures, hidden } = window.budgetProbe;
  return {
    inputs: inputs.slice(from.inputs),
    requests: requests.slice(from.requests),
    pictures: pictures.slice(from.pictures),
    hidden,
  };
}

/**
 * Where an element of the window is, scrolled into view: a `button` of the Develop view by its
 * text, a `slider`'s thumb by its label, a `tab` of the side column by its name, the picture's
 * `stage`, or else the first frame of the grid. With `focus` it takes the keys.
 */
export function locate({ button, slider, tab, stage, focus }) {
  const view = document.querySelector('section[aria-labelledby="develop-title"]');
  const named = (thumb) =>
    document.getElementById(thumb.getAttribute('aria-labelledby'))?.textContent === slider;
  const element = button
    ? [...view.querySelectorAll('button')].find((b) => b.textContent.trim() === button)
    : slider
      ? [...view.querySelectorAll('[role="slider"]')].find(named)
      : tab
        ? // By its own words: a changed tab also has a hidden ", changed".
          [...view.querySelectorAll('[role="tab"]')].find((t) => t.firstChild?.textContent === tab)
        : stage
          ? view.querySelector('[aria-busy][tabindex="0"]')
          : document.querySelector('[role="gridcell"]');
  if (!element) throw new Error(`not on screen: ${button ?? slider ?? tab ?? 'stage or frame'}`);
  element.scrollIntoView({ block: 'nearest' });
  if (focus) element.focus();
  const box = element.getBoundingClientRect();
  return {
    x: Math.round(box.left + box.width / 2),
    y: Math.round(box.top + box.height / 2),
    left: box.left,
    width: box.width,
    height: box.height,
  };
}

/** The frame that is open, as the backend describes it to the view. */
export async function frameFacts() {
  const invoke = window.__TAURI_INTERNALS__.invoke;
  const { items } = await invoke('frame_list', { query: { page: 0, page_size: 1 } });
  if (items.length === 0) throw new Error('the library has no frame');
  const info = await invoke('develop_open', { frameId: items[0].id });
  const settings = await invoke('settings_get');
  return {
    width: info.width,
    height: info.height,
    infrared: info.has_ir,
    dust: info.recipe.dust,
    fallback: info.dust_fallback,
    dustFlag: settings.flags?.dust_removal,
    stage: locateStage(),
    pixelRatio: window.devicePixelRatio,
  };
  function locateStage() {
    const stage = document.querySelector('[aria-busy][tabindex="0"]');
    return stage ? `${stage.clientWidth} x ${stage.clientHeight}` : 'none';
  }
}
