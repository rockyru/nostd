/**
 * Renders ```mermaid code blocks (emitted by renderMarkdownHtml as
 * `.mermaid-block`) into SVG diagrams. Mermaid is loaded only when a diagram
 * is first on screen and runs with `securityLevel: 'strict'` (no click
 * handlers or HTML labels; output sanitised). A block that fails to parse
 * keeps showing its source with a short error note.
 */

type MermaidApi = typeof import('mermaid').default;

let mermaidPromise: Promise<MermaidApi> | null = null;
let initializedTheme: string | null = null;
let renderSeq = 0;
/** Rendered SVG by theme + source, so re-mounted (virtualized) blocks are instant. */
const svgCache = new Map<string, string>();
const SVG_CACHE_LIMIT = 100;

function currentTheme(): 'dark' | 'default' {
  const root = document.documentElement;
  const light =
    root.dataset.theme === 'light' || root.classList.contains('theme-light') || root.classList.contains('light');
  return light ? 'default' : 'dark';
}

async function loadMermaid(): Promise<MermaidApi> {
  mermaidPromise ??= import('mermaid').then((m) => m.default);
  const mermaid = await mermaidPromise;
  const theme = currentTheme();
  if (initializedTheme !== theme) {
    mermaid.initialize({ startOnLoad: false, securityLevel: 'strict', theme });
    initializedTheme = theme;
  }
  return mermaid;
}

/** Adds a "Source"/"Diagram" switch to the block header (once). */
function addSourceToggle(block: HTMLElement): void {
  const head = block.querySelector('.code-block-head');
  if (!head || head.querySelector('.mermaid-toggle')) return;
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = 'mermaid-toggle';
  btn.textContent = 'Source';
  btn.addEventListener('click', (ev) => {
    ev.stopPropagation();
    const showing = block.classList.toggle('mermaid-show-source');
    btn.textContent = showing ? 'Diagram' : 'Source';
  });
  head.insertBefore(btn, head.lastElementChild);
}

/** Source text of a rendered block (the DOM un-escapes it for us). */
function blockSource(block: Element): string {
  return block.querySelector('pre code')?.textContent?.trim() ?? '';
}

/**
 * Turns every not-yet-rendered Mermaid block inside `root` into a diagram.
 * Safe to call repeatedly (e.g. after each re-render); finished blocks are
 * skipped unless their source changed.
 */
export async function renderMermaidIn(
  root: HTMLElement | null | undefined,
  options: { skip?: (block: HTMLElement) => boolean } = {},
): Promise<void> {
  if (!root) return;
  const blocks = Array.from(root.querySelectorAll<HTMLElement>('.mermaid-block'));
  const pending = blocks.filter((b) => {
    const src = blockSource(b);
    return src && b.dataset.mermaidSource !== src && !options.skip?.(b);
  });
  if (pending.length === 0) return;

  let mermaid: MermaidApi;
  try {
    mermaid = await loadMermaid();
  } catch {
    return; // Leave the source visible if Mermaid can't load.
  }

  for (const block of pending) {
    const src = blockSource(block);
    block.dataset.mermaidSource = src;
    block.querySelector('.mermaid-diagram')?.remove();
    block.querySelector('.mermaid-error')?.remove();
    renderSeq += 1;
    const id = `nostd-mermaid-${renderSeq}`;
    try {
      const key = `${initializedTheme}\n${src}`;
      let svg = svgCache.get(key);
      if (svg === undefined) {
        svg = (await mermaid.render(id, src)).svg;
        if (svgCache.size >= SVG_CACHE_LIMIT) {
          const oldest = svgCache.keys().next().value;
          if (oldest !== undefined) svgCache.delete(oldest);
        }
        svgCache.set(key, svg);
      }
      const holder = document.createElement('div');
      holder.className = 'mermaid-diagram';
      holder.innerHTML = svg;
      block.insertBefore(holder, block.querySelector('pre'));
      block.classList.add('mermaid-rendered');
      addSourceToggle(block);
    } catch (err) {
      const note = document.createElement('div');
      note.className = 'mermaid-error';
      note.textContent = `Diagram couldn't be rendered: ${err instanceof Error ? err.message : String(err)}`;
      block.insertBefore(note, block.querySelector('pre'));
      block.classList.remove('mermaid-rendered');
      // Mermaid leaves its scratch element behind on errors.
      document.getElementById(`d${id}`)?.remove();
    }
  }
}
