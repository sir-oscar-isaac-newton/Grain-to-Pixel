import { useEffect, useState } from 'react';
import { framesOwnTags, rollTags } from '../../shared/ipc';

/**
 * The names of a frame's tags, its own and its roll's, for the picture's name. Read again when
 * `revision` changes.
 */
export function useFrameTags(frameId: string, rollId: string | null, revision: number): string[] {
  const [tags, setTags] = useState<{ frameId: string; names: string[] }>({ frameId, names: [] });

  useEffect(() => {
    let alive = true;
    Promise.all([framesOwnTags([frameId]), rollId ? rollTags(rollId) : []]).then(
      ([own, ofRoll]) => {
        const names = [...new Set([...own, ...ofRoll].map((tag) => tag.name))];
        if (alive) setTags({ frameId, names: names.sort((a, b) => a.localeCompare(b)) });
      },
      () => {
        // The picture is then named without tags.
      },
    );
    return () => {
      alive = false;
    };
  }, [frameId, rollId, revision]);

  return tags.frameId === frameId ? tags.names : [];
}
