import { useEffect, useRef, type ReactNode } from 'react';
import { announce } from './announce';

interface StatusProps {
  as?: 'p' | 'div' | 'span';
  className?: string;
  /** The message; nothing is drawn while there is none. */
  children: ReactNode;
}

/**
 * A status message on screen, read out when it appears or changes. A live region that arrives
 * together with its text is often not read, so the text goes to the app's always-mounted region
 * and the one on screen is silent (`aria-live="off"`), so that nothing is heard twice.
 */
export function Status({ as: Tag = 'p', className, children }: StatusProps) {
  const element = useRef<HTMLElement | null>(null);
  const said = useRef('');

  useEffect(() => {
    const text = element.current?.textContent?.trim() ?? '';
    if (text !== '' && text !== said.current) announce(text);
    said.current = text;
  });

  if (children === null || children === undefined || children === false || children === '') {
    return null;
  }
  return (
    <Tag
      ref={(node: HTMLElement | null) => {
        element.current = node;
      }}
      role="status"
      aria-live="off"
      className={className}
    >
      {children}
    </Tag>
  );
}
