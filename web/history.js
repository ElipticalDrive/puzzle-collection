// The undo tree as a list (panel `#tree-menu`): a row a move, the start at the top, branches in
// lanes of their own. The engine lays the rows out (crates/core/src/history.rs); only those in
// view are elements, so that tens of thousands scroll like ten.

const ROW = 26;
const LANE = 14;
// The flags of `Row` in history.rs.
const HEAD = 1;
const PATH = 2;
const FORKED = 4;
const PARENT = 8;

const SVG = 'http://www.w3.org/2000/svg';

function shape(name, attributes) {
  const element = document.createElementNS(SVG, name);
  for (const [key, value] of Object.entries(attributes)) element.setAttribute(key, value);
  return element;
}

const laneX = (lane) => LANE * (lane + 0.5) + 2;

/** The lines and the dot of one row; what is on the current path has the class `on`. */
function drawRow({ lane, passing, flags, first }) {
  const width = laneX(lane) + LANE * 0.5 + 2;
  const svg = shape('svg', { width, height: ROW, 'aria-hidden': 'true' });
  const mid = ROW / 2;
  const onPath = (flags & PATH) !== 0;
  const lines = [];
  const line = (d, on) => lines.push({ d, on });
  for (let k = 0; k < lane; k++) line(`M${laneX(k)} 0V${ROW}`, (passing >>> k) & 1);
  const x = laneX(lane);
  if (flags & FORKED) {
    const from = laneX(lane - 1);
    line(`M${from} 0Q${from} ${mid} ${x} ${mid}`, onPath);
  } else if (!first) {
    line(`M${x} 0V${mid}`, onPath);
  }
  if (flags & PARENT) line(`M${x} ${mid}V${ROW}`, onPath && !(flags & HEAD));
  lines.sort((a, b) => a.on - b.on);
  for (const { d, on } of lines) svg.append(shape('path', { d, class: on ? 'on' : '' }));
  svg.append(shape('circle', { cx: x, cy: mid, r: flags & HEAD ? 5.5 : 3.5, class: onPath ? 'on' : '' }));
  return svg;
}

export class HistoryList {
  /** `list` scrolls; `note` says how much there is; `goTo(node)` is called for the row chosen. */
  constructor(list, note, goTo) {
    this.list = list;
    this.note = note;
    this.goTo = goTo;
    this.engine = null;
    /** What the engine said: node, lane, passing lanes and flags of each row. */
    this.rows = new Uint32Array(0);
    this.head = 0;
    /** The row the keys are on. */
    this.active = 0;
    /** The width of the widest row made since the tree was read, if one was wider than the list. */
    this.wide = 0;
    this.space = document.createElement('div');
    list.replaceChildren(this.space);
    list.addEventListener('scroll', () => this.paint());
    list.addEventListener('keydown', (e) => this.key(e));
    list.addEventListener('click', (e) => {
      const row = e.target.closest('[data-node]');
      if (row) this.goTo(Number(row.dataset.node));
    });
  }

  get count() {
    return this.rows.length / 4;
  }

  /** Read the tree anew; the current move comes into view, in the middle if `centre`. */
  update(engine, centre) {
    this.engine = engine;
    this.rows = engine.history();
    let ends = 0;
    for (let i = 0; i < this.count; i++) {
      const flags = this.rows[4 * i + 3];
      if (flags & HEAD) this.head = i;
      if (!(flags & PARENT)) ends++;
    }
    this.active = this.head;
    const moves = this.count - 1;
    this.note.textContent = moves === 0
      ? 'Your moves will be listed here. A move made after an undo starts a new branch, and the old one is kept.'
      : `${moves} ${moves === 1 ? 'move' : 'moves'}, ${ends} ${ends === 1 ? 'branch' : 'branches'}. Choose a move to go to it.`;
    this.space.style.height = `${this.count * ROW}px`;
    this.wide = 0;
    this.space.style.minWidth = '';
    this.reveal(this.head, centre);
  }

  /** Scroll as little as shows row `i` with one on each side, or to have it in the middle. */
  reveal(i, centre) {
    const { list } = this;
    const top = i * ROW;
    const place = () => {
      const height = list.clientHeight;
      if (centre) list.scrollTop = top - (height - ROW) / 2;
      else if (top - ROW < list.scrollTop) list.scrollTop = top - ROW;
      else if (top + 2 * ROW > list.scrollTop + height) list.scrollTop = top + 2 * ROW - height;
      this.paint();
    };
    place();
    // Rows wider than the list bring a scrollbar, which takes from its height.
    place();
    // Sideways, as little as shows the end of the row's words.
    const words = document.getElementById(`tree-row-${i}`)?.lastChild;
    if (words) list.scrollLeft = Math.max(0, words.offsetLeft + words.offsetWidth + 10 - list.clientWidth);
  }

  /** Make the rows in view. */
  paint() {
    const { list } = this;
    const first = Math.max(0, Math.floor(list.scrollTop / ROW) - 2);
    const last = Math.min(this.count, Math.ceil((list.scrollTop + list.clientHeight) / ROW) + 2);
    const made = [];
    for (let i = first; i < last; i++) {
      const [node, lane, passing, flags] = this.rows.subarray(4 * i, 4 * i + 4);
      const row = document.createElement('div');
      row.id = `tree-row-${i}`;
      row.dataset.node = node;
      row.setAttribute('role', 'option');
      row.setAttribute('aria-selected', String((flags & HEAD) !== 0));
      row.setAttribute('aria-setsize', this.count);
      row.setAttribute('aria-posinset', i + 1);
      row.style.top = `${i * ROW}px`;
      row.className = [flags & PATH ? 'path' : '', i === this.active ? 'active' : ''].join(' ').trim();
      const label = document.createElement('span');
      label.textContent = this.engine.nodeLabel(node);
      row.append(drawRow({ lane, passing, flags, first: i === 0 }), label);
      made.push(row);
    }
    this.space.replaceChildren(...made);
    // Only rows in view exist, so the width grows as wider ones come and is kept.
    const wide = Math.max(this.wide, ...made.map((row) => (row.scrollWidth > row.clientWidth ? row.scrollWidth : 0)));
    if (wide > this.wide) {
      this.wide = wide;
      this.space.style.minWidth = `${wide}px`;
    }
    list.setAttribute('aria-activedescendant', `tree-row-${this.active}`);
  }

  key(e) {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const page = Math.max(1, Math.floor(this.list.clientHeight / ROW) - 1);
    const by = { ArrowUp: -1, ArrowDown: 1, PageUp: -page, PageDown: page, Home: -this.count, End: this.count }[e.key];
    if (by !== undefined) {
      this.active = Math.max(0, Math.min(this.count - 1, this.active + by));
      this.reveal(this.active, false);
    } else if (e.key === 'Enter' || e.key === ' ') {
      this.goTo(this.rows[4 * this.active]);
    } else {
      return;
    }
    e.preventDefault();
    e.stopPropagation();
  }
}
