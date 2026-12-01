import type { PromptAttachment, PromptAttachmentMime } from '../ipc/types';

/**
 * Classifies and reads files the user attaches to an agent prompt.
 *
 * - Images (PNG/JPEG/GIF/WebP) and PDFs become binary attachments sent as
 *   native content blocks.
 * - DOCX files have their text extracted locally and are inlined as text.
 * - XLSX workbooks are converted locally to one CSV block per sheet.
 * - Anything else is read as UTF-8 text (code, Markdown, CSV, JSON, ...) and
 *   rejected if it contains NUL bytes (binary).
 */

export type ChatAttachment =
  | { id: string; kind: 'text'; name: string; content: string }
  | { id: string; kind: 'binary'; name: string; file: PromptAttachment };

export const MAX_TEXT_ATTACHMENT_BYTES = 30 * 1024 * 1024;
export const MAX_IMAGE_ATTACHMENT_BYTES = 5 * 1024 * 1024;
export const MAX_PDF_ATTACHMENT_BYTES = 10 * 1024 * 1024;
export const MAX_DOCX_ATTACHMENT_BYTES = 30 * 1024 * 1024;
export const MAX_XLSX_ATTACHMENT_BYTES = 30 * 1024 * 1024;
/** Largest unpacked workbook part read into memory. */
const MAX_XLSX_PART_BYTES = 256 * 1024 * 1024;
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
const UNSUPPORTED_OFFICE_EXT = new Set(['doc', 'xls', 'xlsb', 'ppt', 'pptx', 'pages', 'numbers', 'key', 'rtf']);
const XLSX_MIME = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet';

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

function isXlsx(file: File): boolean {
  const ext = extOf(file.name);
  return ext === 'xlsx' || ext === 'xlsm' || file.type === XLSX_MIME;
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

/**
 * Reads a single entry out of a ZIP archive (stored or deflated). An entry
 * that declares more than `maxBytes` unpacked is refused.
 */
async function readZipEntry(
  buf: Uint8Array<ArrayBuffer>,
  entryName: string,
  maxBytes = Infinity,
): Promise<Uint8Array | null> {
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
      if (view.getUint32(ptr + 24, true) > maxBytes) throw new Error('workbook too large');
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

function xmlAttr(tag: string, name: string): string | null {
  const m = new RegExp(`(?:^|\\s)${name}="([^"]*)"`).exec(tag);
  return m ? decodeXmlEntities(m[1]) : null;
}

/** Text of every `<t>` in a SpreadsheetML string item, without phonetic runs. */
function sheetStringText(xml: string): string {
  let out = '';
  const re = /<t(?:\s[^>]*)?>([^<]*)<\/t>/g;
  const body = xml.replace(/<rPh\b[\s\S]*?<\/rPh>/g, '');
  for (let m = re.exec(body); m; m = re.exec(body)) out += decodeXmlEntities(m[1]);
  return out;
}

/** True for number formats that show a date or time (built-in ids or a format code). */
function isDateFormat(id: number, code: string | undefined): boolean {
  if ((id >= 14 && id <= 22) || (id >= 45 && id <= 47)) return true;
  if (!code) return false;
  return /[dmyhs]/i.test(code.replace(/"[^"]*"|\\.|\[[^\]]*\]/g, ''));
}

/** Excel serial day number as `YYYY-MM-DD`, with `HH:MM` when it has a time part. */
function serialToDate(serial: number, date1904: boolean): string {
  const ms = Math.round((serial - (date1904 ? -1462 : 0) - 25569) * 86400) * 1000;
  const iso = new Date(ms).toISOString();
  if (serial < 1) return iso.slice(11, 16);
  return Number.isInteger(serial) ? iso.slice(0, 10) : `${iso.slice(0, 10)} ${iso.slice(11, 16)}`;
}

function columnIndex(ref: string): number {
  let n = 0;
  for (const ch of ref) {
    const c = ch.charCodeAt(0);
    if (c < 65 || c > 90) break;
    n = n * 26 + (c - 64);
  }
  return n - 1;
}

function csvCell(v: string): string {
  return /[",\n\r]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v;
}

interface SheetContext {
  strings: string[];
  dateStyles: boolean[];
  date1904: boolean;
}

/** Converts one worksheet (`xl/worksheets/sheetN.xml`) to CSV; empty rows are dropped. */
export function sheetXmlToCsv(xml: string, ctx: SheetContext = { strings: [], dateStyles: [], date1904: false }): string {
  const data = /<sheetData\b[^>]*>([\s\S]*?)<\/sheetData>/.exec(xml)?.[1] ?? '';
  const lines: string[] = [];
  const rowRe = /<row\b[^>]*?(?:\/>|>([\s\S]*?)<\/row>)/g;
  for (let row = rowRe.exec(data); row; row = rowRe.exec(data)) {
    const cells: string[] = [];
    const cellRe = /<c\b([^>]*?)(?:\/>|>([\s\S]*?)<\/c>)/g;
    let next = 0;
    for (let c = cellRe.exec(row[1] ?? ''); c; c = cellRe.exec(row[1] ?? '')) {
      const ref = xmlAttr(c[1], 'r');
      const col = ref ? columnIndex(ref) : next;
      if (col < 0 || col > 16383) continue;
      next = col + 1;
      const body = c[2] ?? '';
      const type = xmlAttr(c[1], 't');
      const raw = /<v(?:\s[^>]*)?>([^<]*)<\/v>/.exec(body)?.[1];
      let value = '';
      if (type === 'inlineStr') value = sheetStringText(body);
      else if (raw === undefined) value = '';
      else if (type === 's') value = ctx.strings[Number(raw)] ?? '';
      else if (type === 'b') value = raw === '1' ? 'TRUE' : 'FALSE';
      else if (type === 'str' || type === 'e') value = decodeXmlEntities(raw);
      else {
        const n = Number(raw);
        const style = Number(xmlAttr(c[1], 's') ?? -1);
        value = ctx.dateStyles[style] && Number.isFinite(n) && n >= 0 && n < 2958466
          ? serialToDate(n, ctx.date1904)
          : raw;
      }
      if (value === '') continue;
      while (cells.length < col) cells.push('');
      cells[col] = value;
    }
    if (cells.length > 0) lines.push(cells.map(csvCell).join(','));
  }
  return lines.join('\n');
}

/** Converts an .xlsx workbook to text: one `## Sheet: <name>` CSV block per non-empty sheet. */
export async function extractXlsxText(file: Blob): Promise<string> {
  const buf = new Uint8Array(await file.arrayBuffer());
  const dec = new TextDecoder();
  const part = async (name: string): Promise<string | null> => {
    const bytes = await readZipEntry(buf, name, MAX_XLSX_PART_BYTES);
    return bytes ? dec.decode(bytes) : null;
  };
  const workbook = await part('xl/workbook.xml');
  if (!workbook) throw new Error('not a valid .xlsx');

  const targets = new Map<string, string>();
  for (const m of ((await part('xl/_rels/workbook.xml.rels')) ?? '').matchAll(/<Relationship\b[^>]*>/g)) {
    const id = xmlAttr(m[0], 'Id');
    const target = xmlAttr(m[0], 'Target');
    if (id && target) targets.set(id, target.startsWith('/') ? target.slice(1) : `xl/${target}`);
  }

  const shared = (await part('xl/sharedStrings.xml')) ?? '';
  const strings = Array.from(shared.matchAll(/<si\b[^>]*?(?:\/>|>([\s\S]*?)<\/si>)/g), (m) =>
    sheetStringText(m[1] ?? ''),
  );

  const styles = (await part('xl/styles.xml')) ?? '';
  const codes = new Map<number, string>();
  for (const m of styles.matchAll(/<numFmt\b[^>]*>/g)) {
    codes.set(Number(xmlAttr(m[0], 'numFmtId')), xmlAttr(m[0], 'formatCode') ?? '');
  }
  const xfs = /<cellXfs\b[^>]*>([\s\S]*?)<\/cellXfs>/.exec(styles)?.[1] ?? '';
  const dateStyles = Array.from(xfs.matchAll(/<xf\b[^>]*>/g), (m) => {
    const id = Number(xmlAttr(m[0], 'numFmtId') ?? 0);
    return isDateFormat(id, codes.get(id));
  });
  const ctx: SheetContext = { strings, dateStyles, date1904: /<workbookPr\b[^>]*\bdate1904="(1|true)"/.test(workbook) };

  const blocks: string[] = [];
  let n = 0;
  for (const m of workbook.matchAll(/<sheet\b[^>]*>/g)) {
    n += 1;
    const rid = xmlAttr(m[0], 'r:id');
    const xml = await part((rid && targets.get(rid)) || `xl/worksheets/sheet${n}.xml`);
    if (!xml) continue;
    const csv = sheetXmlToCsv(xml, ctx);
    if (csv) blocks.push(`## Sheet: ${xmlAttr(m[0], 'name') ?? `Sheet${n}`}\n${csv}`);
  }
  return blocks.join('\n\n');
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
    if (file.size > MAX_DOCX_ATTACHMENT_BYTES) return { ok: false, reason: 'over 30 MB' };
    const text = await extractDocxText(file);
    if (!text) return { ok: false, reason: 'no readable text in document' };
    if (text.length > MAX_TEXT_ATTACHMENT_BYTES) {
      return { ok: false, reason: 'document text over 30 MB' };
    }
    return { ok: true, attachment: { id, kind: 'text', name: file.name, content: text } };
  }

  if (isXlsx(file)) {
    if (file.size > MAX_XLSX_ATTACHMENT_BYTES) return { ok: false, reason: 'over 30 MB' };
    const text = await extractXlsxText(file);
    if (!text) return { ok: false, reason: 'no cell values in workbook' };
    if (text.length > MAX_TEXT_ATTACHMENT_BYTES) {
      return { ok: false, reason: 'sheet text over 30 MB; attach a smaller range or one sheet as CSV' };
    }
    return { ok: true, attachment: { id, kind: 'text', name: file.name, content: text } };
  }

  if (UNSUPPORTED_OFFICE_EXT.has(ext)) {
    return { ok: false, reason: `.${ext} not supported; save as .xlsx, .docx, PDF, or CSV` };
  }

  if (file.size > MAX_TEXT_ATTACHMENT_BYTES) return { ok: false, reason: 'over 30 MB' };
  const content = await file.text();
  // NUL bytes mean binary content; it would render as garbage and can't be sent.
  if (content.includes('\0')) {
    return { ok: false, reason: 'binary file; attach text, CSV, JSON, DOCX, XLSX, PDF, or images' };
  }
  return { ok: true, attachment: { id, kind: 'text', name: file.name, content } };
}

/** A text attachment that was inlined into the prompt text. */
export interface InlineFile {
  name: string;
  content: string;
}

const ATTACHED_FILE_BLOCK = /^<attached_file name="([^"\n]*)">\n([\s\S]*?)\n<\/attached_file>(?:\n\n|$)/;

/**
 * Splits the `<attached_file>` blocks that `buildPrompt` puts at the start of
 * a prompt from the text the user typed, so the chat can show them as files.
 */
export function splitAttachedFiles(text: string): { text: string; files: InlineFile[] } {
  const files: InlineFile[] = [];
  let rest = text;
  for (let m = ATTACHED_FILE_BLOCK.exec(rest); m; m = ATTACHED_FILE_BLOCK.exec(rest)) {
    files.push({ name: m[1], content: m[2] });
    rest = rest.slice(m[0].length);
  }
  return { text: rest, files };
}
