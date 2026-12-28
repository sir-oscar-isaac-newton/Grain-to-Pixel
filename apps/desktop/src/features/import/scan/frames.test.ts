import { describe, expect, it } from 'vitest';
import type { RollFraming, RollPreviewImage } from '../../../shared/ipc';
import {
  addressStep,
  columnAt,
  formatFrameList,
  frameBoxes,
  framesFound,
  heldCount,
  jpegUrl,
  MAX_SHIFT,
  MAX_SPACING,
  movedBy,
  moveFrame,
  NO_CORRECTIONS,
  parseFrameList,
  positionsToSend,
  resetFrame,
  setSpacing,
  shiftAll,
  shownTop,
} from './frames';

/** Three frames of 900 addresses on a strip of 30 columns, 100 addresses each. */
const framing: RollFraming = {
  preview_id: 3,
  frames: [
    { top: 1050, length: 900 },
    { top: 2080, length: 900 },
    { top: 3060, length: 900 },
  ],
  column_addresses: Array.from({ length: 30 }, (_, x) => 1000 + 100 * x),
  first: 1000,
  end: 4000,
};

const tops = (c = NO_CORRECTIONS) => [1, 2, 3].map((n) => shownTop(framing, c, n));

describe('parseFrameList', () => {
  it('reads numbers and ranges, in any order and overlapping, as ascending frames', () => {
    for (const [text, frames] of [
      ['1-6, 9, 12', [1, 2, 3, 4, 5, 6, 9, 12]],
      ['  12,9 ,1 - 3', [1, 2, 3, 9, 12]],
      ['4\u20136, 5-7, 6', [4, 5, 6, 7]],
      ['40', [40]],
      ['2-2', [2]],
    ] as const) {
      expect(parseFrameList(text, null), text).toEqual({ frames, problem: null });
    }
  });

  it.each([
    ['', 'empty'],
    ['   ', 'empty'],
    ['1,', 'notList'],
    ['1;2', 'notList'],
    ['a', 'notList'],
    ['1 2', 'notList'],
    ['-3', 'notList'],
    ['1-', 'notList'],
    ['2.5', 'notList'],
    ['6-3', 'reversed'],
    ['0', 'outside'],
    ['41', 'outside'],
    ['1-99999999999', 'outside'],
  ])('says what is wrong with "%s"', (text, key) => {
    expect(parseFrameList(text, null).problem?.key).toBe(`import.scanner.list.${key}`);
  });

  it('names the number of frames found for a frame the film does not have', () => {
    expect(parseFrameList('1, 37', 36).problem).toEqual({
      key: 'import.scanner.list.beyond',
      count: 36,
    });
    expect(parseFrameList('36', 36).problem).toBeNull();
    expect(parseFrameList('37', null).problem).toBeNull();
  });
});

describe('formatFrameList', () => {
  it('writes runs as ranges, and reads back', () => {
    expect(formatFrameList([])).toBe('');
    expect(formatFrameList([4])).toBe('4');
    expect(formatFrameList([1, 2, 3, 4, 5, 6, 9, 12])).toBe('1-6, 9, 12');
    expect(formatFrameList([7, 8])).toBe('7-8');
    const frames = [2, 3, 5, 39, 40];
    expect(parseFrameList(formatFrameList(frames), null).frames).toEqual(frames);
  });
});

describe('the corrections', () => {
  it('leave every frame exactly where it was found when there are none', () => {
    expect(tops()).toEqual([1050, 2080, 3060]);
    expect(positionsToSend(framing, NO_CORRECTIONS, [1, 2, 3])).toEqual([]);
  });

  it('keep a frame found beyond the limits where it was found', () => {
    const tight = { ...framing, end: 3500, first: 1100 };
    expect([1, 2, 3].map((n) => shownTop(tight, NO_CORRECTIONS, n))).toEqual([1050, 2080, 3060]);
  });

  it('move all frames together, hold them at an end and bring them back exactly', () => {
    expect(tops(shiftAll(NO_CORRECTIONS, 20))).toEqual([1070, 2100, 3080]);
    const far = shiftAll(NO_CORRECTIONS, 500);
    expect(tops(far)).toEqual([1550, 2580, 3100]);
    expect(heldCount(framing, far)).toBe(1);
    expect(tops(shiftAll(far, far.shift - 500))).toEqual([1050, 2080, 3060]);
    const back = shiftAll(NO_CORRECTIONS, -200);
    expect(tops(back)).toEqual([1000, 1880, 2860]);
    expect(heldCount(framing, back)).toBe(1);
  });

  it('change the spacing per frame after the first, and back exactly', () => {
    expect(tops(setSpacing(NO_CORRECTIONS, 10))).toEqual([1050, 2090, 3080]);
    const wide = setSpacing(NO_CORRECTIONS, 100);
    expect(tops(wide)).toEqual([1050, 2180, 3100]);
    expect(heldCount(framing, wide)).toBe(1);
    expect(tops(setSpacing(wide, 0))).toEqual([1050, 2080, 3060]);
    expect(tops(setSpacing(NO_CORRECTIONS, -30))).toEqual([1050, 2050, 3000]);
  });

  it('bound the shift and the spacing', () => {
    expect(shiftAll(NO_CORRECTIONS, 1e9).shift).toBe(MAX_SHIFT);
    expect(shiftAll(NO_CORRECTIONS, -1e9).shift).toBe(-MAX_SHIFT);
    expect(setSpacing(NO_CORRECTIONS, 1e9).spacing).toBe(MAX_SPACING);
    expect(setSpacing(NO_CORRECTIONS, -1e9).spacing).toBe(-MAX_SPACING);
  });

  it('move one frame alone, and never off the film', () => {
    const moved = moveFrame(framing, NO_CORRECTIONS, 2, 2200);
    expect(tops(moved)).toEqual([1050, 2200, 3060]);
    expect(movedBy(framing, moved, 2)).toBe(120);
    expect(tops(moveFrame(framing, NO_CORRECTIONS, 1, 0))).toEqual([1000, 2080, 3060]);
    expect(tops(moveFrame(framing, NO_CORRECTIONS, 3, 9999))).toEqual([1050, 2080, 3100]);
    expect(moveFrame(framing, moved, 2, 2080).nudges).toEqual({});
  });

  it('take a move at a limit from what is shown, so there is no dead zone', () => {
    const held = shiftAll(NO_CORRECTIONS, 500);
    expect(shownTop(framing, held, 3)).toBe(3100);
    const back = moveFrame(framing, held, 3, shownTop(framing, held, 3) - 42);
    expect(shownTop(framing, back, 3)).toBe(3058);
    const past = moveFrame(framing, NO_CORRECTIONS, 3, 9999);
    expect(shownTop(framing, moveFrame(framing, past, 3, shownTop(framing, past, 3) - 42), 3)).toBe(
      3058,
    );
  });

  it('put one frame back where it was found, also when all are moved', () => {
    const all = setSpacing(shiftAll(moveFrame(framing, NO_CORRECTIONS, 2, 2200), 30), 5);
    const reset = resetFrame(all, 2);
    expect(tops(reset)).toEqual([1080, 2080, 3100]);
    expect(resetFrame(moveFrame(framing, NO_CORRECTIONS, 2, 2200), 2).nudges).toEqual({});
  });

  it('send only chosen frames that are not where they were found', () => {
    const c = moveFrame(framing, moveFrame(framing, NO_CORRECTIONS, 1, 1100), 2, 2100);
    expect(positionsToSend(framing, c, [2, 3])).toEqual([{ frame: 2, top: 2100 }]);
    expect(positionsToSend(framing, c, [1, 2, 3, 4])).toEqual([
      { frame: 1, top: 1100 },
      { frame: 2, top: 2100 },
    ]);
  });
});

describe('the strip', () => {
  const columns = [100, 140, 140, 190, 230];

  it('puts an address in the first column that reaches it, and reckons past the last', () => {
    expect([0, 100, 101, 140, 141, 190, 230].map((a) => columnAt(columns, a))).toEqual([
      0, 0, 1, 1, 3, 3, 4,
    ]);
    expect(columnAt(columns, 230 + 84)).toBe(6);
    expect(columnAt([], 5)).toBe(0);
  });

  it('knows how many addresses a column stands for', () => {
    expect(addressStep(columns)).toBe(32.5);
    expect(addressStep([])).toBe(42);
    expect(addressStep([7, 7])).toBe(42);
  });

  const preview: RollPreviewImage = {
    frame_count: 3,
    pitch: 10,
    strip_width: 30,
    strip_height: 8,
    strip_jpeg: [],
    framing,
  };

  it('boxes the frames where they are shown', () => {
    expect(frameBoxes(preview, NO_CORRECTIONS)).toEqual([
      { n: 1, left: 1, width: 9 },
      { n: 2, left: 11, width: 9 },
      // The strip ends before this frame does, so its end is reckoned on.
      { n: 3, left: 21, width: expect.closeTo(9.43, 1) },
    ]);
    expect(frameBoxes(preview, shiftAll(NO_CORRECTIONS, 100))[0]).toEqual({
      n: 1,
      left: 2,
      width: 9,
    });
  });

  it('boxes evenly spaced frames where their places are not known', () => {
    const plain = { ...preview, framing: null };
    expect(frameBoxes(plain, NO_CORRECTIONS).map((b) => b.left)).toEqual([0, 10, 20]);
    expect(framesFound({ ...plain, frame_count: 50 })).toBe(40);
  });

  it('turns the JPEG bytes into a data URL', () => {
    expect(jpegUrl([255, 216])).toBe('data:image/jpeg;base64,/9g=');
  });
});
