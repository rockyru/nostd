import { computed, ref } from 'vue';
import type { PromptAttachment } from '../../ipc/types';
import { readAttachmentFile, type ChatAttachment } from '../../utils/attachments';

/** Files on the clipboard, with generic screenshot names made unique. */
export function pastedFiles(data: DataTransfer, now: Date = new Date()): File[] {
  let files = Array.from(data.files ?? []);
  if (files.length === 0) {
    files = Array.from(data.items ?? [])
      .filter((item) => item.kind === 'file')
      .map((item) => item.getAsFile())
      .filter((f): f is File => f !== null);
  }
  const stamp = [now.getHours(), now.getMinutes(), now.getSeconds()]
    .map((n) => String(n).padStart(2, '0'))
    .join('');
  return files.map((file, i) => {
    const generic = !file.name || /^image\.(png|jpe?g|gif|webp|tiff?)$/i.test(file.name);
    if (!generic) return file;
    const ext = (file.type.split('/')[1] || 'png').replace('jpeg', 'jpg');
    const suffix = files.length > 1 ? `-${i + 1}` : '';
    return new File([file], `pasted-image-${stamp}${suffix}.${ext}`, {
      type: file.type || 'image/png',
      lastModified: file.lastModified,
    });
  });
}

/**
 * Shared attachment state + drag-and-drop handlers for agent prompt inputs
 * (centered chat composer and the sidebar prompt box).
 *
 * `scope` names the chat the input currently belongs to (its session id).
 * Attachments and the skipped-files notice are kept per scope, so one
 * composer shared by several chats never shows or sends another chat's files.
 */
export function useChatAttachments(scope: () => string | null | undefined = () => null) {
  interface Bucket {
    attachments: ChatAttachment[];
    notice: string | null;
  }
  const buckets = ref<Record<string, Bucket>>({});
  const scopeKey = (): string => scope() ?? '';
  const bucketOf = (key: string): Bucket => buckets.value[key] ?? { attachments: [], notice: null };
  function patch(key: string, change: Partial<Bucket>): void {
    const next = { ...bucketOf(key), ...change };
    const rest = { ...buckets.value };
    if (next.attachments.length === 0 && next.notice === null) delete rest[key];
    else rest[key] = next;
    buckets.value = rest;
  }
  const attachments = computed<ChatAttachment[]>({
    get: () => bucketOf(scopeKey()).attachments,
    set: (v) => patch(scopeKey(), { attachments: v }),
  });
  const notice = computed<string | null>({
    get: () => bucketOf(scopeKey()).notice,
    set: (v) => patch(scopeKey(), { notice: v }),
  });
  const dragDepth = ref(0);

  async function addFiles(files: File[]): Promise<void> {
    // Reading is async: results go to the chat the files were dropped on,
    // even if another chat is open by the time they are read.
    const key = scopeKey();
    const skipped: string[] = [];
    patch(key, { notice: null });
    for (const file of files) {
      const binaryCount = bucketOf(key).attachments.filter((a) => a.kind === 'binary').length;
      try {
        const res = await readAttachmentFile(file, binaryCount);
        if (res.ok) {
          patch(key, { attachments: [...bucketOf(key).attachments, res.attachment] });
        } else {
          skipped.push(`${file.name} (${res.reason})`);
        }
      } catch {
        skipped.push(`${file.name} (unreadable)`);
      }
    }
    if (skipped.length > 0) {
      patch(key, { notice: `Skipped: ${skipped.join(', ')}` });
    }
  }

  async function onFilesSelected(event: Event): Promise<void> {
    const input = event.target as HTMLInputElement;
    const files = Array.from(input.files ?? []);
    input.value = '';
    await addFiles(files);
  }

  function dragHasFiles(ev: DragEvent): boolean {
    return Array.from(ev.dataTransfer?.types ?? []).includes('Files');
  }

  function onDragEnter(ev: DragEvent): void {
    if (!dragHasFiles(ev)) return;
    dragDepth.value += 1;
  }

  function onDragOver(ev: DragEvent): void {
    if (!dragHasFiles(ev) || !ev.dataTransfer) return;
    ev.dataTransfer.dropEffect = 'copy';
  }

  function onDragLeave(ev: DragEvent): void {
    if (!dragHasFiles(ev)) return;
    dragDepth.value = Math.max(0, dragDepth.value - 1);
  }

  async function onDrop(ev: DragEvent): Promise<void> {
    dragDepth.value = 0;
    const files = Array.from(ev.dataTransfer?.files ?? []);
    if (files.length > 0) await addFiles(files);
  }

  /**
   * Attaches images or files pasted into the prompt (screenshots, "Copy
   * image" in a browser, files copied in Finder). Rich text that carries an
   * image preview (Word, Notes, Excel) still pastes as text.
   */
  async function onPaste(ev: ClipboardEvent): Promise<void> {
    const data = ev.clipboardData;
    if (!data) return;
    const files = pastedFiles(data);
    if (files.length === 0) return;
    const types = Array.from(data.types ?? []);
    const isRichText =
      types.includes('text/html') &&
      types.includes('text/plain') &&
      data.getData('text/plain').trim().length > 0 &&
      !types.includes('Files');
    if (isRichText) return;
    ev.preventDefault();
    await addFiles(files);
  }

  function remove(id: string): void {
    attachments.value = attachments.value.filter((a) => a.id !== id);
  }

  function clear(): void {
    patch(scopeKey(), { attachments: [], notice: null });
  }

  /** Hands one chat's pending attachments and notice to another (a chat started from the new-chat view). */
  function moveTo(from: string, to: string): void {
    const src = buckets.value[from];
    if (!src || from === to) return;
    const dst = bucketOf(to);
    const rest = { ...buckets.value };
    delete rest[from];
    rest[to] = { attachments: [...dst.attachments, ...src.attachments], notice: dst.notice ?? src.notice };
    buckets.value = rest;
  }

  /** Inlines text attachments into the prompt and collects binary ones. */
  function buildPrompt(baseText: string): { text: string; binary: PromptAttachment[] } {
    const blocks = attachments.value.flatMap((att) =>
      att.kind === 'text'
        ? [`<attached_file name="${att.name}">\n${att.content}\n</attached_file>`]
        : [],
    );
    const binary = attachments.value.flatMap((att) => (att.kind === 'binary' ? [att.file] : []));
    const text = blocks.length > 0 ? `${blocks.join('\n\n')}\n\n${baseText}` : baseText;
    return { text, binary };
  }

  return {
    attachments,
    notice,
    dragDepth,
    addFiles,
    onFilesSelected,
    onDragEnter,
    onDragOver,
    onDragLeave,
    onDrop,
    onPaste,
    remove,
    clear,
    moveTo,
    buildPrompt,
  };
}
