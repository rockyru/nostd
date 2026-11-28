import { openExternalUrl } from '../ipc/client';

/**
 * Handles a click inside rendered Markdown: any `<a href>` is kept from
 * navigating the app's webview, and http(s) links open in the system
 * browser. Returns true when the click was on a link.
 */
export function handleExternalLinkClick(ev: MouseEvent): boolean {
  const anchor = (ev.target as HTMLElement | null)?.closest?.('a[href]') as HTMLAnchorElement | null;
  if (!anchor) return false;
  ev.preventDefault();
  const href = anchor.getAttribute('href') ?? '';
  void openExternalUrl(href).catch(() => undefined);
  return true;
}
