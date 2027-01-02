import { act } from '@testing-library/react';
import { useTabStore, type DevelopTab } from './tab-store';

/**
 * Opens a tab of the Develop view, before or after it is drawn, without the clicks. A test of what
 * a change of tab does (picking ends and so on) clicks the tab instead.
 */
export function showTab(tab: DevelopTab) {
  act(() => useTabStore.setState({ tab }));
}
