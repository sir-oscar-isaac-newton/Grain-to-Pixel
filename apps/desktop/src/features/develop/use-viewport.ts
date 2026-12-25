import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from 'react';
import {
  FIT_VIEW,
  MAX_ZOOM,
  ZOOM_STEP,
  actualSize,
  panBy,
  resolveView,
  roomFor,
  zoomTo,
  type Point,
  type Size,
  type View,
} from './viewport';

export interface Viewport {
  /** Attach to the stage element: its size is the room the image has. */
  stageRef: RefObject<HTMLDivElement>;
  /** The size of the stage, and of the image on it (0 until measured). */
  stage: Size;
  image: Size;
  /** The view as drawn (a fitting view follows the stage). */
  view: View;
  /** True when the image is at the fit zoom (nothing to pan). */
  fitting: boolean;
  fit: () => void;
  actual: () => void;
  /** Zooms to `zoom` about the centre of the stage (1:1 is one zoom, see `oneToOneZoom`). */
  zoomToValue: (zoom: number) => void;
  zoomIn: () => void;
  zoomOut: () => void;
  /** Moves a zoomed picture by this many pixels, as a drag would. */
  pan: (delta: Point) => void;
}

/**
 * Pan and zoom of an image of `image` size on a stage: wheel to zoom around the cursor, drag to
 * pan, and commands for the buttons and keys. The zoom is kept when the preview changes size (see
 * `viewport.ts`), so a sharper preview replaces a rougher one without the picture moving. `margin`
 * keeps that many pixels of the stage free around the picture (see `roomFor`).
 */
export function useViewport(
  image: Size | null,
  panEnabled = true,
  ceiling: number = MAX_ZOOM,
  margin = 0,
): Viewport {
  const stageRef = useRef<HTMLDivElement>(null);
  const [stage, setStage] = useState<Size>({ width: 0, height: 0 });
  const [view, setView] = useState<View>(FIT_VIEW);
  const size = useMemo<Size>(
    () => ({ width: image?.width ?? 0, height: image?.height ?? 0 }),
    [image?.width, image?.height],
  );

  useLayoutEffect(() => {
    const element = stageRef.current;
    if (!element) return;
    const read = () => setStage({ width: element.clientWidth, height: element.clientHeight });
    read();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(read);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const room = useMemo(() => roomFor(stage, margin), [stage, margin]);
  // Latest values for the listeners below, which are attached once.
  const live = useRef({ view, stage: room, size, panEnabled, ceiling });
  live.current = { view, stage: room, size, panEnabled, ceiling };

  const resolved = useMemo(
    () => resolveView(view, room, size, ceiling),
    [view, room, size, ceiling],
  );

  const zoomBy = useCallback((factor: number, anchor?: Point) => {
    const { view: v, stage: s, size: i, ceiling: c } = live.current;
    const current = resolveView(v, s, i, c);
    setView(zoomTo(v, current.zoom * factor, anchor ?? { x: 0, y: 0 }, s, i, c));
  }, []);

  // The wheel zooms around the cursor. It needs a listener that may cancel the page scroll, which
  // React's own wheel handlers cannot do.
  useEffect(() => {
    const element = stageRef.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      // With Ctrl held, the app zoom (tauri.conf.json) listens on the window: over the picture the
      // wheel zooms the picture only.
      if (event.ctrlKey) event.stopPropagation();
      const box = element.getBoundingClientRect();
      const anchor = {
        x: event.clientX - box.left - box.width / 2,
        y: event.clientY - box.top - box.height / 2,
      };
      zoomBy(event.deltaY < 0 ? ZOOM_STEP : 1 / ZOOM_STEP, anchor);
    };
    element.addEventListener('wheel', onWheel, { passive: false });

    // Dragging pans a zoomed image (the view does the same for the arrow keys, with `pan`).
    const onMouseDown = (event: MouseEvent) => {
      if (event.button !== 0 || !live.current.panEnabled) return;
      const { view: v, stage: s, size: i, ceiling: c } = live.current;
      if (resolveView(v, s, i, c).fit) return;
      event.preventDefault();
      let last = { x: event.clientX, y: event.clientY };
      const move = (e: MouseEvent) => {
        const delta = { x: e.clientX - last.x, y: e.clientY - last.y };
        last = { x: e.clientX, y: e.clientY };
        const now = live.current;
        setView(panBy(now.view, delta, now.stage, now.size, now.ceiling));
      };
      const stop = () => {
        window.removeEventListener('mousemove', move);
        window.removeEventListener('mouseup', stop);
      };
      window.addEventListener('mousemove', move);
      window.addEventListener('mouseup', stop);
    };
    element.addEventListener('mousedown', onMouseDown);
    return () => {
      element.removeEventListener('wheel', onWheel);
      element.removeEventListener('mousedown', onMouseDown);
    };
  }, [zoomBy]);

  const fit = useCallback(() => setView(FIT_VIEW), []);
  const actual = useCallback(() => {
    const { view: v, stage: s, size: i, ceiling: c } = live.current;
    setView(actualSize(v, s, i, c));
  }, []);
  const zoomToValue = useCallback((zoom: number) => {
    const { view: v, stage: s, size: i, ceiling: c } = live.current;
    setView(zoomTo(v, zoom, { x: 0, y: 0 }, s, i, c));
  }, []);
  const zoomIn = useCallback(() => zoomBy(ZOOM_STEP), [zoomBy]);
  const zoomOut = useCallback(() => zoomBy(1 / ZOOM_STEP), [zoomBy]);
  const pan = useCallback((delta: Point) => {
    const now = live.current;
    setView(panBy(now.view, delta, now.stage, now.size, now.ceiling));
  }, []);

  return {
    stageRef,
    stage,
    image: size,
    view: resolved,
    fitting: resolved.fit,
    fit,
    actual,
    zoomToValue,
    zoomIn,
    zoomOut,
    pan,
  };
}
