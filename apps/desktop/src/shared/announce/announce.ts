import { useEffect } from 'react';
import { create } from 'zustand';

/** A line for screen readers; an urgent one (a failure) interrupts. */
export interface Announcement {
  id: number;
  text: string;
  urgent: boolean;
}

/** How many lines of each kind stay in their live region. */
const KEPT = 3;

/** What the app's live regions hold (see `app/Announcer`). */
export const useAnnouncements = create<{ messages: readonly Announcement[] }>(() => ({
  messages: [],
}));

let nextId = 0;

/** Has a screen reader say `text`. It is added to a region that is always there, so it is heard. */
export function announce(text: string, urgent = false) {
  const { messages } = useAnnouncements.getState();
  const same = messages.filter((m) => m.urgent === urgent).slice(1 - KEPT);
  const other = messages.filter((m) => m.urgent !== urgent);
  nextId += 1;
  useAnnouncements.setState({ messages: [...other, ...same, { id: nextId, text, urgent }] });
}

/** The jobs whose end is told by the view that shows them. */
const claimed = new Set<string>();

export function isClaimed(jobId: string): boolean {
  return claimed.has(jobId);
}

/**
 * Says that this view tells how the job ended, in its own words, so the app does not say it too.
 * The claim ends with the view: a job that finishes after it was left is announced by the app.
 */
export function useClaimJob(jobId: string | null) {
  useEffect(() => {
    if (jobId === null) return;
    claimed.add(jobId);
    return () => {
      claimed.delete(jobId);
    };
  }, [jobId]);
}

/** Back to nothing said (tests). */
export function resetAnnouncements() {
  claimed.clear();
  useAnnouncements.setState({ messages: [] });
}
