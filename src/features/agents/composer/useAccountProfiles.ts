import { computed, type Ref } from 'vue';
import type { AgentProviderId } from '../../../ipc/types';
import { useAgentsStore } from '../../../stores/agents';
import { requestConfirm } from '../../../utils/confirm';

/** Subscription accounts of the picked provider, and the open chat they apply to. */
export function useAccountProfiles(provider: Ref<AgentProviderId | null>) {
  const agents = useAgentsStore();

  const profiles = computed(() => {
    const p = provider.value;
    if (!p) return [];
    return (
      agents.profilesByProvider[p] ?? [
        { id: 'default', provider: p, label: 'Default', configDir: null, isDefault: true },
      ]
    );
  });

  /** The open chat the account applies to (a chat of the picked provider). */
  const chatId = computed(() => {
    const p = provider.value;
    const sid = agents.activeSessionId;
    if (!p || !sid) return null;
    return agents.sessions.some((s) => s.id === sid && s.provider === p) ? sid : null;
  });

  const currentId = computed(() => {
    const p = provider.value;
    if (!p) return 'default';
    return chatId.value ? agents.sessionProfileId(chatId.value) : agents.getActiveProfileId(p);
  });

  /** Moving an open chat between accounts is supported for Claude Code only. */
  const canMoveChat = computed(() => chatId.value !== null && provider.value === 'claude-terminal');

  /** The account a pick changes: the open chat's (Claude) or the one new chats use. */
  const targetId = computed(() => {
    const p = provider.value;
    if (!p) return 'default';
    return canMoveChat.value ? currentId.value : agents.getActiveProfileId(p);
  });

  /** The account new chats of this provider start on. */
  const newChatId = computed(() => (provider.value ? agents.getActiveProfileId(provider.value) : 'default'));

  const currentLabel = computed(
    () => profiles.value.find((p) => p.id === currentId.value)?.label ?? 'Default',
  );

  const hint = computed(() =>
    canMoveChat.value
      ? 'Picking another account continues this chat on it, history included. New chats use it too.'
      : chatId.value
        ? 'Applies to new chats. This chat keeps its account.'
        : 'New chats use this account.',
  );

  function load(): void {
    if (provider.value) void agents.loadProfiles(provider.value);
  }

  async function choose(profileId: string): Promise<void> {
    const p = provider.value;
    if (!p) return;
    if (canMoveChat.value && chatId.value) await agents.continueOnProfile(chatId.value, profileId);
    else await agents.selectProfile(p, profileId);
  }

  /** Creates an account; true when a terminal should open to sign in. */
  async function add(label: string): Promise<boolean> {
    const p = provider.value;
    if (!p || !label.trim()) return false;
    return Boolean(await agents.createProfile(p, label.trim(), true));
  }

  /** True when a terminal should open to sign in. */
  function signIn(profileId: string, label: string): boolean {
    const p = provider.value;
    return Boolean(p && agents.signInProfile(p, profileId, label));
  }

  async function remove(profileId: string, label: string): Promise<void> {
    const p = provider.value;
    if (!p) return;
    const ok = await requestConfirm({
      title: 'Remove Subscription Account',
      message: `Remove account profile "${label}" and its isolated CLI config directory?`,
      confirmLabel: 'Remove',
      danger: true,
    });
    if (ok) await agents.deleteProfile(p, profileId);
  }

  return {
    profiles,
    chatId,
    currentId,
    currentLabel,
    canMoveChat,
    targetId,
    newChatId,
    hint,
    load,
    choose,
    add,
    signIn,
    remove,
  };
}
