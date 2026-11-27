import { describe, expect, it, vi } from 'vitest';
import {
  computeVirtualWindow,
  estimateBlockHeight,
  recordMeasuredHeight,
  type VirtualBlockEstimateInput,
} from '../utils/virtualTimeline';
import { StreamBatcher } from '../utils/streamBatcher';
import { MarkdownHtmlCache } from '../utils/markdownCache';

function makeBlocks(count: number): VirtualBlockEstimateInput[] {
  return Array.from({ length: count }, (_, idx) => ({
    id: `b-${idx}`,
    kind: 'item',
    itemKind: idx % 2 === 0 ? 'user' : 'assistant',
    textLength: 160,
  }));
}

describe('virtualTimeline', () => {
  it('renders all blocks directly below the virtualization threshold', () => {
    const blocks = makeBlocks(10);
    const win = computeVirtualWindow(blocks, new Map(), {
      scrollTop: 0,
      viewportHeight: 500,
      stickToBottom: true,
    });
    expect(win.virtualized).toBe(false);
    expect(win.startIndex).toBe(0);
    expect(win.endIndex).toBe(10);
    expect(win.topSpacerPx).toBe(0);
    expect(win.bottomSpacerPx).toBe(0);
  });

  it('anchors cleanly to the bottom with zero bottom spacer when stickToBottom is true', () => {
    const blocks = makeBlocks(120);
    const win = computeVirtualWindow(blocks, new Map(), {
      scrollTop: 0,
      viewportHeight: 600,
      stickToBottom: true,
      overscanPx: 400,
    });
    expect(win.virtualized).toBe(true);
    expect(win.endIndex).toBe(120);
    expect(win.startIndex).toBeGreaterThan(80);
    expect(win.topSpacerPx).toBeGreaterThan(0);
    expect(win.bottomSpacerPx).toBe(0);
  });

  it('windows around scrollTop with top and bottom spacers when scrolled up', () => {
    const blocks = makeBlocks(120);
    const measured = new Map<string, number>();
    for (const b of blocks) {
      recordMeasuredHeight(measured, b.id, 100);
    }
    const win = computeVirtualWindow(blocks, measured, {
      scrollTop: 5000,
      viewportHeight: 600,
      stickToBottom: false,
      overscanPx: 300,
      gapPx: 10,
    });
    expect(win.virtualized).toBe(true);
    expect(win.startIndex).toBeGreaterThan(30);
    expect(win.endIndex).toBeLessThan(70);
    expect(win.topSpacerPx).toBeGreaterThan(0);
    expect(win.bottomSpacerPx).toBeGreaterThan(0);
  });

  it('bounds measured height map size and estimates block heights sensibly', () => {
    const map = new Map<string, number>();
    expect(recordMeasuredHeight(map, 'a', 80, 2)).toBe(true);
    expect(recordMeasuredHeight(map, 'a', 80, 2)).toBe(false);
    expect(recordMeasuredHeight(map, 'b', 90, 2)).toBe(true);
    expect(recordMeasuredHeight(map, 'c', 110, 2)).toBe(true);
    expect(map.size).toBe(2);
    expect(map.has('a')).toBe(false);
    expect(estimateBlockHeight({ id: 'ch', kind: 'changes', fileCount: 3 })).toBe(86 + 156);
  });
});

describe('StreamBatcher', () => {
  it('coalesces rapid updates within the batch window and supports immediate flush and cancel', () => {
    vi.useFakeTimers();
    try {
      const seen: number[] = [];
      const batcher = new StreamBatcher<number>((val) => seen.push(val), 75);

      batcher.schedule(1);
      batcher.schedule(2);
      batcher.schedule(3);
      expect(seen).toEqual([]);
      expect(batcher.isPending()).toBe(true);

      vi.advanceTimersByTime(74);
      expect(seen).toEqual([]);

      vi.advanceTimersByTime(1);
      expect(seen).toEqual([3]);
      expect(batcher.isPending()).toBe(false);

      batcher.schedule(4);
      batcher.flushNow(5);
      expect(seen).toEqual([3, 5]);
      expect(batcher.isPending()).toBe(false);

      batcher.schedule(6);
      batcher.cancel();
      vi.advanceTimersByTime(200);
      expect(seen).toEqual([3, 5]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('MarkdownHtmlCache', () => {
  it('isolates live streaming deltas so completed messages are never evicted', () => {
    const cache = new MarkdownHtmlCache(3, 50_000);
    cache.render('Completed A', '/w', false);
    cache.render('Completed B', '/w', false);
    cache.render('Completed C', '/w', false);
    expect(cache.size).toBe(3);

    // 50 streaming deltas must use the dedicated streaming slot, not evict A/B/C.
    let partial = 'Streaming';
    for (let i = 0; i < 50; i += 1) {
      partial += ` tok${i}`;
      const html = cache.render(partial, '/w', true);
      expect(html).toContain('Streaming');
    }
    expect(cache.size).toBe(3);

    // Promoting final text moves it into the LRU cache (evicting oldest Completed A).
    const finalHtml = cache.render(partial, '/w', false);
    expect(finalHtml).toContain('tok49');
    expect(cache.size).toBe(3);
  });

  it('enforces the total character budget cleanly', () => {
    const cache = new MarkdownHtmlCache(50, 200);
    cache.render('A'.repeat(60), null, false);
    cache.render('B'.repeat(60), null, false);
    cache.render('C'.repeat(60), null, false);
    expect(cache.totalCachedChars).toBeLessThanOrEqual(200);
    expect(cache.size).toBeLessThanOrEqual(3);
  });
});
