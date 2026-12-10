/**
 * A tooltip that appears the moment the pointer is over an element. The browser's own (`title`) waits about a second,
 * which is too slow for buttons that show only an icon.
 */

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Space kept between the element and the tooltip, and between the tooltip and the edges of the window. */
const GAP = 6;

/**
 * Where the tooltip goes: centred below the element, or above it when there is no room below, moved sideways to stay
 * inside the window.
 */
export function placeTooltip(
  anchor: Box,
  tip: { width: number; height: number },
  view: { width: number; height: number },
): { left: number; top: number } {
  const below = anchor.top + anchor.height + GAP;
  const above = anchor.top - GAP - tip.height;
  const top = below + tip.height + GAP <= view.height || above < GAP ? below : above;
  const centred = anchor.left + anchor.width / 2 - tip.width / 2;
  const left = Math.max(GAP, Math.min(centred, view.width - GAP - tip.width));
  return { left, top };
}

let shown: { tip: HTMLDivElement; owner: HTMLElement } | undefined;

function hide(owner?: HTMLElement) {
  if (!shown || (owner && shown.owner !== owner)) return;
  shown.tip.remove();
  shown = undefined;
}

function show(owner: HTMLElement, text: string) {
  hide();
  if (!text) return;
  const tip = document.createElement('div');
  tip.setAttribute('role', 'tooltip');
  tip.textContent = text;
  tip.className =
    'pointer-events-none fixed z-50 max-w-xs rounded border border-zinc-700 bg-zinc-950 px-2 py-0.5 text-xs whitespace-pre-line text-zinc-200 shadow-lg';
  document.body.append(tip);
  const { left, top } = placeTooltip(owner.getBoundingClientRect(), tip.getBoundingClientRect(), {
    width: window.innerWidth,
    height: window.innerHeight,
  });
  tip.style.left = `${left}px`;
  tip.style.top = `${top}px`;
  shown = { tip, owner };
}

/**
 * The same tooltip for the buttons inside `container` that carry a `title`, such as those in rendered Markdown, which
 * cannot take `use:tooltip`. The `title` is moved aside so the browser's own tooltip does not appear too, also when
 * the button sets it again (the copy button says "Copied" for a while).
 */
export function buttonTitles(container: HTMLElement) {
  const owner = (event: PointerEvent) =>
    (event.target as Element | null)?.closest?.<HTMLElement>('button[title], button[data-tooltip]') ?? undefined;
  const takeTitle = (button: HTMLElement) => {
    const title = button.getAttribute('title');
    if (title === null) return;
    button.dataset.tooltip = title;
    button.removeAttribute('title');
    if (shown?.owner === button) show(button, title);
  };
  const retitled = new MutationObserver((records) => {
    for (const record of records) {
      if (record.target instanceof HTMLButtonElement) takeTitle(record.target);
    }
  });
  retitled.observe(container, { subtree: true, attributeFilter: ['title'] });
  const over = (event: PointerEvent) => {
    // Markdown drawn again while streaming replaces a hovered button without a `pointerout`.
    if (shown && !shown.owner.isConnected) hide();
    const button = owner(event);
    if (!button || !container.contains(button) || shown?.owner === button) return;
    takeTitle(button);
    show(button, button.dataset.tooltip ?? '');
  };
  const out = (event: PointerEvent) => {
    const button = owner(event);
    if (button && !button.contains(event.relatedTarget as Node | null)) hide(button);
  };
  const down = () => hide();
  container.addEventListener('pointerover', over);
  container.addEventListener('pointerout', out);
  container.addEventListener('pointerdown', down);
  return {
    destroy() {
      retitled.disconnect();
      container.removeEventListener('pointerover', over);
      container.removeEventListener('pointerout', out);
      container.removeEventListener('pointerdown', down);
      hide();
    },
  };
}

/** `use:tooltip={'Send (⌘↵)'}`. An empty text shows nothing. */
export function tooltip(node: HTMLElement, text: string) {
  let current = text;
  const enter = () => show(node, current);
  const leave = () => hide(node);
  node.addEventListener('pointerenter', enter);
  node.addEventListener('pointerleave', leave);
  // A click may disable the button or remove it; the tooltip should not stay behind.
  node.addEventListener('pointerdown', leave);
  return {
    update(next: string) {
      current = next;
      if (shown?.owner === node) show(node, current);
    },
    destroy() {
      node.removeEventListener('pointerenter', enter);
      node.removeEventListener('pointerleave', leave);
      node.removeEventListener('pointerdown', leave);
      hide(node);
    },
  };
}
