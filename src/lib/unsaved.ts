import { useEffect, useRef } from "react";

/*
 * What is on screen but stored only once a button is pressed: a form with a
 * 저장 or 추가 button, a line not sent yet. Nothing saves these by itself, so
 * closing the window or changing the account asks before it drops them.
 * (Text that saves itself is known to lib/hooks instead.)
 */
const checks = new Map<() => boolean, string>();
const FORM = "저장 버튼을 누르지 않은 내용이 있습니다.";

/** Adds a check ("is there something unsaved here?") and what to say then; returns the function that removes it. */
export function addUnsaved(check: () => boolean, text = FORM) {
  checks.set(check, text);
  return () => void checks.delete(check);
}

/** What waits for its save button, one line per kind; empty = nothing. Used by: lib/profiles. */
export const unsavedLines = () => [...new Set([...checks].filter(([check]) => check()).map(([, text]) => text))];

/** addUnsaved for a component, while it is mounted. Used by: features/chat, features/daily, features/home, features/settings. */
export function useUnsaved(dirty: boolean) {
  const now = useRef(dirty);
  now.current = dirty;
  useEffect(() => addUnsaved(() => now.current), []);
}
