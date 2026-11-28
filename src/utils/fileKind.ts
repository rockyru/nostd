/**
 * How the editor opens a file, by extension.
 * - `image` / `pdf`: media viewer (bytes via `read_media_file`)
 * - `html`: text editor, plus "Open in browser"; agent file links open the browser
 * - `text`: Monaco (SVG, Markdown, JSON and CSV also get a preview)
 */
export type FileOpenKind = 'image' | 'pdf' | 'html' | 'text';

const IMAGE_EXTS = new Set(['png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'ico', 'avif']);

export function fileExtension(path: string): string {
  const name = path.split('/').pop() ?? path;
  const idx = name.lastIndexOf('.');
  return idx > 0 ? name.slice(idx + 1).toLowerCase() : '';
}

export function fileOpenKind(path: string): FileOpenKind {
  const ext = fileExtension(path);
  if (IMAGE_EXTS.has(ext)) return 'image';
  if (ext === 'pdf') return 'pdf';
  if (ext === 'html' || ext === 'htm') return 'html';
  return 'text';
}

/** Files with a rendered preview in the editor (FilePreview). */
export function hasFilePreview(path: string): boolean {
  return ['md', 'markdown', 'mdx', 'json', 'jsonc', 'csv', 'tsv', 'svg'].includes(fileExtension(path));
}
