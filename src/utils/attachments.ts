import type { PromptAttachment, PromptAttachmentMime } from '../ipc/types';

/**
 * Classifies and reads files the user attaches to an agent prompt.
 *
 * - Images (PNG/JPEG/GIF/WebP) and PDFs become binary attachments sent as
 *   native content blocks.
 * - DOCX files have their text extracted locally and are inlined as text.
 * - Anything else is read as UTF-8 text (code, Markdown, CSV, JSON, ...) and
 *   rejected if it contains NUL bytes (binary).
 */

export type ChatAttachment =
  | { id: string; kind: 'text'; name: string; content: string }
  | { id: string; kind: 'binary'; name: string; file: PromptAttachment };

export const MAX_TEXT_ATTACHMENT_BYTES = 512 * 1024;
export const MAX_IMAGE_ATTACHMENT_BYTES = 5 * 1024 * 1024;
export const MAX_PDF_ATTACHMENT_BYTES = 10 * 1024 * 1024;
export const MAX_DOCX_ATTACHMENT_BYTES = 10 * 1024 * 1024;
export const MAX_BINARY_ATTACHMENTS = 10;

const EXT_MIME: Record<string, PromptAttachmentMime> = {
  png: 'image/png',
  jpg: 'image/jpeg',
  jpeg: 'image/jpeg',
  gif: 'image/gif',
  webp: 'image/webp',
  pdf: 'application/pdf',
};

const DOCX_MIME = 'application/vnd.openxmlformats-officedocument.wordprocessingml.document';

/** Office formats we can't read client-side; give a helpful hint instead of garbage. */
const UNSUPPORTED_OFFICE_EXT = new Set(['doc', 'xls', 'xlsx', 'ppt', 'pptx', 'pages', 'numbers', 'key', 'rtf']);

function extOf(name: string): string {
  const dot = name.lastIndexOf('.');
  return dot === -1 ? '' : name.slice(dot + 1).toLowerCase();
}

function binaryMimeFor(file: File): PromptAttachmentMime | null {
  const fromExt = EXT_MIME[extOf(file.name)];
  if (fromExt) return fromExt;
  return (Object.values(EXT_MIME) as string[]).includes(file.type)
    ? (file.type as PromptAttachmentMime)
    : null;
}

function isDocx(file: File): boolean {
  return extOf(file.name) === 'docx' || file.type === DOCX_MIME;
}

export function attachmentSrc(att: PromptAttachment): string {
  return `data:${att.mimeType};base64,${att.data}`;
}

export function isImageAttachment(att: PromptAttachment): boolean {
  return att.mimeType.startsWith('image/');
}

function readAsBase64(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const url = String(reader.result ?? '');
      const comma = url.indexOf(',');
      resolve(comma === -1 ? '' : url.slice(comma + 1));
    };
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

async function inflateRaw(data: Uint8Array<ArrayBuffer>): Promise<Uint8Array> {
  const stream = new Blob([data]).stream().pipeThrough(new DecompressionStream('deflate-raw'));
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/** Reads a single entry out of a ZIP archive (stored or deflated). */
async function readZipEntry(buf: Uint8Array<ArrayBuffer>, entryName: string): Promise<Uint8Array | null> {
  const view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  // Locate End Of Central Directory (signature 0x06054b50) scanning backwards.
  let eocd = -1;
  for (let i = buf.length - 22; i >= Math.max(0, buf.length - 22 - 0xffff); i -= 1) {
    if (view.getUint32(i, true) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd === -1) return null;
  const entries = view.getUint16(eocd + 10, true);
  let ptr = view.getUint32(eocd + 16, true);
  const decoder = new TextDecoder();
  for (let n = 0; n < entries; n += 1) {
    if (ptr + 46 > buf.length || view.getUint32(ptr, true) !== 0x02014b50) return null;
    const method = view.getUint16(ptr + 10, true);
    const compSize = view.getUint32(ptr + 20, true);
    const nameLen = view.getUint16(ptr + 28, true);
    const extraLen = view.getUint16(ptr + 30, true);
    const commentLen = view.getUint16(ptr + 32, true);
    const localOffset = view.getUint32(ptr + 42, true);
    const name = decoder.decode(buf.subarray(ptr + 46, ptr + 46 + nameLen));
    if (name === entryName) {
      if (view.getUint32(localOffset, true) !== 0x04034b50) return null;
      const lNameLen = view.getUint16(localOffset + 26, true);
      const lExtraLen = view.getUint16(localOffset + 28, true);
      const start = localOffset + 30 + lNameLen + lExtraLen;
      const raw = buf.subarray(start, start + compSize);
      if (method === 0) return raw;
      if (method === 8) return inflateRaw(raw);
      return null;
    }
    ptr += 46 + nameLen + extraLen + commentLen;
  }
  return null;
}

function decodeXmlEntities(s: string): string {
  return s.replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (m, ent: string) => {
    const e = ent.toLowerCase();
    if (e === 'amp') return '&';
    if (e === 'lt') return '<';
    if (e === 'gt') return '>';
    if (e === 'quot') return '"';
    if (e === 'apos') return "'";
    const code = e.startsWith('#x') ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10);
    return Number.isFinite(code) ? String.fromCodePoint(code) : m;
  });
}

/** Converts WordprocessingML (`word/document.xml`) into plain text paragraphs. */
export function wordXmlToText(xml: string): string {
  let out = '';
  const re = /<w:t(?:\s[^>]*)?>([^<]*)<\/w:t>|<w:tab\s*\/>|<w:br\s*\/>|<\/w:p>/g;
  for (let m = re.exec(xml); m; m = re.exec(xml)) {
    if (m[1] !== undefined) out += decodeXmlEntities(m[1]);
    else if (m[0].startsWith('<w:tab')) out += '\t';
    else out += '\n';
  }
  return out.replace(/\n{3,}/g, '\n\n').trim();
}

export async function extractDocxText(file: Blob): Promise<string> {
  const buf = new Uint8Array(await file.arrayBuffer());
  const xml = await readZipEntry(buf, 'word/document.xml');
  if (!xml) throw new Error('not a valid .docx');
  return wordXmlToText(new TextDecoder().decode(xml));
}

export type ReadAttachmentResult =
  | { ok: true; attachment: ChatAttachment }
  | { ok: false; reason: string };

export async function readAttachmentFile(
  file: File,
  binaryCount: number,
): Promise<ReadAttachmentResult> {
  const id = `${file.name}-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  const ext = extOf(file.name);

  const mime = binaryMimeFor(file);
  if (mime) {
    if (binaryCount >= MAX_BINARY_ATTACHMENTS) {
      return { ok: false, reason: `max ${MAX_BINARY_ATTACHMENTS} images/PDFs` };
    }
    const limit = mime === 'application/pdf' ? MAX_PDF_ATTACHMENT_BYTES : MAX_IMAGE_ATTACHMENT_BYTES;
    if (file.size > limit) return { ok: false, reason: `over ${limit / (1024 * 1024)} MB` };
    const data = await readAsBase64(file);
    return {
      ok: true,
      attachment: { id, kind: 'binary', name: file.name, file: { name: file.name, mimeType: mime, data } },
    };
  }

  if (isDocx(file)) {
    if (file.size > MAX_DOCX_ATTACHMENT_BYTES) return { ok: false, reason: 'over 10 MB' };
    const text = await extractDocxText(file);
    if (!text) return { ok: false, reason: 'no readable text in document' };
    if (text.length > MAX_TEXT_ATTACHMENT_BYTES) {
      return { ok: false, reason: 'document text over 512 KB' };
    }
    return { ok: true, attachment: { id, kind: 'text', name: file.name, content: text } };
  }

  if (UNSUPPORTED_OFFICE_EXT.has(ext)) {
    return { ok: false, reason: `.${ext} not supported; save as .docx, PDF, or CSV` };
  }

  if (file.size > MAX_TEXT_ATTACHMENT_BYTES) return { ok: false, reason: 'over 512 KB' };
  const content = await file.text();
  // NUL bytes mean binary content; it would render as garbage and can't be sent.
  if (content.includes('\0')) {
    return { ok: false, reason: 'binary file; attach text, CSV, JSON, DOCX, PDF, or images' };
  }
  return { ok: true, attachment: { id, kind: 'text', name: file.name, content } };
}
