import { renderMarkdownHtml } from './markdown';

export const DEFAULT_MARKDOWN_CACHE_ENTRIES = 250;
export const DEFAULT_MARKDOWN_CACHE_MAX_CHARS = 2_000_000;

/**
 * Bounded LRU cache for rendered Markdown HTML with a dedicated single-slot
 * streaming buffer so live token deltas never evict completed messages.
 */
export class MarkdownHtmlCache {
  private readonly entries = new Map<string, string>();
  private totalChars = 0;
  private streamingSlot: { key: string; html: string } | null = null;

  constructor(
    private readonly maxEntries = DEFAULT_MARKDOWN_CACHE_ENTRIES,
    private readonly maxTotalChars = DEFAULT_MARKDOWN_CACHE_MAX_CHARS,
  ) {}

  get size(): number {
    return this.entries.size;
  }

  get totalCachedChars(): number {
    return this.totalChars;
  }

  render(text: string, workspaceRoot?: string | null, isStreaming = false): string {
    const root = workspaceRoot ?? '';
    const key = `${root}\0${text}`;

    if (isStreaming) {
      if (this.streamingSlot && this.streamingSlot.key === key) {
        return this.streamingSlot.html;
      }
      const existing = this.entries.get(key);
      if (existing !== undefined) return existing;
      const html = renderMarkdownHtml(text, root || null);
      this.streamingSlot = { key, html };
      return html;
    }

    const hit = this.entries.get(key);
    if (hit !== undefined) {
      // Promote to most-recently-used
      this.entries.delete(key);
      this.entries.set(key, hit);
      return hit;
    }

    const html =
      this.streamingSlot && this.streamingSlot.key === key
        ? this.streamingSlot.html
        : renderMarkdownHtml(text, root || null);

    if (this.streamingSlot && this.streamingSlot.key === key) {
      this.streamingSlot = null;
    }

    // Do not cache a single pathological payload larger than half the total budget.
    if (html.length <= this.maxTotalChars / 2) {
      this.entries.set(key, html);
      this.totalChars += html.length;
      this.evictIfNeeded();
    }

    return html;
  }

  clear(): void {
    this.entries.clear();
    this.totalChars = 0;
    this.streamingSlot = null;
  }

  private evictIfNeeded(): void {
    while (
      this.entries.size > this.maxEntries ||
      (this.totalChars > this.maxTotalChars && this.entries.size > 1)
    ) {
      const oldestKey = this.entries.keys().next().value;
      if (oldestKey === undefined) break;
      const oldestVal = this.entries.get(oldestKey);
      this.entries.delete(oldestKey);
      if (oldestVal) {
        this.totalChars = Math.max(0, this.totalChars - oldestVal.length);
      }
    }
  }
}
