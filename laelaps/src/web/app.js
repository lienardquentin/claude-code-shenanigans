{
const $ = id => document.getElementById(id);
const when = ms => new Date(ms).toISOString().replace('T', ' ').slice(0, 19);
const mb = n => n == null ? 'n/a' : (n / 1048576).toFixed(1) + ' MB';

function rows(tbody, items, cells) {
  tbody.replaceChildren();
  if (!items.length) {
    const td = document.createElement('td');
    td.colSpan = tbody.closest('table').rows[0].cells.length;
    td.className = 'empty';
    td.textContent = 'Nothing yet.';
    tbody.insertRow().append(td);
    return;
  }
  for (const item of items) {
    const tr = tbody.insertRow();
    for (const [text, cls] of cells(item)) {
      const td = tr.insertCell();
      td.textContent = text;
      if (cls) td.className = cls;
    }
  }
}

async function get(path) {
  const r = await fetch(path);
  if (!r.ok) throw new Error(path + ' answered ' + r.status + ': ' + await r.text());
  return r.json();
}

async function refresh() {
  try {
    const [s, caps, audit] = await Promise.all([get('/api/status'), get('/api/captures'), get('/api/audit')]);
    $('rss').textContent = mb(s.rss_bytes);
    $('captures').textContent = s.jobs.captures;
    $('queued').textContent = s.jobs.queued + s.jobs.running;
    $('failed').textContent = s.jobs.failed;
    $('hosts').textContent = s.allowed_hosts.join(', ');
    rows($('caps'), caps, c => [[when(c.fetched_at)], [c.url], [c.sha256, 'hash'], [c.bytes.toLocaleString(), 'n']]);
    rows($('audit'), audit, e => [[when(e.at)], [e.actor], [e.action], [e.detail, 'hash']]);
  } catch (e) {
    $('msg').textContent = 'Could not reach Laelaps: ' + e.message;
  }
}

async function watch(job) {
  for (let i = 0; i < 60; i++) {
    const j = await get('/api/jobs/' + job);
    if (j.state === 'done') { $('msg').textContent = 'Captured.'; return refresh(); }
    if (j.state === 'failed') { $('msg').textContent = 'Capture failed: ' + j.error; return refresh(); }
    await new Promise(r => setTimeout(r, 1000));
  }
  $('msg').textContent = 'Job ' + job + ' is still running.';
}

$('cap').addEventListener('submit', async ev => {
  ev.preventDefault();
  $('msg').textContent = 'Queued…';
  try {
    const r = await fetch('/api/capture', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ url: $('url').value })
    });
    if (!r.ok) { $('msg').textContent = await r.text(); return; }
    await watch((await r.json()).job);
  } catch (e) {
    $('msg').textContent = 'Could not reach Laelaps: ' + e.message;
  }
});

refresh();
setInterval(refresh, 5000);
}
