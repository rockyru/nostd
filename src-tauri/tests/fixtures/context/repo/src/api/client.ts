// HTTP client with retries (synthetic evaluation fixture).

export interface RetryOptions {
  attempts: number;
  baseDelayMs: number;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/** Retries failed requests with exponential backoff and jitter. */
export async function fetchWithRetry(
  url: string,
  init: RequestInit,
  opts: RetryOptions = { attempts: 4, baseDelayMs: 250 },
): Promise<Response> {
  let lastError: unknown;
  for (let attempt = 0; attempt < opts.attempts; attempt += 1) {
    try {
      const res = await fetch(url, init);
      if (res.status < 500) return res;
      lastError = new Error(`server error ${res.status}`);
    } catch (err) {
      lastError = err;
    }
    const backoff = opts.baseDelayMs * 2 ** attempt;
    await sleep(backoff + Math.random() * backoff * 0.2);
  }
  throw lastError;
}
