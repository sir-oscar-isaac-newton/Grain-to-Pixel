import { defaultRangeExtractor, type Range } from '@tanstack/react-virtual';

/**
 * A virtualizer's `rangeExtractor` that also draws the item at `index`, wherever the list is
 * scrolled: the one `aria-activedescendant` names must be in the page.
 */
export function keepRendered(index: number) {
  return (range: Range): number[] => {
    const drawn = defaultRangeExtractor(range);
    if (index < 0 || index >= range.count || drawn.includes(index)) return drawn;
    return [...drawn, index].sort((a, b) => a - b);
  };
}
