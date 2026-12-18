// Room for the board. On narrow and on low screens the bar keeps what play needs and the rest of
// it, with the settings' chips, moves into a menu under "more". Full screen leaves the board (and
// the puzzle's tools, without which some puzzles cannot be played by touch) and a small control
// with undo, redo and the way out. None of this is part of a game or saved.

const $ = (id) => document.getElementById(id);

/** As in style.css. */
const COMPACT = matchMedia('(max-width: 760px), (max-height: 500px)');
/** The buttons that stay in the bar; any other one in it goes into the menu. */
const KEPT = new Set(['pick', 'new', 'undo', 'redo', 'full', 'more']);
/** The background of each theme (style.css), for the frame of an installed app. */
const FRAME = { light: '#f3f1ec', dark: '#17181b' };

/** What is elsewhere for now, each with the comment that holds its place. */
const moved = new Map();

function move(element, to) {
  if (!moved.has(element)) {
    const place = document.createComment(element.id);
    element.before(place);
    moved.set(element, place);
  }
  to.append(element);
}

function moveBack(within) {
  for (const [element, place] of moved) {
    if (element.parentElement !== within) continue;
    place.replaceWith(element);
    moved.delete(element);
  }
}

// ------------------------------------------------------------------- menu

/** True if it was open. */
export function closeMore() {
  const open = !$('more-menu').hidden;
  $('more-menu').hidden = true;
  $('more').setAttribute('aria-expanded', 'false');
  return open;
}

export function placeMore() {
  const menu = $('more-menu');
  if (menu.hidden) return;
  const button = $('more').getBoundingClientRect();
  menu.style.top = `${button.bottom + 4}px`;
  menu.style.maxHeight = `${Math.max(120, innerHeight - button.bottom - 12)}px`;
  menu.style.left = `${Math.max(8, Math.min(button.right - menu.offsetWidth, innerWidth - menu.offsetWidth - 8))}px`;
}

function arrange() {
  closeMore();
  const menu = $('more-menu');
  if (!COMPACT.matches) {
    moveBack(menu);
    return;
  }
  for (const element of $('bar').querySelectorAll('#chips, :scope > button, :scope > .group > button')) {
    if (!KEPT.has(element.id)) move(element, menu);
  }
}

/** Where a panel of `button` goes: under it, or under "more" if it is in there, or at the top. */
export function anchorOf(button) {
  for (const element of [button, $('more')]) {
    if (!$('more-menu').contains(element) && element.getClientRects().length) return element.getBoundingClientRect();
  }
  return { left: 8, right: 8, bottom: 4 };
}

// ------------------------------------------------------------ full screen

/** Whether the browser's own full screen was entered, so that leaving it leaves ours. */
let native = false;

const isFull = () => document.body.classList.contains('full');

export function enterFull() {
  if (isFull()) return;
  closeMore();
  for (const id of ['undo', 'redo']) move($(id), $('float'));
  $('float').append($('leave-full'));
  $('float').hidden = false;
  document.body.classList.add('full');
  // iPhone Safari has no such thing for a page: there the layout is all.
  const root = document.documentElement;
  root.requestFullscreen?.().then(() => {
    native = true;
    if (!isFull()) document.exitFullscreen();
  }, () => {});
}

/** True if it was on. */
export function leaveFull() {
  if (!isFull()) return false;
  document.body.classList.remove('full');
  $('float').hidden = true;
  moveBack($('float'));
  native = false;
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  return true;
}

export function toggleFull() {
  if (!leaveFull()) enterFull();
}

// ------------------------------------------------------------------- setup

function frameColour() {
  const own = document.documentElement.dataset.theme;
  for (const meta of document.querySelectorAll('meta[name="theme-color"]')) {
    meta.content = FRAME[own ?? meta.dataset.scheme];
  }
}

/** `refocus`: give the board the focus back. */
export function initScreen(refocus) {
  $('more').addEventListener('click', () => {
    if (closeMore()) return;
    $('more-menu').hidden = false;
    $('more').setAttribute('aria-expanded', 'true');
    placeMore();
  });
  $('more-menu').addEventListener('click', (e) => {
    // The chips and "Copy link" answer where they are.
    const button = e.target.closest('button');
    if (button && button.id !== 'share' && !button.closest('#chips')) closeMore();
  });
  for (const [id, run] of [['full', enterFull], ['leave-full', leaveFull]]) {
    $(id).addEventListener('click', () => {
      run();
      refocus();
    });
  }
  document.addEventListener('fullscreenchange', () => {
    if (!document.fullscreenElement && native) leaveFull();
  });
  COMPACT.addEventListener('change', arrange);
  arrange();
  new MutationObserver(frameColour).observe(document.documentElement, { attributeFilter: ['data-theme'] });
  frameColour();
}
