import { describe, expect, it, vi } from 'vitest';
import { pastedFiles, useChatAttachments } from '../features/agents/useChatAttachments';

/** Minimal stand-in for a paste event's clipboard data. */
function clipboard(files: File[], text: Record<string, string> = {}): DataTransfer {
  const types = [...Object.keys(text), ...(files.length > 0 ? ['Files'] : [])];
  return {
    files: files as unknown as FileList,
    items: [] as unknown as DataTransferItemList,
    types,
    getData: (type: string) => text[type] ?? '',
  } as unknown as DataTransfer;
}

function pasteEvent(data: DataTransfer): ClipboardEvent {
  return { clipboardData: data, preventDefault: vi.fn() } as unknown as ClipboardEvent;
}

const png = () => new File([new Uint8Array([137, 80, 78, 71])], 'image.png', { type: 'image/png' });

describe('attachments of a composer shared by several chats', () => {
  it('keeps files and the skipped notice with the chat they were added to', async () => {
    let chat: string | null = 'a';
    const { attachments, notice, addFiles, clear } = useChatAttachments(() => chat);
    const pending = addFiles([png(), new File(['x'], 'old.xls')]);
    chat = 'b'; // switched chats while the files were still being read
    await pending;
    expect(attachments.value).toHaveLength(0);
    expect(notice.value).toBeNull();
    clear();
    chat = 'a';
    expect(attachments.value).toHaveLength(1);
    expect(notice.value).toContain('old.xls');
    clear();
    expect(attachments.value).toHaveLength(0);
    expect(notice.value).toBeNull();
  });
});

describe('pasting into the prompt box', () => {
  it('names a pasted screenshot so several pastes stay distinct', () => {
    const at = new Date(2026, 10, 28, 9, 5, 7);
    const [file] = pastedFiles(clipboard([png()]), at);
    expect(file.name).toBe('pasted-image-090507.png');
    expect(file.type).toBe('image/png');

    const named = new File(['x'], 'diagram.png', { type: 'image/png' });
    expect(pastedFiles(clipboard([named]), at)[0].name).toBe('diagram.png');

    const two = pastedFiles(clipboard([png(), png()]), at).map((f) => f.name);
    expect(two).toEqual(['pasted-image-090507-1.png', 'pasted-image-090507-2.png']);
  });

  it('attaches a pasted image instead of inserting text', async () => {
    const { attachments, onPaste } = useChatAttachments();
    const ev = pasteEvent(clipboard([png()]));
    await onPaste(ev);
    expect(ev.preventDefault).toHaveBeenCalled();
    expect(attachments.value).toHaveLength(1);
    expect(attachments.value[0].kind).toBe('binary');
    expect(attachments.value[0].name).toMatch(/^pasted-image-\d{6}\.png$/);
  });

  it('leaves plain text pastes alone', async () => {
    const { attachments, onPaste } = useChatAttachments();
    const ev = pasteEvent(clipboard([], { 'text/plain': 'hello' }));
    await onPaste(ev);
    expect(ev.preventDefault).not.toHaveBeenCalled();
    expect(attachments.value).toHaveLength(0);
  });

  it('pastes rich text as text even when it carries an image preview', async () => {
    const { attachments, onPaste } = useChatAttachments();
    const data = clipboard([png()], { 'text/plain': 'Q3 numbers', 'text/html': '<table>…</table>' });
    // Office apps put the preview on the clipboard without a "Files" entry.
    (data as unknown as { types: string[] }).types = ['text/plain', 'text/html', 'image/png'];
    const ev = pasteEvent(data);
    await onPaste(ev);
    expect(ev.preventDefault).not.toHaveBeenCalled();
    expect(attachments.value).toHaveLength(0);
  });
});
