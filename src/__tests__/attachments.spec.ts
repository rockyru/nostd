import { describe, expect, it } from 'vitest';
import { extractDocxText, readAttachmentFile, wordXmlToText } from '../utils/attachments';

/** Builds a minimal ZIP archive with "stored" (uncompressed) entries. */
function buildStoredZip(entries: Record<string, string>): Uint8Array<ArrayBuffer> {
  const enc = new TextEncoder();
  const locals: Uint8Array[] = [];
  const centrals: Uint8Array[] = [];
  let offset = 0;
  for (const [name, body] of Object.entries(entries)) {
    const nameBytes = enc.encode(name);
    const data = enc.encode(body);
    const local = new Uint8Array(30 + nameBytes.length + data.length);
    const lv = new DataView(local.buffer);
    lv.setUint32(0, 0x04034b50, true);
    lv.setUint32(18, data.length, true);
    lv.setUint32(22, data.length, true);
    lv.setUint16(26, nameBytes.length, true);
    local.set(nameBytes, 30);
    local.set(data, 30 + nameBytes.length);
    const central = new Uint8Array(46 + nameBytes.length);
    const cv = new DataView(central.buffer);
    cv.setUint32(0, 0x02014b50, true);
    cv.setUint32(20, data.length, true);
    cv.setUint32(24, data.length, true);
    cv.setUint16(28, nameBytes.length, true);
    cv.setUint32(42, offset, true);
    central.set(nameBytes, 46);
    locals.push(local);
    centrals.push(central);
    offset += local.length;
  }
  const cdSize = centrals.reduce((n, c) => n + c.length, 0);
  const eocd = new Uint8Array(22);
  const ev = new DataView(eocd.buffer);
  ev.setUint32(0, 0x06054b50, true);
  ev.setUint16(8, centrals.length, true);
  ev.setUint16(10, centrals.length, true);
  ev.setUint32(12, cdSize, true);
  ev.setUint32(16, offset, true);
  const out = new Uint8Array(offset + cdSize + 22);
  let p = 0;
  for (const part of [...locals, ...centrals, eocd]) {
    out.set(part, p);
    p += part.length;
  }
  return out;
}

const DOC_XML =
  '<w:document><w:body>' +
  '<w:p><w:r><w:t>Hello</w:t></w:r><w:r><w:t xml:space="preserve"> world &amp; co</w:t></w:r></w:p>' +
  '<w:p><w:r><w:t>Second</w:t><w:tab/><w:t>line</w:t></w:r></w:p>' +
  '</w:body></w:document>';

describe('attachments', () => {
  it('converts WordprocessingML to text', () => {
    expect(wordXmlToText(DOC_XML)).toBe('Hello world & co\nSecond\tline');
  });

  it('extracts text from a .docx archive', async () => {
    const zip = buildStoredZip({ '[Content_Types].xml': '<Types/>', 'word/document.xml': DOC_XML });
    const text = await extractDocxText(new Blob([zip]));
    expect(text).toBe('Hello world & co\nSecond\tline');
  });

  it('extracts text from a deflate-compressed .docx (real zip writer output)', async () => {
    const b64 =
      'UEsDBBQAAAAIAOIRe13HHBc8CgAAAAgAAAATAAAAW0NvbnRlbnRfVHlwZXNdLnhtbLMJqSxILda3AwBQSwMEFAAAAAgA4hF7XeeNrpRCAAAAwwAAABEAAAB3b3JkL2RvY3VtZW50LnhtbLMpt0rJTy7NTc0rsbMpt0rKT6kE0QUgoghElNi5pKblJJakpigUJBYlphclFmTY6IPEQWQRmCyglxZ9mAv1kZwNAFBLAQIUAxQAAAAIAOIRe13HHBc8CgAAAAgAAAATAAAAAAAAAAAAAACAAQAAAABbQ29udGVudF9UeXBlc10ueG1sUEsBAhQDFAAAAAgA4hF7XeeNrpRCAAAAwwAAABEAAAAAAAAAAAAAAIABOwAAAHdvcmQvZG9jdW1lbnQueG1sUEsFBgAAAAACAAIAgAAAAKwAAAAAAA==';
    const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    const text = await extractDocxText(new Blob([bytes]));
    expect(text).toBe('Deflated paragraph\nDeflated paragraph\nDeflated paragraph');
  });

  it('classifies CSV and JSON as text attachments', async () => {
    const csv = await readAttachmentFile(new File(['a,b\n1,2'], 'data.csv', { type: 'text/csv' }), 0);
    const json = await readAttachmentFile(
      new File(['{"a":1}'], 'data.json', { type: 'application/json' }),
      0,
    );
    expect(csv.ok && csv.attachment.kind === 'text' && csv.attachment.content).toBe('a,b\n1,2');
    expect(json.ok && json.attachment.kind === 'text').toBe(true);
  });

  it('classifies PDFs and images as binary attachments', async () => {
    const pdf = await readAttachmentFile(new File(['%PDF-1.7'], 'spec.pdf'), 0);
    expect(pdf.ok && pdf.attachment.kind === 'binary' && pdf.attachment.file.mimeType).toBe(
      'application/pdf',
    );
    const png = await readAttachmentFile(new File([new Uint8Array([0x89, 0x50])], 'a.PNG'), 0);
    expect(png.ok && png.attachment.kind === 'binary' && png.attachment.file.mimeType).toBe(
      'image/png',
    );
  });

  it('rejects binary garbage and legacy .doc', async () => {
    const bin = await readAttachmentFile(new File([new Uint8Array([1, 0, 2])], 'blob.bin'), 0);
    expect(bin.ok).toBe(false);
    const doc = await readAttachmentFile(new File(['x'], 'old.doc'), 0);
    expect(doc.ok).toBe(false);
  });
});
