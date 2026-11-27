/**
 * Codex model picker data from the backend's `codex/models` event
 * ({ models: [{ id, displayName, description, isDefault, defaultReasoningEffort, efforts }] }).
 * The last list is cached so the picker is filled before a session starts.
 */

export const CODEX_MODELS_METHOD = 'codex/models';
const CACHE_KEY = 'nostd.codexModels';

export interface CodexModel {
  id: string;
  displayName: string;
  description: string;
  isDefault: boolean;
  defaultEffort: string | null;
  efforts: string[];
}

interface EventLike {
  method: string;
  payload: unknown;
}

function parse(list: unknown): CodexModel[] {
  if (!Array.isArray(list)) return [];
  const out: CodexModel[] = [];
  for (const raw of list) {
    if (!raw || typeof raw !== 'object') continue;
    const m = raw as Record<string, unknown>;
    if (typeof m.id !== 'string' || !m.id) continue;
    out.push({
      id: m.id,
      displayName: typeof m.displayName === 'string' && m.displayName ? m.displayName : m.id,
      description: typeof m.description === 'string' ? m.description : '',
      isDefault: m.isDefault === true,
      defaultEffort: typeof m.defaultReasoningEffort === 'string' ? m.defaultReasoningEffort : null,
      efforts: Array.isArray(m.efforts) ? m.efforts.filter((e): e is string => typeof e === 'string') : [],
    });
  }
  return out;
}

/** Latest model list in the events, or null when the session has not reported one. */
export function codexModelsFromEvents(events: EventLike[]): CodexModel[] | null {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const ev = events[i];
    if (ev.method !== CODEX_MODELS_METHOD) continue;
    const models = parse((ev.payload as Record<string, unknown> | null)?.models);
    if (models.length > 0) return models;
  }
  return null;
}

export function saveCodexModels(models: CodexModel[]): void {
  try {
    // Stored in the event's shape so loading reuses the same parser.
    const raw = models.map((m) => ({
      id: m.id,
      displayName: m.displayName,
      description: m.description,
      isDefault: m.isDefault,
      defaultReasoningEffort: m.defaultEffort,
      efforts: m.efforts,
    }));
    localStorage.setItem(CACHE_KEY, JSON.stringify(raw));
  } catch {
    // Storage unavailable: the picker fills in once a session reports models.
  }
}

export function loadCodexModels(): CodexModel[] {
  try {
    return parse(JSON.parse(localStorage.getItem(CACHE_KEY) ?? '[]'));
  } catch {
    return [];
  }
}

/** Effort choices for the picked model ('default' = the model's own default). */
export function codexEffortsFor(models: CodexModel[], modelId: string): string[] {
  const model =
    modelId === 'default' ? models.find((m) => m.isDefault) : models.find((m) => m.id === modelId);
  return model?.efforts ?? [];
}
