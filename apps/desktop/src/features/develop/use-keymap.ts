import { useEffect, useState } from 'react';
import { settingsGet } from '../../shared/ipc';
import {
  DEFAULT_KEYS,
  effectiveKeys,
  withoutCharacterKeys,
  type KeyMap,
} from '../../shared/keymap';

/**
 * The keys in use: the defaults until the settings have been read, then the user's own choices,
 * without the single-key shortcuts if they are turned off.
 * Read once when the view opens; a change in Settings takes effect the next time it does.
 */
export function useKeyMap(): KeyMap {
  const [map, setMap] = useState<KeyMap>(DEFAULT_KEYS);
  useEffect(() => {
    let alive = true;
    settingsGet().then(
      (settings) => {
        if (!alive) return;
        const keys = effectiveKeys(settings.keys ?? undefined);
        setMap(settings.single_key_shortcuts === false ? withoutCharacterKeys(keys) : keys);
      },
      () => {
        // The defaults stay: a settings file that cannot be read must not take the keys away.
      },
    );
    return () => {
      alive = false;
    };
  }, []);
  return map;
}
