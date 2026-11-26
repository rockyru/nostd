import { ref } from 'vue';

export interface ConfirmRequest {
  title: string;
  message: string;
  confirmLabel?: string;
  danger?: boolean;
}

interface PendingConfirm extends ConfirmRequest {
  resolve: (ok: boolean) => void;
}

export const activeConfirm = ref<PendingConfirm | null>(null);

/**
 * Opens an in-app confirmation modal and resolves with the user's decision.
 */
export function requestConfirm(req: ConfirmRequest): Promise<boolean> {
  return new Promise((resolve) => {
    if (activeConfirm.value) {
      activeConfirm.value.resolve(false);
    }
    activeConfirm.value = { ...req, resolve };
  });
}

export function resolveConfirm(accepted: boolean): void {
  const current = activeConfirm.value;
  activeConfirm.value = null;
  current?.resolve(accepted);
}
