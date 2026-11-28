import { nextTick, onBeforeUnmount, onMounted, ref, watch, type Ref } from 'vue';

/** Every mounted composer popover's open state. */
const registry = new Set<Ref<boolean>>();

/**
 * Open state and keyboard handling for a composer popover rooted at `root`
 * (a wrapper holding the trigger button and its `.cmp-menu`).
 *
 * - Clicking outside closes it; opening one closes the others.
 * - Bind `onKeydown` on the wrapper: Escape closes and returns focus to the
 *   trigger; arrow keys, Home and End move between `.cmp-menu-item`s.
 * - With `focusItem`, opening focuses the selected item (or the first).
 */
export function usePopover(root: Ref<HTMLElement | null>, opts: { focusItem?: boolean } = {}) {
  const open = ref(false);
  const focusItem = opts.focusItem ?? true;

  function close(): void {
    open.value = false;
  }

  function toggle(): void {
    const next = !open.value;
    if (next) closeAllPopovers();
    open.value = next;
  }

  function trigger(): HTMLElement | null {
    return root.value?.querySelector<HTMLElement>(':scope > button') ?? null;
  }

  function items(): HTMLElement[] {
    return Array.from(root.value?.querySelectorAll<HTMLElement>('.cmp-menu .cmp-menu-item') ?? []);
  }

  watch(open, (isOpen) => {
    if (!isOpen || !focusItem) return;
    void nextTick(() => {
      const list = items();
      (list.find((el) => el.classList.contains('active')) ?? list[0])?.focus();
    });
  });

  function onKeydown(ev: KeyboardEvent): void {
    if (!open.value) return;
    if (ev.key === 'Escape') {
      ev.preventDefault();
      ev.stopPropagation();
      close();
      trigger()?.focus();
      return;
    }
    const list = items();
    if (list.length === 0) return;
    const idx = list.indexOf(document.activeElement as HTMLElement);
    let next = -1;
    if (ev.key === 'ArrowDown') next = idx < 0 ? 0 : (idx + 1) % list.length;
    else if (ev.key === 'ArrowUp') next = idx < 0 ? list.length - 1 : (idx - 1 + list.length) % list.length;
    else if (ev.key === 'Home') next = 0;
    else if (ev.key === 'End') next = list.length - 1;
    if (next >= 0) {
      ev.preventDefault();
      list[next].focus();
    }
  }

  function onOutside(ev: MouseEvent): void {
    if (!open.value) return;
    if (root.value && !root.value.contains(ev.target as Node)) close();
  }

  onMounted(() => {
    registry.add(open);
    window.addEventListener('mousedown', onOutside);
  });
  onBeforeUnmount(() => {
    registry.delete(open);
    window.removeEventListener('mousedown', onOutside);
  });

  return { open, toggle, close, onKeydown };
}

/** Closes every open composer popover. True when one was open. */
export function closeAllPopovers(): boolean {
  let closed = false;
  registry.forEach((open) => {
    if (open.value) {
      open.value = false;
      closed = true;
    }
  });
  return closed;
}
