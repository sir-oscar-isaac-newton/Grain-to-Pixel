import { create } from 'zustand';

/** The tabs of the Develop view's side column, in the order they are shown. */
export const TABS = ['film', 'crop', 'basic', 'colour', 'detail'] as const;
export type DevelopTab = (typeof TABS)[number];

interface TabState {
  /**
   * The open tab: Basic at start. It stays until the app closes, also when another frame is opened
   * or the view is left; it is not saved in the settings.
   */
  tab: DevelopTab;
  setTab: (tab: DevelopTab) => void;
}

export const useTabStore = create<TabState>((set) => ({
  tab: 'basic',
  setTab: (tab) => set({ tab }),
}));

/** Goes back to the tab at start (tests). */
export function resetTabStore() {
  useTabStore.setState({ tab: 'basic' });
}
