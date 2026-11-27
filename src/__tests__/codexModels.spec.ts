import { afterEach, describe, expect, it } from 'vitest';
import {
  codexEffortsFor,
  codexModelsFromEvents,
  loadCodexModels,
  saveCodexModels,
} from '../utils/codexModels';

const event = (models: unknown) => ({ method: 'codex/models', payload: { models } });

describe('codex models', () => {
  afterEach(() => localStorage.clear());

  it('reads the latest model list from events', () => {
    const models = codexModelsFromEvents([
      event([{ id: 'old', displayName: 'Old', isDefault: true, efforts: [] }]),
      { method: 'session/update', payload: {} },
      event([
        { id: 'gpt-fast', displayName: 'GPT Fast', isDefault: true, defaultReasoningEffort: 'medium', efforts: ['low', 'medium'] },
        { id: 'gpt-deep', displayName: 'GPT Deep', isDefault: false, efforts: ['high'] },
      ]),
    ]);
    expect(models?.map((m) => m.id)).toEqual(['gpt-fast', 'gpt-deep']);
    expect(models?.[0]?.defaultEffort).toBe('medium');
    expect(codexModelsFromEvents([])).toBeNull();
  });

  it('gives effort options for the picked or default model', () => {
    const models = codexModelsFromEvents([
      event([
        { id: 'a', isDefault: true, efforts: ['low', 'high'] },
        { id: 'b', isDefault: false, efforts: ['high'] },
      ]),
    ])!;
    expect(codexEffortsFor(models, 'default')).toEqual(['low', 'high']);
    expect(codexEffortsFor(models, 'b')).toEqual(['high']);
    expect(codexEffortsFor(models, 'missing')).toEqual([]);
  });

  it('caches the list across restarts without losing the default effort', () => {
    const models = codexModelsFromEvents([
      event([{ id: 'a', displayName: 'A', isDefault: true, defaultReasoningEffort: 'low', efforts: ['low'] }]),
    ])!;
    saveCodexModels(models);
    expect(loadCodexModels()).toEqual(models);
  });
});
