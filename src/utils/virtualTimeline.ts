export const DEFAULT_OVERSCAN_PX = 640;
export const DEFAULT_ITEM_GAP_PX = 14;
export const VIRTUALIZE_MIN_ITEMS = 24;
export const MAX_MEASURED_HEIGHTS = 1000;

export interface VirtualBlockEstimateInput {
  id: string;
  kind: 'tools' | 'changes' | 'item';
  itemKind?: 'user' | 'assistant' | 'thought' | 'tool' | 'notice';
  textLength?: number;
  fileCount?: number;
  phaseCount?: number;
}

export interface VirtualWindowParams {
  scrollTop: number;
  viewportHeight: number;
  stickToBottom: boolean;
  overscanPx?: number;
  gapPx?: number;
  minItemsToVirtualize?: number;
}

export interface VirtualWindowResult {
  startIndex: number;
  endIndex: number;
  topSpacerPx: number;
  bottomSpacerPx: number;
  totalHeight: number;
  virtualized: boolean;
}

/**
 * Estimates a block's unmeasured height in pixels so offscreen spacers stay close
 * to real scroll height before ResizeObserver records exact measurements.
 */
export function estimateBlockHeight(input: VirtualBlockEstimateInput): number {
  if (input.kind === 'tools') {
    const phases = input.phaseCount ?? 0;
    return phases > 0 ? 112 + Math.min(8, phases) * 44 : 84;
  }
  if (input.kind === 'changes') {
    const files = Math.max(1, input.fileCount ?? 1);
    return 86 + files * 52;
  }
  switch (input.itemKind) {
    case 'notice':
      return 34;
    case 'thought':
      return 42;
    case 'user': {
      const len = input.textLength ?? 0;
      return Math.min(360, 46 + Math.ceil(len / 72) * 22);
    }
    case 'assistant': {
      const len = input.textLength ?? 0;
      return Math.min(1200, Math.max(56, 32 + Math.ceil(len / 80) * 24));
    }
    default:
      return 64;
  }
}

/**
 * Records a measured block height while bounding the map size to prevent
 * unbounded memory growth across very long or switched sessions.
 */
export function recordMeasuredHeight(
  map: Map<string, number>,
  id: string,
  height: number,
  maxEntries = MAX_MEASURED_HEIGHTS,
): boolean {
  if (!Number.isFinite(height) || height <= 0) return false;
  const rounded = Math.round(height);
  const prev = map.get(id);
  if (prev === rounded) return false;
  if (prev !== undefined) {
    map.delete(id);
  } else if (map.size >= maxEntries) {
    const oldest = map.keys().next().value;
    if (oldest !== undefined) map.delete(oldest);
  }
  map.set(id, rounded);
  return true;
}

/**
 * Computes the visible `[startIndex, endIndex)` slice and top/bottom spacer heights
 * for a variable-height chat timeline.
 */
export function computeVirtualWindow(
  items: readonly VirtualBlockEstimateInput[],
  measuredHeights: ReadonlyMap<string, number>,
  params: VirtualWindowParams,
): VirtualWindowResult {
  const count = items.length;
  const minItems = params.minItemsToVirtualize ?? VIRTUALIZE_MIN_ITEMS;
  const gapPx = params.gapPx ?? DEFAULT_ITEM_GAP_PX;
  const overscanPx = params.overscanPx ?? DEFAULT_OVERSCAN_PX;
  const viewportHeight = Math.max(200, params.viewportHeight || 600);

  if (count === 0) {
    return {
      startIndex: 0,
      endIndex: 0,
      topSpacerPx: 0,
      bottomSpacerPx: 0,
      totalHeight: 0,
      virtualized: false,
    };
  }

  // Build cumulative offset array: offsets[i] = top of item i, offsets[count] = total height.
  const offsets = new Float64Array(count + 1);
  for (let i = 0; i < count; i += 1) {
    const item = items[i];
    const h = measuredHeights.get(item.id) ?? estimateBlockHeight(item);
    offsets[i + 1] = offsets[i] + h + (i < count - 1 ? gapPx : 0);
  }
  const totalHeight = offsets[count];

  if (count < minItems) {
    return {
      startIndex: 0,
      endIndex: count,
      topSpacerPx: 0,
      bottomSpacerPx: 0,
      totalHeight,
      virtualized: false,
    };
  }

  // When pinned to the bottom (streaming / normal chat), always mount the tail cleanly
  // with zero bottom spacer so streaming growth never jitters scroll anchoring.
  if (params.stickToBottom) {
    const minTop = Math.max(0, totalHeight - viewportHeight - overscanPx);
    let startIndex = lowerBound(offsets, count, minTop);
    if (startIndex > 0) startIndex -= 1;
    const topSpacerPx = startIndex > 0 ? Math.max(0, offsets[startIndex] - gapPx) : 0;
    return {
      startIndex,
      endIndex: count,
      topSpacerPx,
      bottomSpacerPx: 0,
      totalHeight,
      virtualized: true,
    };
  }

  const scrollTop = Math.max(0, params.scrollTop);
  const minY = Math.max(0, scrollTop - overscanPx);
  const maxY = scrollTop + viewportHeight + overscanPx;

  let startIndex = lowerBound(offsets, count, minY);
  if (startIndex > 0 && offsets[startIndex] > minY) {
    startIndex -= 1;
  }
  let endIndex = lowerBound(offsets, count, maxY) + 1;
  if (endIndex > count) endIndex = count;
  if (endIndex <= startIndex) endIndex = Math.min(count, startIndex + 1);

  const topSpacerPx = startIndex > 0 ? Math.max(0, offsets[startIndex] - gapPx) : 0;
  const bottomSpacerPx =
    endIndex < count ? Math.max(0, totalHeight - offsets[endIndex]) : 0;

  return {
    startIndex,
    endIndex,
    topSpacerPx,
    bottomSpacerPx,
    totalHeight,
    virtualized: true,
  };
}

/** First index `i` in `[0, len]` with `arr[i] >= target`. */
function lowerBound(arr: Float64Array, len: number, target: number): number {
  let lo = 0;
  let hi = len;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (arr[mid] < target) {
      lo = mid + 1;
    } else {
      hi = mid;
    }
  }
  return lo;
}
