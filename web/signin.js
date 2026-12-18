// The sign-in page. It is apart from the game's page so that Google's script
// is loaded only for who comes here, and never runs beside the game.

const GOOGLE = 'https://accounts.google.com/gsi/client';
const buttons = document.getElementById('buttons');

function say(text) {
  document.getElementById('message').textContent = text;
}

/** Trade a token for this server's own cookie, then go back to the game last on screen. */
async function enter(token) {
  say('Signing in…');
  try {
    const response = await fetch('api/session', { method: 'POST', headers: { 'x-efpc': '1' }, body: token });
    if (response.ok) location.replace('./');
    else say(`That did not work: ${await response.text()}.`);
  } catch {
    say('The server did not answer. Try again.');
  }
}

function load(src) {
  return new Promise((resolve, reject) => {
    const script = document.createElement('script');
    script.src = src;
    script.onload = resolve;
    script.onerror = reject;
    document.head.append(script);
  });
}

async function showGoogle(clientId) {
  try {
    await load(GOOGLE);
  } catch {
    say('Google’s sign-in could not be loaded. A content blocker may have stopped it.');
    return;
  }
  const place = document.createElement('div');
  buttons.append(place);
  const { id } = window.google.accounts;
  id.initialize({ client_id: clientId, callback: ({ credential }) => enter(credential) });
  id.renderButton(place, { type: 'standard', size: 'large', text: 'signin_with' });
}

async function boot() {
  let config = null;
  try {
    config = await (await fetch('api/config', { cache: 'no-store' })).json();
  } catch { /* said below */ }
  if (!config?.signIn) {
    say('This server has no sign-in. Your progress is kept in this browser.');
    return;
  }
  if (config.test) {
    const button = document.createElement('button');
    button.type = 'button';
    button.textContent = 'Sign in as the test player';
    button.addEventListener('click', () => enter('test'));
    buttons.append(button);
  }
  if (config.clientId) await showGoogle(config.clientId);
}

boot();
