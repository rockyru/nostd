export const DEFAULT_STREAM_BATCH_MS = 75;

/**
 * Coalesces rapid streaming updates into a single UI commit per batch window
 * (default 75ms), while supporting immediate flush on turn completion or reset.
 */
export class StreamBatcher<T> {
  private timer: ReturnType<typeof setTimeout> | null = null;
  private hasPending = false;
  private pendingValue: T | undefined;

  constructor(
    private readonly onFlush: (value: T) => void,
    private readonly windowMs: number = DEFAULT_STREAM_BATCH_MS,
  ) {}

  schedule(value: T): void {
    this.pendingValue = value;
    this.hasPending = true;
    if (this.timer !== null) return;
    this.timer = setTimeout(() => {
      this.timer = null;
      this.flushPending();
    }, this.windowMs);
  }

  flushNow(value?: T): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    if (arguments.length > 0) {
      this.hasPending = false;
      this.pendingValue = undefined;
      this.onFlush(value as T);
      return;
    }
    this.flushPending();
  }

  cancel(): void {
    if (this.timer !== null) {
      clearTimeout(this.timer);
      this.timer = null;
    }
    this.hasPending = false;
    this.pendingValue = undefined;
  }

  isPending(): boolean {
    return this.hasPending;
  }

  private flushPending(): void {
    if (!this.hasPending) return;
    const val = this.pendingValue as T;
    this.hasPending = false;
    this.pendingValue = undefined;
    this.onFlush(val);
  }
}
