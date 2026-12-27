// wxbot 桌面前端逻辑（纯原生 JS，通过 window.__TAURI__ 调用后端命令）
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const MATCH_LABEL = { contains: '包含', exact: '完全匹配', regex: '正则' };
const REPLY_TYPE_LABEL = { text: '文本', image: '图片', link: '链接', card: '名片', forward: '合并转发', api: '接口' };

const MEDIA_CFG = {
  image: {
    label: '图片路径或链接（每行一个，可多张）',
    placeholder: 'C:\\pics\\1.jpg\nhttps://example.com/a.png',
    accept: '图片',
    extensions: ['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp'],
  },
};

const app = {
  overview: null,
  rules: [],
  materials: [],
  groups: [],
  features: [],
  schedules: [],
  scheduleTarget: null,
  formGroups: { static: new Set(), api: new Set(), schedule: new Set(), ai: new Set(), welcome: new Set() },
  editing: { staticId: null, apiId: null },
  lastField: { static: null, api: null },
  filters: { group: '', static: '', api: '', feature: 'all' },
  settings: null,
  page: 'login',
  login: { active: false, generation: -1, timer: null },
};

async function call(cmd, args) {
  try {
    return { ok: true, data: await invoke(cmd, args) };
  } catch (err) {
    const msg = typeof err === 'string' ? err : (err && err.message) || String(err);
    return { ok: false, error: msg };
  }
}

function toast(msg, kind = '') {
  const wrap = $('toast-wrap');
  if (!wrap) return;
  const el = document.createElement('div');
  el.className = 'toast' + (kind ? ' ' + kind : '');
  el.textContent = msg;
  wrap.appendChild(el);
  requestAnimationFrame(() => el.classList.add('show'));
  setTimeout(() => {
    el.classList.remove('show');
    setTimeout(() => el.remove(), 220);
  }, 2400);
}

function fmtNow() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

function classifyLog(text) {
  if (/失败|报错|错误|断开|不支持|找不到/.test(text)) return 'err';
  if (/忽略|超时|未启动|未运行|未自动/.test(text)) return 'warn';
  if (/成功|已回复|已启动|已开启|已启用|已保存|已添加|已发送/.test(text)) return 'ok';
  return '';
}

function appendLog(text, time) {
  const box = $('log-box');
  if (!box) return;
  const line = document.createElement('div');
  const cls = classifyLog(text);
  line.className = 'log-line' + (cls ? ' ' + cls : '');
  line.textContent = `[${time || fmtNow()}] ${text}`;
  box.appendChild(line);
  while (box.childElementCount > 300) box.removeChild(box.firstChild);
  box.scrollTop = box.scrollHeight;
}

function setPill(el, cls, text) {
  el.className = 'pill ' + cls;
  el.innerHTML = '';
  el.appendChild(document.createElement('i'));
  el.appendChild(document.createTextNode(text));
}

function setSidePill(id, cls, text) {
  const el = $(id);
  el.className = 'side-pill' + (cls ? ' ' + cls : '');
  const dot = document.createElement('i');
  const label = document.createElement('span');
  label.textContent = text;
  el.innerHTML = '';
  el.appendChild(dot);
  el.appendChild(label);
}

function setBadge(id, count) {
  const el = $(id);
  if (!el) return;
  el.textContent = String(count);
  el.classList.toggle('hidden', !count);
}

function updateBadgesAndStats() {
  const enabledGroups = (app.groups || []).filter((g) => g.enabled).length;
  const customStatic = (app.rules || []).filter((r) => !isApiRule(r) && !r.builtin);
  const apis = (app.rules || []).filter(isApiRule);
  const enabledFeatures = (app.features || []).filter((f) => f.enabled).length;
  const pendingSchedules = (app.schedules || []).filter((s) => !s.done).length;
  const enabledRules = (app.rules || []).filter((r) => r.enabled).length;

  setBadge('badge-groups', enabledGroups);
  setBadge('badge-static', customStatic.length);
  setBadge('badge-api', apis.length);
  setBadge('badge-features', enabledFeatures);
  setBadge('badge-schedules', pendingSchedules);

  if ($('stat-groups')) $('stat-groups').textContent = String(enabledGroups);
  if ($('stat-rules')) $('stat-rules').textContent = String(enabledRules);
  if ($('stat-handled') && app.overview) {
    $('stat-handled').textContent = String(app.overview.botHandled || 0);
  }
  const aiBadge = $('badge-ai');
  if (aiBadge) {
    aiBadge.classList.toggle('hidden', !(app.settings && app.settings.aiEnabled));
  }
}

// ---------------------------------------------------------------------------
// 导航
// ---------------------------------------------------------------------------

function switchPage(page) {
  app.page = page;
  for (const btn of document.querySelectorAll('.nav-item')) {
    btn.classList.toggle('active', btn.dataset.page === page);
  }
  for (const sec of document.querySelectorAll('.page')) {
    sec.classList.toggle('hidden', sec.id !== 'page-' + page);
  }
  $('content').scrollTop = 0;
  if (page === 'groups') loadGroups();
  if (page === 'features') loadFeatures();
  if (page === 'schedules') loadSchedules();
}

$('nav').addEventListener('click', (event) => {
  const btn = event.target.closest('.nav-item');
  if (!btn) return;
  switchPage(btn.dataset.page);
});

// ---------------------------------------------------------------------------
// 总览 / 状态
// ---------------------------------------------------------------------------

async function refreshOverview() {
  const res = await call('get_overview');
  if (!res.ok) return;
  const ov = res.data;
  app.overview = ov;

  if (!ov.daemonRunning) {
    setSidePill('side-daemon', 'warn', 'daemon 未连接');
    setPill($('login-pill'), 'pink', '未登录');
  } else {
    setSidePill('side-daemon', 'ok', 'daemon 在线');
  }
  setSidePill('side-bot', ov.botRunning ? 'ok' : '', ov.botRunning ? `运行中 · ${ov.botHandled}` : '未运行');

  updateLoginView(ov);
  updateBotView(ov);
  updateBadgesAndStats();
}

function updateLoginView(ov) {
  const pill = $('login-pill');
  const idle = $('login-idle');
  const qr = $('login-qr');
  const ok = $('login-ok');

  if (ov.authenticated) {
    stopLoginPolling();
    app.login.active = false;
    setPill(pill, 'green', '已登录');
    idle.classList.add('hidden');
    qr.classList.add('hidden');
    ok.classList.remove('hidden');
    $('login-ok-text').textContent = ov.ownUsername || ov.accountAlias || ov.accountId || '-';
  } else if (app.login.active) {
    setPill(pill, 'yellow', '等待扫码');
    idle.classList.add('hidden');
    ok.classList.add('hidden');
    qr.classList.remove('hidden');
  } else {
    setPill(pill, 'pink', '未登录');
    idle.classList.remove('hidden');
    qr.classList.add('hidden');
    ok.classList.add('hidden');
  }
  $('btn-start-login').disabled = !ov.daemonRunning;
}

function updateBotView(ov) {
  $('btn-bot-start').disabled = !ov.daemonRunning || !ov.authenticated || ov.botRunning;
  $('btn-bot-stop').disabled = !ov.botRunning;

  if (!ov.daemonRunning) {
    $('bot-summary').textContent = ov.message || '后台服务（wx）未启动，请稍后重试。';
  } else if (ov.botRunning) {
    $('bot-summary').textContent = '正在监听已开启群聊的新消息，命中规则自动回复。';
  } else if (ov.authenticated) {
    $('bot-summary').textContent = '微信已登录，点击「启动」开始监听消息。';
  } else {
    $('bot-summary').textContent = '请先在左侧完成微信扫码登录。';
  }
}

// ---------------------------------------------------------------------------
// 扫码登录
// ---------------------------------------------------------------------------

function stopLoginPolling() {
  if (app.login.timer) {
    clearInterval(app.login.timer);
    app.login.timer = null;
  }
}

function startLoginPolling() {
  stopLoginPolling();
  app.login.timer = setInterval(pollLoginOnce, 1500);
}

async function pollLoginOnce() {
  if (!app.login.active) {
    stopLoginPolling();
    return;
  }
  const res = await call('poll_login');
  if (!res.ok) return;
  await applyLoginView(res.data);
}

async function applyLoginView(view) {
  if (!view) return;
  if (view.authenticated) {
    await onLoginSuccess();
    return;
  }
  const state = view.state || '';
  if (state === 'failed' || state === 'expired' || state === 'cancelled' || state === 'idle') {
    app.login.active = false;
    stopLoginPolling();
    if (app.overview) updateLoginView(app.overview);
    $('login-hint').textContent = view.message || '二维码已失效，请重新获取';
    return;
  }
  const hintMap = {
    starting: '正在生成二维码…',
    queued: '排队中…',
    running: '正在准备登录…',
    awaiting_scan: '等待扫码…',
    awaiting_approval: '已扫码，请在手机确认登录',
  };
  $('login-hint').textContent = view.message || hintMap[state] || '等待中…';

  if (view.qrGeneration && view.qrGeneration !== app.login.generation) {
    const qr = await call('fetch_qr');
    if (qr.ok && qr.data) {
      $('qr-img').src = qr.data;
      app.login.generation = view.qrGeneration;
      if (state === 'awaiting_scan') {
        $('login-hint').textContent = '二维码已刷新，请扫码';
      }
    }
  }
}

async function onLoginSuccess() {
  app.login.active = false;
  stopLoginPolling();
  appendLog('微信登录成功');
  toast('微信登录成功', 'ok');
  await refreshOverview();
  if (app.overview && app.overview.authenticated && !app.overview.botRunning) {
    const res = await call('start_bot');
    if (res.ok) {
      await refreshOverview();
    } else {
      appendLog('机器人未自动启动：' + res.error);
    }
  }
  refreshGroups();
}

$('btn-start-login').addEventListener('click', async () => {
  const btn = $('btn-start-login');
  btn.disabled = true;
  btn.textContent = '生成中…';
  const res = await call('start_login');
  btn.disabled = false;
  btn.textContent = '获取二维码';
  if (!res.ok) {
    toast('获取二维码失败：' + res.error, 'err');
    return;
  }
  const view = res.data;
  if (view.authenticated) {
    await onLoginSuccess();
    return;
  }
  app.login.active = true;
  app.login.generation = -1;
  if (app.overview) updateLoginView(app.overview);
  $('login-hint').textContent = view.message || '等待扫码…';
  if (view.qrDataUrl) {
    $('qr-img').src = view.qrDataUrl;
    app.login.generation = view.qrGeneration;
  }
  startLoginPolling();
});

$('btn-confirm-login').addEventListener('click', async () => {
  const res = await call('confirm_login');
  if (!res.ok) {
    $('login-hint').textContent = '查询失败：' + res.error;
    return;
  }
  if (res.data.authenticated) {
    await applyLoginView(res.data);
  } else {
    $('login-hint').textContent = res.data.message || '请先在手机确认登录';
  }
});

$('btn-refresh-qr').addEventListener('click', async () => {
  const res = await call('fetch_qr');
  if (res.ok && res.data) {
    $('qr-img').src = res.data;
    $('login-hint').textContent = '二维码已刷新';
  } else {
    $('login-hint').textContent = res.ok ? '暂未取到二维码，请稍后重试' : res.error;
  }
});

$('btn-logout').addEventListener('click', async () => {
  if (!window.confirm('确定退出当前微信登录吗？')) return;
  await call('stop_bot');
  const res = await call('logout');
  if (!res.ok) toast('退出失败：' + res.error, 'err');
  else toast('已退出登录');
  app.login.active = false;
  await refreshOverview();
});

// ---------------------------------------------------------------------------
// 规则通用逻辑
// ---------------------------------------------------------------------------

function isApiRule(rule) {
  return rule.action === 'api';
}

function replyTypeOf(rule) {
  if (isApiRule(rule)) return 'api';
  const t = (rule.replyType || 'text').trim();
  return REPLY_TYPE_LABEL[t] ? t : 'text';
}

function defaultApi() {
  return { url: '', method: 'GET', body: '', resultPath: '', timeoutSecs: 8, fallback: '' };
}

function defaultLink() {
  return { url: '', title: '', description: '', thumbnailUrl: '' };
}

function defaultForward() {
  return { alias: '' };
}

async function loadRules() {
  const res = await call('get_rules');
  if (!res.ok) return;
  app.rules = Array.isArray(res.data) ? res.data : [];
  renderRules();
}

function renderRules() {
  renderTasks();
  renderStaticRules();
  renderApiRules();
  renderSchedules();
  updateBadgesAndStats();
}

function splitKeywords(raw) {
  return raw
    .split(/[,，\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);
}

async function persistRules() {
  return await call('save_rules', { rules: app.rules });
}

function groupName(id) {
  const g = (app.groups || []).find((x) => x.id === id);
  return g ? g.name : id;
}

function scopeText(rule) {
  const gs = rule.groups || [];
  if (!gs.length) return '';
  return '仅群：' + gs.map(groupName).join('、');
}

function ruleSummary(rule) {
  if (isApiRule(rule)) {
    const api = rule.api || defaultApi();
    const parts = [`${api.method || 'GET'} ${api.url || ''}`];
    parts.push(api.resultPath ? `字段 ${api.resultPath}` : '整段响应');
    if (api.fallback) parts.push(`兜底：${api.fallback}`);
    return parts.join(' · ');
  }
  const type = replyTypeOf(rule);
  if (type === 'image') {
    const sources = (rule.media && rule.media.source ? rule.media.source : '')
      .split('\n')
      .map((s) => s.trim())
      .filter(Boolean);
    if (!sources.length) return '（未填写文件）';
    if (sources.length > 1) return `${sources[0]} 等 ${sources.length} 张`;
    return sources[0];
  }
  if (type === 'link') {
    const l = rule.link || defaultLink();
    return `「${l.title || ''}」${l.url || ''}`;
  }
  if (type === 'card') {
    const id = (rule.card && rule.card.contactId) || '';
    return id === 'self' ? '机器人名片（self）' : `名片 ${id}`;
  }
  if (type === 'forward') {
    const f = rule.forward || defaultForward();
    return f.alias ? `素材「${f.alias}」` : '（未填素材）';
  }
  return rule.reply || '';
}

function typeChip(rule) {
  const type = replyTypeOf(rule);
  const chip = document.createElement('span');
  chip.className = 'type-chip ' + type;
  chip.textContent = REPLY_TYPE_LABEL[type] || '文本';
  return chip;
}

function keywordLine(rule) {
  const kw = document.createElement('div');
  kw.className = 'rule-kw';
  for (const k of rule.keywords || []) {
    const chip = document.createElement('span');
    chip.className = 'kw-chip';
    chip.textContent = k;
    kw.appendChild(chip);
  }
  return kw;
}

async function moveRuleInSubset(ruleId, direction, subsetFilter) {
  const indices = [];
  app.rules.forEach((r, idx) => {
    if (subsetFilter(r)) indices.push(idx);
  });
  const pos = indices.findIndex((idx) => app.rules[idx].id === ruleId);
  const targetPos = pos + direction;
  if (pos < 0 || targetPos < 0 || targetPos >= indices.length) return;
  const a = indices[pos];
  const b = indices[targetPos];
  const next = app.rules.slice();
  const tmp = next[a];
  next[a] = next[b];
  next[b] = tmp;
  const res = await call('save_rules', { rules: next });
  if (!res.ok) {
    toast('调整顺序失败：' + res.error, 'err');
    return;
  }
  app.rules = res.data;
  renderRules();
}

function buildRuleItem(rule, buildMain, opts = {}) {
  const li = document.createElement('li');
  li.className = 'rule-item' + (rule.enabled ? '' : ' disabled');

  const sw = document.createElement('label');
  sw.className = 'switch';
  const cb = document.createElement('input');
  cb.type = 'checkbox';
  cb.checked = !!rule.enabled;
  cb.addEventListener('change', async () => {
    rule.enabled = cb.checked;
    const res = await persistRules();
    if (res.ok) app.rules = res.data;
    renderRules();
    toast(rule.enabled ? '规则已开启' : '规则已暂停');
  });
  const slider = document.createElement('span');
  slider.className = 'slider';
  sw.appendChild(cb);
  sw.appendChild(slider);
  li.appendChild(sw);

  const main = document.createElement('div');
  main.className = 'rule-main';
  buildMain(main, rule);
  li.appendChild(main);

  const actions = document.createElement('div');
  actions.className = 'rule-actions';

  if (opts.onMove) {
    const up = document.createElement('button');
    up.className = 'btn ghost icon-btn';
    up.textContent = '↑';
    up.title = '上移（提高匹配优先级）';
    up.disabled = !!opts.isFirst;
    up.addEventListener('click', () => opts.onMove(-1));
    actions.appendChild(up);

    const down = document.createElement('button');
    down.className = 'btn ghost icon-btn';
    down.textContent = '↓';
    down.title = '下移';
    down.disabled = !!opts.isLast;
    down.addEventListener('click', () => opts.onMove(1));
    actions.appendChild(down);
  }

  if (opts.onEdit) {
    const edit = document.createElement('button');
    edit.className = 'btn ghost small';
    edit.textContent = '编辑';
    edit.addEventListener('click', () => opts.onEdit(rule));
    actions.appendChild(edit);
  }

  const later = document.createElement('button');
  later.className = 'btn secondary small';
  later.textContent = '⏰';
  later.title = '定时发送';
  later.addEventListener('click', () => {
    const label = rule.builtin
      ? `${rule.title || '内置任务'}「${(rule.keywords || []).join(' / ')}」`
      : `关键词「${(rule.keywords || []).join(' / ')}」`;
    openScheduleModal({ kind: 'rule', rule: rule.id, title: label });
  });
  actions.appendChild(later);

  const del = document.createElement('button');
  del.className = 'btn danger small';
  del.textContent = '删除';
  del.addEventListener('click', async () => {
    if (!window.confirm(`确定删除规则「${(rule.keywords || []).join('、')}」吗？`)) return;
    if (app.editing.staticId === rule.id) cancelStaticEdit();
    if (app.editing.apiId === rule.id) cancelApiEdit();
    app.rules = app.rules.filter((r) => r.id !== rule.id);
    const res = await persistRules();
    if (res.ok) app.rules = res.data;
    renderRules();
    toast('已删除规则');
  });
  actions.appendChild(del);

  li.appendChild(actions);
  return li;
}

// ---------------------------------------------------------------------------
// 占位符快捷插入
// ---------------------------------------------------------------------------

function insertAtCursor(el, text) {
  if (!el) return;
  const start = el.selectionStart ?? el.value.length;
  const end = el.selectionEnd ?? el.value.length;
  el.value = el.value.slice(0, start) + text + el.value.slice(end);
  const nextPos = start + text.length;
  el.focus();
  if (typeof el.setSelectionRange === 'function') {
    el.setSelectionRange(nextPos, nextPos);
  }
}

for (const id of ['static-reply', 'static-media-source', 'static-link-url', 'static-link-title', 'static-link-desc', 'static-card-id', 'static-fwd-alias']) {
  const el = $(id);
  if (el) el.addEventListener('focus', () => { app.lastField.static = el; });
}
for (const id of ['api-url', 'api-body', 'api-fallback']) {
  const el = $(id);
  if (el) el.addEventListener('focus', () => { app.lastField.api = el; });
}

document.addEventListener('click', (event) => {
  const chip = event.target.closest('.ph-bar .ph-chip');
  if (!chip) return;
  const bar = chip.closest('.ph-bar');
  const scope = bar ? bar.dataset.target : '';
  const ph = chip.dataset.ph || '';
  if (!ph) return;
  if (scope === 'static') {
    const type = $('static-type').value;
    const fallbackMap = {
      text: $('static-reply'),
      image: $('static-media-source'),
      link: $('static-link-url'),
      card: $('static-card-id'),
      forward: $('static-fwd-alias'),
    };
    const target = (app.lastField.static && !app.lastField.static.closest('.hidden'))
      ? app.lastField.static
      : fallbackMap[type];
    insertAtCursor(target, ph);
  } else if (scope === 'api') {
    const target = (app.lastField.api && !app.lastField.api.closest('.hidden'))
      ? app.lastField.api
      : $('api-url');
    insertAtCursor(target, ph);
  }
});

// ---------------------------------------------------------------------------
// 任务表（内置任务）
// ---------------------------------------------------------------------------

function renderTasks() {
  const tbody = $('tasks-tbody');
  if (!tbody) return;
  tbody.innerHTML = '';
  const rules = (app.rules || []).filter((r) => r.builtin);
  if (!rules.length) {
    const tr = document.createElement('tr');
    const td = document.createElement('td');
    td.colSpan = 5;
    td.className = 'muted';
    td.textContent = '暂无内置任务，可点右上角「恢复默认」';
    tr.appendChild(td);
    tbody.appendChild(tr);
  }
  for (const rule of rules) {
    const tr = document.createElement('tr');
    if (!rule.enabled) tr.className = 'off';

    const tdName = document.createElement('td');
    tdName.className = 't-name';
    const badge = document.createElement('span');
    badge.className = 'badge-builtin';
    badge.textContent = '内置';
    tdName.appendChild(badge);
    tdName.appendChild(document.createTextNode(rule.title || '内置任务'));
    tr.appendChild(tdName);

    const tdKw = document.createElement('td');
    tdKw.className = 't-kw';
    tdKw.appendChild(keywordLine(rule));
    tr.appendChild(tdKw);

    const tdType = document.createElement('td');
    tdType.appendChild(typeChip(rule));
    tr.appendChild(tdType);

    const tdContent = document.createElement('td');
    tdContent.className = 't-content';
    tdContent.textContent = ruleSummary(rule);
    tr.appendChild(tdContent);

    const tdSwitch = document.createElement('td');
    tdSwitch.className = 't-switch';
    const sw = document.createElement('label');
    sw.className = 'switch';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = !!rule.enabled;
    cb.addEventListener('change', async () => {
      rule.enabled = cb.checked;
      const res = await persistRules();
      if (res.ok) app.rules = res.data;
      renderRules();
    });
    const slider = document.createElement('span');
    slider.className = 'slider';
    sw.appendChild(cb);
    sw.appendChild(slider);
    tdSwitch.appendChild(sw);

    const later = document.createElement('button');
    later.className = 'btn secondary small';
    later.textContent = '⏰';
    later.title = '定时发送';
    later.addEventListener('click', () => {
      openScheduleModal({
        kind: 'rule',
        rule: rule.id,
        title: `${rule.title || '内置任务'}「${(rule.keywords || []).join(' / ')}」`,
      });
    });
    tdSwitch.appendChild(later);
    tr.appendChild(tdSwitch);
    tbody.appendChild(tr);
  }

  const enabledCount = rules.filter((r) => r.enabled).length;
  $('tasks-summary').textContent = `共 ${rules.length} 条内置任务，已开启 ${enabledCount} 条。`;
}

$('btn-reset-builtin').addEventListener('click', async () => {
  if (!window.confirm('确定恢复默认内置任务吗？自定义规则不受影响。')) return;
  const res = await call('reset_builtin_rules');
  if (!res.ok) {
    toast('恢复失败：' + res.error, 'err');
    return;
  }
  app.rules = res.data;
  renderRules();
  toast('已恢复默认内置任务', 'ok');
});

// ---------------------------------------------------------------------------
// 素材
// ---------------------------------------------------------------------------

async function loadMaterials() {
  const res = await call('get_materials');
  if (!res.ok) return;
  app.materials = Array.isArray(res.data) ? res.data : [];
  renderMaterials();
}

function formatSavedAt(secs) {
  if (!secs) return '';
  const d = new Date(secs * 1000);
  const pad = (n) => String(n).padStart(2, '0');
  return `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function renderMaterials() {
  const list = $('material-list');
  if (!list) return;
  list.innerHTML = '';
  const items = app.materials || [];
  $('material-empty').classList.toggle('hidden', items.length > 0);
  $('material-count').textContent = `${items.length} 个`;

  for (const m of items) {
    const li = document.createElement('li');
    li.className = 'rule-item';

    const main = document.createElement('div');
    main.className = 'rule-main';

    const kw = document.createElement('div');
    kw.className = 'rule-kw';
    const chip = document.createElement('span');
    chip.className = 'kw-chip';
    chip.textContent = m.alias || '';
    kw.appendChild(chip);
    const fchip = document.createElement('span');
    fchip.className = 'type-chip forward';
    fchip.textContent = m.count ? `${m.count} 条记录` : '聊天记录';
    kw.appendChild(fchip);
    main.appendChild(kw);

    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    const parts = [];
    if (m.savedAt) parts.push(formatSavedAt(m.savedAt));
    if (m.title) parts.push(m.title);
    if (m.preview) parts.push(m.preview);
    meta.textContent = parts.join(' · ') || '（无预览）';
    main.appendChild(meta);

    li.appendChild(main);

    const actions = document.createElement('div');
    actions.className = 'rule-actions';

    const later = document.createElement('button');
    later.className = 'btn secondary small';
    later.textContent = '⏰';
    later.title = '定时转发';
    later.addEventListener('click', () => {
      openScheduleModal({ kind: 'forward', alias: m.alias, title: `素材「${m.alias}」` });
    });
    actions.appendChild(later);

    const del = document.createElement('button');
    del.className = 'btn danger small';
    del.textContent = '删除';
    del.addEventListener('click', async () => {
      if (!window.confirm(`确定删除素材「${m.alias}」吗？`)) return;
      const res = await call('delete_material', { alias: m.alias });
      if (!res.ok) {
        toast('删除失败：' + res.error, 'err');
        return;
      }
      app.materials = Array.isArray(res.data) ? res.data : [];
      renderMaterials();
      toast('已删除素材');
    });
    actions.appendChild(del);

    li.appendChild(actions);
    list.appendChild(li);
  }
}

// ---------------------------------------------------------------------------
// 固定回复（仅自定义规则；支持编辑与排序）
// ---------------------------------------------------------------------------

function isCustomStatic(r) {
  return !isApiRule(r) && !r.builtin;
}

function renderStaticRules() {
  const list = $('static-list');
  if (!list) return;
  list.innerHTML = '';
  const allStatics = app.rules.filter(isCustomStatic);
  const q = app.filters.static.trim().toLowerCase();
  const filtered = q
    ? allStatics.filter((r) => {
        const text = `${(r.keywords || []).join(' ')} ${ruleSummary(r)}`.toLowerCase();
        return text.includes(q);
      })
    : allStatics;

  $('static-empty').classList.toggle('hidden', filtered.length > 0);
  $('static-empty').textContent = allStatics.length
    ? '没有匹配的规则。'
    : '还没有自定义规则，在上方添加一条试试。';
  $('static-count').textContent = q ? `${filtered.length}/${allStatics.length} 条` : `${allStatics.length} 条`;

  filtered.forEach((rule, i) => {
    const li = buildRuleItem(
      rule,
      (main) => {
        main.appendChild(keywordLine(rule));
        const meta = document.createElement('div');
        meta.className = 'rule-meta';
        meta.appendChild(typeChip(rule));
        const scope = scopeText(rule);
        const extras = [];
        if (rule.cooldownSecs > 0) extras.push(`冷却${rule.cooldownSecs}s`);
        if (rule.replyChance && rule.replyChance < 100) extras.push(`概率${rule.replyChance}%`);
        meta.appendChild(
          document.createTextNode(
            `${MATCH_LABEL[rule.match] || rule.match} · ${ruleSummary(rule)}${scope ? ' · ' + scope : ''}${extras.length ? ' · ' + extras.join(' · ') : ''}`,
          ),
        );
        main.appendChild(meta);
      },
      {
        isFirst: !!q || i === 0,
        isLast: !!q || i === filtered.length - 1,
        onMove: (dir) => moveRuleInSubset(rule.id, dir, isCustomStatic),
        onEdit: startStaticEdit,
      },
    );
    list.appendChild(li);
  });
}

function syncStaticFormType() {
  const type = $('static-type').value;
  const isMedia = type === 'image';
  $('static-reply-text').classList.toggle('hidden', type !== 'text');
  $('static-reply-media').classList.toggle('hidden', !isMedia);
  $('static-reply-link').classList.toggle('hidden', type !== 'link');
  $('static-reply-card').classList.toggle('hidden', type !== 'card');
  $('static-reply-forward').classList.toggle('hidden', type !== 'forward');
  if (isMedia) {
    const cfg = MEDIA_CFG[type];
    $('static-media-label').textContent = cfg.label;
    $('static-media-source').placeholder = cfg.placeholder;
  }
  $('static-pick-hint').textContent = '';
  $('static-error').textContent = '';
}

function clearStaticForm() {
  $('static-keywords').value = '';
  $('static-match').value = 'contains';
  $('static-type').value = 'text';
  $('static-cooldown').value = '0';
  $('static-chance').value = '100';
  $('static-reply').value = '';
  $('static-media-source').value = '';
  $('static-link-url').value = '';
  $('static-link-title').value = '';
  $('static-link-desc').value = '';
  $('static-link-thumb').value = '';
  $('static-card-id').value = '';
  $('static-fwd-alias').value = '';
  $('static-pick-hint').textContent = '';
  $('static-error').textContent = '';
  app.formGroups.static.clear();
  syncStaticFormType();
  renderGroupPickers();
}

function startStaticEdit(rule) {
  app.editing.staticId = rule.id;
  $('static-form-card').classList.add('editing');
  $('static-form-title').textContent = '编辑固定回复';
  $('static-edit-cancel').classList.remove('hidden');
  $('static-submit-btn').textContent = '保存修改';

  $('static-keywords').value = (rule.keywords || []).join(', ');
  $('static-match').value = rule.match || 'contains';
  $('static-type').value = replyTypeOf(rule);
  $('static-cooldown').value = String(rule.cooldownSecs || 0);
  $('static-chance').value = String(rule.replyChance || 100);
  syncStaticFormType();

  $('static-reply').value = rule.reply || '';
  $('static-media-source').value = (rule.media && rule.media.source) || '';
  const l = rule.link || defaultLink();
  $('static-link-url').value = l.url || '';
  $('static-link-title').value = l.title || '';
  $('static-link-desc').value = l.description || '';
  $('static-link-thumb').value = l.thumbnailUrl || '';
  $('static-card-id').value = (rule.card && rule.card.contactId) || '';
  $('static-fwd-alias').value = (rule.forward && rule.forward.alias) || '';

  app.formGroups.static = new Set(rule.groups || []);
  renderGroupPickers();
  $('static-form-card').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}

function cancelStaticEdit() {
  app.editing.staticId = null;
  $('static-form-card').classList.remove('editing');
  $('static-form-title').textContent = '添加固定回复';
  $('static-edit-cancel').classList.add('hidden');
  $('static-submit-btn').textContent = '＋ 添加规则';
  clearStaticForm();
}

$('static-edit-cancel').addEventListener('click', cancelStaticEdit);
$('static-type').addEventListener('change', syncStaticFormType);
syncStaticFormType();

$('static-search').addEventListener('input', (e) => {
  app.filters.static = e.target.value || '';
  renderStaticRules();
});

async function pickFile(cfg) {
  try {
    const res = await invoke('plugin:dialog|open', {
      options: {
        multiple: false,
        directory: false,
        title: '选择' + cfg.accept + '文件',
        filters: [{ name: cfg.accept, extensions: cfg.extensions }],
      },
    });
    if (!res) return '';
    if (Array.isArray(res)) return res[0] || '';
    if (typeof res === 'string') return res;
    if (typeof res === 'object') return res.path || res.value || '';
    return '';
  } catch (err) {
    return '';
  }
}

$('static-pick').addEventListener('click', async () => {
  const type = $('static-type').value;
  const cfg = MEDIA_CFG[type];
  if (!cfg) return;
  const picked = await pickFile(cfg);
  if (!picked) {
    $('static-pick-hint').textContent = '未选择文件，可直接粘贴路径或链接';
    return;
  }
  const box = $('static-media-source');
  const cur = box.value.trim();
  box.value = cur ? cur + '\n' + picked : picked;
  $('static-pick-hint').textContent = '已添加：' + picked;
});

$('static-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const rawKeywords = $('static-keywords').value.trim();
  const type = $('static-type').value;
  if (!rawKeywords) {
    $('static-error').textContent = '请填写关键词';
    return;
  }
  const editId = app.editing.staticId;
  const existing = editId ? app.rules.find((r) => r.id === editId) : null;

  const rule = {
    id: existing ? existing.id : '',
    enabled: existing ? !!existing.enabled : true,
    action: 'static',
    match: $('static-match').value,
    keywords: splitKeywords(rawKeywords),
    groups: Array.from(app.formGroups.static),
    replyType: type,
    reply: '',
    media: { source: '' },
    link: defaultLink(),
    card: { contactId: '' },
    forward: defaultForward(),
    api: defaultApi(),
    builtin: false,
    title: '',
    cooldownSecs: Math.max(0, parseInt($('static-cooldown').value, 10) || 0),
    replyChance: Math.min(100, Math.max(1, parseInt($('static-chance').value, 10) || 100)),
  };

  if (type === 'text') {
    rule.reply = $('static-reply').value.trim();
    if (!rule.reply) {
      $('static-error').textContent = '请填写回复内容';
      return;
    }
  } else if (type === 'image') {
    rule.media.source = $('static-media-source').value.trim();
    if (!rule.media.source) {
      $('static-error').textContent = '请填写图片路径或链接';
      return;
    }
  } else if (type === 'link') {
    rule.link = {
      url: $('static-link-url').value.trim(),
      title: $('static-link-title').value.trim(),
      description: $('static-link-desc').value.trim(),
      thumbnailUrl: $('static-link-thumb').value.trim(),
    };
    if (!rule.link.url) {
      $('static-error').textContent = '请填写链接地址';
      return;
    }
    if (!rule.link.title) {
      $('static-error').textContent = '请填写卡片标题';
      return;
    }
  } else if (type === 'card') {
    rule.card.contactId = $('static-card-id').value.trim();
    if (!rule.card.contactId) {
      $('static-error').textContent = '请填写联系人 ID（self 表示机器人自己）';
      return;
    }
  } else if (type === 'forward') {
    rule.forward = { alias: $('static-fwd-alias').value.trim() };
    if (!rule.forward.alias) {
      $('static-error').textContent = '请填写素材名称';
      return;
    }
  }

  const nextRules = existing
    ? app.rules.map((r) => (r.id === existing.id ? rule : r))
    : app.rules.concat([rule]);

  const res = await call('save_rules', { rules: nextRules });
  if (!res.ok) {
    $('static-error').textContent = '保存失败：' + res.error;
    return;
  }
  app.rules = res.data;
  if (existing) {
    cancelStaticEdit();
    toast('已保存修改', 'ok');
  } else {
    clearStaticForm();
    toast('已添加固定回复', 'ok');
  }
  renderRules();
  refreshOverview();
});

// ---------------------------------------------------------------------------
// 接口回复（支持编辑、排序、显隐 POST 请求体、一键测试）
// ---------------------------------------------------------------------------

function syncApiMethod() {
  const isPost = $('api-method').value === 'POST';
  $('api-body-field').classList.toggle('hidden', !isPost);
}
$('api-method').addEventListener('change', syncApiMethod);
syncApiMethod();

function renderApiRules() {
  const list = $('api-list');
  if (!list) return;
  list.innerHTML = '';
  const allApis = app.rules.filter(isApiRule);
  const q = app.filters.api.trim().toLowerCase();
  const filtered = q
    ? allApis.filter((r) => {
        const text = `${(r.keywords || []).join(' ')} ${ruleSummary(r)}`.toLowerCase();
        return text.includes(q);
      })
    : allApis;

  $('api-empty').classList.toggle('hidden', filtered.length > 0);
  $('api-empty').textContent = allApis.length ? '没有匹配的接口规则。' : '还没有接口回复规则。';
  $('api-count').textContent = q ? `${filtered.length}/${allApis.length} 条` : `${allApis.length} 条`;

  filtered.forEach((rule, i) => {
    const api = rule.api || defaultApi();
    const li = buildRuleItem(
      rule,
      (main) => {
        main.appendChild(keywordLine(rule));
        const meta1 = document.createElement('div');
        meta1.className = 'rule-meta';
        const method = document.createElement('span');
        method.className = 'method-chip' + (api.method === 'POST' ? ' post' : '');
        method.textContent = api.method || 'GET';
        meta1.appendChild(method);
        meta1.appendChild(document.createTextNode(api.url || ''));
        main.appendChild(meta1);

        const meta2 = document.createElement('div');
        meta2.className = 'rule-meta';
        const parts = [MATCH_LABEL[rule.match] || rule.match];
        parts.push(api.resultPath ? `字段 ${api.resultPath}` : '整段响应');
        if (api.fallback) parts.push(`兜底：${api.fallback}`);
        const scope = scopeText(rule);
        if (scope) parts.push(scope);
        if (rule.cooldownSecs > 0) parts.push(`冷却${rule.cooldownSecs}s`);
        if (rule.replyChance && rule.replyChance < 100) parts.push(`概率${rule.replyChance}%`);
        meta2.textContent = parts.join(' · ');
        main.appendChild(meta2);
      },
      {
        isFirst: !!q || i === 0,
        isLast: !!q || i === filtered.length - 1,
        onMove: (dir) => moveRuleInSubset(rule.id, dir, isApiRule),
        onEdit: startApiEdit,
      },
    );
    list.appendChild(li);
  });
}

function clearApiForm() {
  $('api-keywords').value = '';
  $('api-match').value = 'contains';
  $('api-method').value = 'GET';
  $('api-timeout').value = '8';
  $('api-cooldown').value = '0';
  $('api-chance').value = '100';
  $('api-url').value = '';
  $('api-body').value = '';
  $('api-result-path').value = '';
  $('api-fallback').value = '';
  $('api-error').textContent = '';
  $('api-test-result').classList.add('hidden');
  $('api-test-result').textContent = '';
  app.formGroups.api.clear();
  syncApiMethod();
  renderGroupPickers();
}

function startApiEdit(rule) {
  const api = rule.api || defaultApi();
  app.editing.apiId = rule.id;
  $('api-form-card').classList.add('editing');
  $('api-form-title').textContent = '编辑接口回复';
  $('api-edit-cancel').classList.remove('hidden');
  $('api-submit-btn').textContent = '保存修改';

  $('api-keywords').value = (rule.keywords || []).join(', ');
  $('api-match').value = rule.match || 'contains';
  $('api-method').value = api.method || 'GET';
  $('api-timeout').value = String(api.timeoutSecs || 8);
  $('api-cooldown').value = String(rule.cooldownSecs || 0);
  $('api-chance').value = String(rule.replyChance || 100);
  $('api-url').value = api.url || '';
  $('api-body').value = api.body || '';
  $('api-result-path').value = api.resultPath || '';
  $('api-fallback').value = api.fallback || '';
  $('api-test-result').classList.add('hidden');
  app.formGroups.api = new Set(rule.groups || []);
  syncApiMethod();
  renderGroupPickers();
  $('api-form-card').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}

function cancelApiEdit() {
  app.editing.apiId = null;
  $('api-form-card').classList.remove('editing');
  $('api-form-title').textContent = '添加接口回复';
  $('api-edit-cancel').classList.add('hidden');
  $('api-submit-btn').textContent = '＋ 添加规则';
  clearApiForm();
}

$('api-edit-cancel').addEventListener('click', cancelApiEdit);
$('api-search').addEventListener('input', (e) => {
  app.filters.api = e.target.value || '';
  renderApiRules();
});

function readApiFormConfig() {
  const timeout = parseInt($('api-timeout').value, 10);
  return {
    url: $('api-url').value.trim(),
    method: $('api-method').value,
    body: $('api-body').value,
    resultPath: $('api-result-path').value.trim(),
    timeoutSecs: Number.isFinite(timeout) && timeout > 0 ? timeout : 8,
    fallback: $('api-fallback').value.trim(),
  };
}

$('api-test-btn').addEventListener('click', async () => {
  const api = readApiFormConfig();
  const box = $('api-test-result');
  if (!api.url) {
    $('api-error').textContent = '请先填写接口地址';
    return;
  }
  $('api-error').textContent = '';
  box.className = 'test-result';
  box.textContent = '请求中…';
  box.classList.remove('hidden');

  const kws = splitKeywords($('api-keywords').value.trim());
  const keyword = kws[0] || '测试';
  const res = await call('test_api_rule', { api, sample: keyword, keyword });
  if (!res.ok) {
    box.className = 'test-result err';
    box.textContent = '测试失败：' + res.error;
  } else {
    box.className = 'test-result ok';
    box.textContent = '返回预览：\n' + res.data;
  }
});

$('api-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const rawKeywords = $('api-keywords').value.trim();
  const api = readApiFormConfig();
  if (!rawKeywords) {
    $('api-error').textContent = '请填写关键词';
    return;
  }
  if (!api.url) {
    $('api-error').textContent = '请填写接口地址';
    return;
  }
  const editId = app.editing.apiId;
  const existing = editId ? app.rules.find((r) => r.id === editId) : null;

  const rule = {
    id: existing ? existing.id : '',
    enabled: existing ? !!existing.enabled : true,
    action: 'api',
    match: $('api-match').value,
    keywords: splitKeywords(rawKeywords),
    groups: Array.from(app.formGroups.api),
    replyType: 'text',
    reply: '',
    media: { source: '' },
    link: defaultLink(),
    card: { contactId: '' },
    forward: defaultForward(),
    api,
    builtin: false,
    title: '',
    cooldownSecs: Math.max(0, parseInt($('api-cooldown').value, 10) || 0),
    replyChance: Math.min(100, Math.max(1, parseInt($('api-chance').value, 10) || 100)),
  };

  const nextRules = existing
    ? app.rules.map((r) => (r.id === existing.id ? rule : r))
    : app.rules.concat([rule]);

  const res = await call('save_rules', { rules: nextRules });
  if (!res.ok) {
    $('api-error').textContent = '保存失败：' + res.error;
    return;
  }
  app.rules = res.data;
  if (existing) {
    cancelApiEdit();
    toast('已保存修改', 'ok');
  } else {
    clearApiForm();
    toast('已添加接口回复', 'ok');
  }
  renderRules();
  refreshOverview();
});

// ---------------------------------------------------------------------------
// 群聊管理
// ---------------------------------------------------------------------------

async function loadGroups() {
  const res = await call('get_groups');
  if (!res.ok) return;
  app.groups = Array.isArray(res.data) ? res.data : [];
  renderGroups();
  renderGroupPickers();
  renderRules();
}

function applyGroups(data) {
  if (!Array.isArray(data)) return;
  app.groups = data;
  renderGroups();
  renderGroupPickers();
  renderRules();
}

function renderGroups() {
  const list = $('group-list');
  if (!list) return;
  list.innerHTML = '';
  const groups = app.groups || [];
  const q = app.filters.group.trim().toLowerCase();
  const filtered = q
    ? groups.filter((g) => `${g.name || ''} ${g.id || ''}`.toLowerCase().includes(q))
    : groups;

  $('groups-empty').classList.toggle('hidden', filtered.length > 0);
  $('groups-empty').textContent = groups.length
    ? '没有匹配的群聊。'
    : '暂无群聊，请先登录后点击「刷新群列表」。';
  const enabledCount = groups.filter((g) => g.enabled).length;
  $('groups-summary').textContent = groups.length
    ? `共 ${groups.length} 个 · 已开启 ${enabledCount} 个`
    : '';

  for (const g of filtered) {
    const li = document.createElement('li');
    li.className = 'rule-item' + (g.enabled ? '' : ' disabled');

    const sw = document.createElement('label');
    sw.className = 'switch';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = !!g.enabled;
    cb.addEventListener('change', async () => {
      cb.disabled = true;
      const res = await call('set_group_enabled', { id: g.id, name: g.name, enabled: cb.checked });
      if (!res.ok) {
        cb.checked = !cb.checked;
        cb.disabled = false;
        $('groups-hint').textContent = '保存失败：' + res.error;
        return;
      }
      $('groups-hint').textContent = '';
      applyGroups(res.data);
    });
    const slider = document.createElement('span');
    slider.className = 'slider';
    sw.appendChild(cb);
    sw.appendChild(slider);
    li.appendChild(sw);

    const main = document.createElement('div');
    main.className = 'rule-main';
    const name = document.createElement('div');
    name.className = 'rule-kw';
    const chip = document.createElement('span');
    chip.className = 'kw-chip';
    chip.textContent = g.name || g.id;
    name.appendChild(chip);
    const pill = document.createElement('span');
    pill.className = 'pill ' + (g.enabled ? 'green' : 'gray');
    pill.textContent = g.enabled ? '已启用' : '未启用';
    name.appendChild(pill);
    main.appendChild(name);

    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    meta.textContent = g.id;
    main.appendChild(meta);
    li.appendChild(main);
    list.appendChild(li);
  }
  updateBadgesAndStats();
}

$('group-search').addEventListener('input', (e) => {
  app.filters.group = e.target.value || '';
  renderGroups();
});

async function refreshGroups() {
  const hint = $('groups-hint');
  const btn = $('btn-refresh-groups');
  if (!hint || !btn) return;
  hint.textContent = '正在同步群列表…';
  btn.disabled = true;
  const res = await call('refresh_groups');
  btn.disabled = false;
  if (!res.ok) {
    hint.textContent = '读取失败：' + res.error;
    return;
  }
  applyGroups(res.data);
  hint.textContent = app.groups.length
    ? `✓ 已同步 ${app.groups.length} 个群聊`
    : '未读到群聊，请确认微信已入群且登录正常';
}

async function setAllGroups(enabled) {
  if (enabled && !window.confirm('确定对全部群聊开启机器人吗？')) return;
  const res = await call('set_all_groups_enabled', { enabled });
  if (!res.ok) {
    $('groups-hint').textContent = '保存失败：' + res.error;
    return;
  }
  applyGroups(res.data);
  toast(enabled ? '已开启全部群聊' : '已关闭全部群聊');
}

$('btn-refresh-groups').addEventListener('click', refreshGroups);
$('btn-groups-all-on').addEventListener('click', () => setAllGroups(true));
$('btn-groups-all-off').addEventListener('click', () => setAllGroups(false));

function renderGroupPickers() {
  const cfgs = [
    ['static-groups', app.formGroups.static],
    ['api-groups', app.formGroups.api],
    ['schedule-groups', app.formGroups.schedule],
    ['ai-groups', app.formGroups.ai],
    ['welcome-groups', app.formGroups.welcome],
  ];
  const simSel = $('sim-group');
  if (simSel) {
    const prev = simSel.value;
    simSel.innerHTML = '<option value="">任意已启用群</option>';
    for (const g of app.groups || []) {
      const opt = document.createElement('option');
      opt.value = g.id;
      opt.textContent = (g.name || g.id) + (g.enabled ? '' : '（未启用）');
      simSel.appendChild(opt);
    }
    if (prev && Array.from(simSel.options).some((o) => o.value === prev)) {
      simSel.value = prev;
    }
  }
  for (const [boxId, selected] of cfgs) {
    const box = $(boxId);
    if (!box) continue;
    for (const id of Array.from(selected)) {
      if (!(app.groups || []).some((g) => g.id === id)) selected.delete(id);
    }
    box.innerHTML = '';
    if (!app.groups.length) {
      const empty = document.createElement('span');
      empty.className = 'muted';
      empty.textContent = '请先去「群聊」页刷新群列表';
      box.appendChild(empty);
      continue;
    }
    for (const g of app.groups) {
      const label = document.createElement('label');
      label.className = 'group-chip' + (selected.has(g.id) ? ' on' : '');
      const cb = document.createElement('input');
      cb.type = 'checkbox';
      cb.checked = selected.has(g.id);
      cb.addEventListener('change', () => {
        if (cb.checked) selected.add(g.id);
        else selected.delete(g.id);
        label.classList.toggle('on', cb.checked);
      });
      const span = document.createElement('span');
      span.textContent = g.name + (g.enabled ? '' : '（未启用）');
      label.appendChild(cb);
      label.appendChild(span);
      box.appendChild(label);
    }
  }
}

// ---------------------------------------------------------------------------
// 内置玩法（精简双栏卡片 + 分类筛选）
// ---------------------------------------------------------------------------

async function loadFeatures() {
  const res = await call('get_features');
  if (!res.ok) return;
  app.features = Array.isArray(res.data) ? res.data : [];
  renderFeatures();
}

function applyFeatures(data) {
  if (!Array.isArray(data)) return;
  app.features = data;
  renderFeatures();
}

function shortFeatureDesc(f) {
  const map = {
    weather: '支持今天及未来15天（如：晋江天气、明天泉州天气），支持和风/Open-Meteo。',
    hitokoto: '随机动漫/名言金句（hitokoto.cn）。',
    cat: '随机发送一张猫猫图。',
    dog: '随机发送一张狗狗图。',
    checkin: '每日签到记连续天数，发「签到排行」看群榜单。',
    fortune: '每天每人固定一条运势、幸运色与宜忌。',
    compliment: '随机发送一句彩虹屁夸奖。',
    answer: '输入问题翻看答案之书。',
    choose: '发「帮我选 A B C」或「吃什么」随机替你决定。',
    joke: '随机讲一个本地内置冷笑话。',
    hot: '实时拉取百度/头条热搜前 10 条。',
    moyu: '计算距离周末与下一个节假日的倒计时（本地计算）。',
    translate: '自动识别中英文并互译（如：翻译 hello）。',
  };
  return map[f.id] || f.desc || '';
}

function renderFeatureList(listId, items) {
  const list = $(listId);
  if (!list) return;
  list.innerHTML = '';
  if (!items.length) {
    const li = document.createElement('li');
    li.className = 'muted';
    li.textContent = '当前筛选下无内容';
    list.appendChild(li);
    return;
  }
  for (const f of items) {
    const li = document.createElement('li');
    li.className = 'feat-card' + (f.enabled ? ' on' : '');

    const top = document.createElement('div');
    top.className = 'feat-top';

    const emoji = document.createElement('div');
    emoji.className = 'feat-emoji';
    emoji.textContent = f.emoji || '✨';
    top.appendChild(emoji);

    const titleWrap = document.createElement('div');
    titleWrap.className = 'feat-title-wrap';
    const name = document.createElement('div');
    name.className = 'feat-name';
    name.appendChild(document.createTextNode(f.name || f.id));
    const badge = document.createElement('span');
    badge.className = 'feat-badge' + (f.online ? ' online' : '');
    badge.textContent = f.online ? '联网' : '本地';
    name.appendChild(badge);
    titleWrap.appendChild(name);
    top.appendChild(titleWrap);

    const sw = document.createElement('label');
    sw.className = 'switch';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = !!f.enabled;
    cb.addEventListener('change', async () => {
      cb.disabled = true;
      const res = await call('set_feature', { id: f.id, enabled: cb.checked });
      if (!res.ok) {
        cb.checked = !cb.checked;
        cb.disabled = false;
        $('features-hint').textContent = '保存失败：' + res.error;
        return;
      }
      applyFeatures(res.data);
    });
    const slider = document.createElement('span');
    slider.className = 'slider';
    sw.appendChild(cb);
    sw.appendChild(slider);
    top.appendChild(sw);
    li.appendChild(top);

    const desc = document.createElement('div');
    desc.className = 'feat-desc';
    desc.textContent = shortFeatureDesc(f);
    li.appendChild(desc);

    const kw = document.createElement('div');
    kw.className = 'feat-kw';
    for (const k of f.keywords || []) {
      const c = document.createElement('span');
      c.className = 'kw-chip';
      c.textContent = k;
      kw.appendChild(c);
    }
    li.appendChild(kw);

    list.appendChild(li);
  }
}

function renderFeatures() {
  const all = app.features || [];
  const mode = app.filters.feature;
  const byFilter = (arr) => (mode === 'on' ? arr.filter((f) => f.enabled) : arr);
  const tools = byFilter(all.filter((f) => f.category === 'tool'));
  const funs = byFilter(all.filter((f) => f.category === 'fun'));

  $('features-tool-card').classList.toggle('hidden', mode === 'fun' || (mode === 'on' && !tools.length));
  $('features-fun-card').classList.toggle('hidden', mode === 'tool' || (mode === 'on' && !funs.length));

  renderFeatureList('features-tool-list', tools);
  renderFeatureList('features-fun-list', funs);

  const allTools = all.filter((f) => f.category === 'tool');
  const allFuns = all.filter((f) => f.category === 'fun');
  $('features-tool-count').textContent = `${allTools.filter((f) => f.enabled).length}/${allTools.length} 已开启`;
  $('features-fun-count').textContent = `${allFuns.filter((f) => f.enabled).length}/${allFuns.length} 已开启`;

  const totalOn = all.filter((f) => f.enabled).length;
  $('features-hint').textContent = all.length ? `已开启 ${totalOn}/${all.length}` : '';
  updateBadgesAndStats();
}

$('features-filter').addEventListener('click', (event) => {
  const btn = event.target.closest('.seg-btn');
  if (!btn) return;
  app.filters.feature = btn.dataset.filter || 'all';
  for (const b of document.querySelectorAll('#features-filter .seg-btn')) {
    b.classList.toggle('active', b === btn);
  }
  renderFeatures();
});

async function setAllFeatures(enabled) {
  if (enabled && !window.confirm('确定开启全部内置玩法吗？')) return;
  const res = await call('set_all_features', { enabled });
  if (!res.ok) {
    $('features-hint').textContent = '保存失败：' + res.error;
    return;
  }
  applyFeatures(res.data);
  toast(enabled ? '已开启全部玩法' : '已关闭全部玩法');
}

$('btn-features-all-on').addEventListener('click', () => setAllFeatures(true));
$('btn-features-all-off').addEventListener('click', () => setAllFeatures(false));

// ---------------------------------------------------------------------------
// 定时发送
// ---------------------------------------------------------------------------

function pad2(n) {
  return String(n).padStart(2, '0');
}

function fmtDateTime(secs) {
  if (!secs) return '-';
  const d = new Date(secs * 1000);
  return `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())} ${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

function fmtRemain(secs) {
  const diff = secs - Math.floor(Date.now() / 1000);
  if (diff <= 0) return '即将发送';
  if (diff < 60) return `${diff} 秒后`;
  if (diff < 3600) return `${Math.round(diff / 60)} 分钟后`;
  if (diff < 86400) return `${(diff / 3600).toFixed(1).replace(/\.0$/, '')} 小时后`;
  return `${(diff / 86400).toFixed(1).replace(/\.0$/, '')} 天后`;
}

async function loadSchedules() {
  const res = await call('get_schedules');
  if (!res.ok) return;
  app.schedules = Array.isArray(res.data) ? res.data : [];
  renderSchedules();
}

const REPEAT_LABEL = { none: '', daily: '每天', weekdays: '工作日', weekly: '每周' };

function renderSchedules() {
  const list = $('schedule-list');
  if (!list) return;
  list.innerHTML = '';
  const items = app.schedules || [];
  const pending = items.filter((x) => !x.done).length;
  const doneCount = items.length - pending;
  $('schedules-empty').classList.toggle('hidden', items.length > 0);
  $('schedule-count').textContent = items.length ? `待发 ${pending} · 已处理 ${doneCount}` : '';
  $('btn-clear-done-schedules').classList.toggle('hidden', doneCount === 0);

  for (const s of items) {
    const li = document.createElement('li');
    li.className = 'rule-item' + (s.done || s.paused ? ' disabled' : '');

    const main = document.createElement('div');
    main.className = 'rule-main';

    const kw = document.createElement('div');
    kw.className = 'rule-kw';
    const chip = document.createElement('span');
    chip.className = 'kw-chip';
    chip.textContent = s.title || '定时发送';
    kw.appendChild(chip);
    const rule = s.kind === 'rule' ? (app.rules || []).find((r) => r.id === s.ruleId) : null;
    if (rule) {
      kw.appendChild(typeChip(rule));
    } else if (s.kind === 'forward') {
      const fchip = document.createElement('span');
      fchip.className = 'type-chip forward';
      fchip.textContent = '合并转发';
      kw.appendChild(fchip);
    } else if (s.kind === 'text') {
      const tchip = document.createElement('span');
      tchip.className = 'type-chip text';
      tchip.textContent = '直发文案';
      kw.appendChild(tchip);
    }
    const repLabel = REPEAT_LABEL[s.repeat || 'none'];
    if (repLabel) {
      const rchip = document.createElement('span');
      rchip.className = 'repeat-chip' + (s.paused ? ' paused' : '');
      rchip.textContent = s.paused ? `${repLabel} · 已暂停` : repLabel;
      kw.appendChild(rchip);
    }
    main.appendChild(kw);

    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    meta.textContent = `⏰ ${fmtDateTime(s.runAt)} · ${s.groups && s.groups.length ? s.groups.map(groupName).join('、') : '所有已启用群'}`;
    main.appendChild(meta);

    const status = document.createElement('div');
    status.className = 'rule-meta';
    const runInfo = s.runCount ? `（已执行 ${s.runCount} 次）` : '';
    if (!s.done) {
      if (s.paused) {
        status.textContent = `已暂停${runInfo}`;
      } else {
        status.textContent = `待发送 · ${fmtRemain(s.runAt)}${runInfo}${s.lastError ? ' · 上次失败：' + s.lastError : ''}`;
      }
    } else if (s.lastError) {
      status.textContent = `❌ 失败（${fmtDateTime(s.sentAt)}）：${s.lastError}`;
    } else {
      status.textContent = `✅ 已发送（${fmtDateTime(s.sentAt)}）`;
    }
    main.appendChild(status);
    li.appendChild(main);

    const actions = document.createElement('div');
    actions.className = 'rule-actions';

    if (!s.done) {
      const pauseBtn = document.createElement('button');
      pauseBtn.className = 'btn ghost small';
      pauseBtn.textContent = s.paused ? '恢复' : '暂停';
      pauseBtn.addEventListener('click', async () => {
        const res = await call('toggle_schedule_pause', { id: s.id, paused: !s.paused });
        if (!res.ok) {
          toast('操作失败：' + res.error, 'err');
          return;
        }
        app.schedules = Array.isArray(res.data) ? res.data : [];
        renderSchedules();
        toast(s.paused ? '已恢复定时任务' : '已暂停定时任务');
      });
      actions.appendChild(pauseBtn);
    }

    const del = document.createElement('button');
    del.className = 'btn danger small';
    del.textContent = '删除';
    del.addEventListener('click', async () => {
      const tip = s.done ? '确定删除这条记录吗？' : '确定取消这条定时任务吗？';
      if (!window.confirm(tip)) return;
      const res = await call('delete_schedule', { id: s.id });
      if (!res.ok) {
        $('schedules-hint').textContent = '删除失败：' + res.error;
        return;
      }
      app.schedules = Array.isArray(res.data) ? res.data : [];
      renderSchedules();
      toast('已删除定时任务');
    });
    actions.appendChild(del);
    li.appendChild(actions);
    list.appendChild(li);
  }
  updateBadgesAndStats();
}

$('btn-clear-done-schedules').addEventListener('click', async () => {
  const res = await call('clear_done_schedules');
  if (!res.ok) {
    toast('清理失败：' + res.error, 'err');
    return;
  }
  app.schedules = Array.isArray(res.data) ? res.data : [];
  renderSchedules();
  toast('已清理已处理记录');
});

function setScheduleDate(d) {
  $('schedule-date').value = `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
  $('schedule-time').value = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
}

$('schedule-modal').addEventListener('click', (event) => {
  const chip = event.target.closest('.quick-times .ph-chip');
  if (chip) {
    if (chip.dataset.mins) {
      const mins = parseInt(chip.dataset.mins, 10) || 10;
      setScheduleDate(new Date(Date.now() + mins * 60 * 1000));
    } else if (chip.dataset.preset === 'morning9') {
      const d = new Date(Date.now() + 86400 * 1000);
      d.setHours(9, 0, 0, 0);
      setScheduleDate(d);
    }
    return;
  }
  if (event.target === $('schedule-modal')) closeScheduleModal();
});

function openScheduleModal(target) {
  app.scheduleTarget = target;
  const isText = target.kind === 'text';
  $('schedule-modal-title').textContent = isText ? '＋ 新建定时消息' : '⏰ 定时发送';
  $('schedule-target-desc').textContent = isText ? '直接编写消息内容，到点自动发送。' : '内容：' + target.title;
  $('schedule-text-wrap').classList.toggle('hidden', !isText);
  $('schedule-text-input').value = '';
  $('schedule-repeat').value = 'none';
  setScheduleDate(new Date(Date.now() + 10 * 60 * 1000));
  app.formGroups.schedule.clear();
  const enabled = (app.groups || []).filter((g) => g.enabled).length;
  $('schedule-hint').textContent = enabled
    ? ''
    : '提示：尚未启用任何群聊，请先到「群聊」页开启至少一个群。';
  renderGroupPickers();
  $('schedule-modal').classList.remove('hidden');
}

$('btn-new-schedule').addEventListener('click', () => {
  openScheduleModal({ kind: 'text', title: '' });
});

function closeScheduleModal() {
  $('schedule-modal').classList.add('hidden');
  app.scheduleTarget = null;
}

$('schedule-close').addEventListener('click', closeScheduleModal);
$('schedule-cancel').addEventListener('click', closeScheduleModal);

$('schedule-save').addEventListener('click', async () => {
  const target = app.scheduleTarget;
  if (!target) return;
  const isText = target.kind === 'text';
  const text = isText ? $('schedule-text-input').value.trim() : '';
  if (isText && !text) {
    $('schedule-hint').textContent = '请填写消息内容';
    return;
  }
  const date = $('schedule-date').value;
  const time = $('schedule-time').value;
  if (!date || !time) {
    $('schedule-hint').textContent = '请选择日期和时间';
    return;
  }
  const ms = new Date(`${date}T${time}:00`).getTime();
  if (!Number.isFinite(ms)) {
    $('schedule-hint').textContent = '日期或时间格式不对';
    return;
  }
  const at = Math.floor(ms / 1000);
  if (at <= Math.floor(Date.now() / 1000) + 2) {
    $('schedule-hint').textContent = '定时时间需晚于当前时间';
    return;
  }
  const repeat = $('schedule-repeat').value || 'none';
  const btn = $('schedule-save');
  btn.disabled = true;
  const res = await call('create_schedule', {
    kind: target.kind,
    rule: target.rule || '',
    alias: target.alias || '',
    text,
    title: target.title || '',
    at,
    repeat,
    groups: Array.from(app.formGroups.schedule),
  });
  btn.disabled = false;
  if (!res.ok) {
    $('schedule-hint').textContent = '保存失败：' + res.error;
    return;
  }
  app.schedules = Array.isArray(res.data) ? res.data : [];
  closeScheduleModal();
  switchPage('schedules');
  renderSchedules();
  const repTip = REPEAT_LABEL[repeat] ? `（${REPEAT_LABEL[repeat]}）` : '';
  toast(`已定时：${fmtDateTime(at)}${repTip}`, 'ok');
});

// ---------------------------------------------------------------------------
// 机器人开关与日志
// ---------------------------------------------------------------------------

$('btn-bot-start').addEventListener('click', async () => {
  const res = await call('start_bot');
  if (!res.ok) {
    appendLog('启动失败：' + res.error);
    toast('启动失败：' + res.error, 'err');
    return;
  }
  toast('机器人已启动', 'ok');
  await refreshOverview();
});

$('btn-bot-stop').addEventListener('click', async () => {
  const res = await call('stop_bot');
  if (!res.ok) appendLog('停止失败：' + res.error);
  else toast('机器人已停止');
  await refreshOverview();
});

$('btn-clear-log').addEventListener('click', () => {
  $('log-box').innerHTML = '';
});

$('btn-copy-log').addEventListener('click', async () => {
  const lines = Array.from($('log-box').querySelectorAll('.log-line')).map((el) => el.textContent);
  if (!lines.length) {
    toast('暂无日志可复制');
    return;
  }
  try {
    await navigator.clipboard.writeText(lines.join('\n'));
    toast('已复制日志到剪贴板', 'ok');
  } catch {
    toast('复制失败', 'err');
  }
});

// ---------------------------------------------------------------------------
// 接口常用模板 / 规则导入导出 / 规则测试模拟器
// ---------------------------------------------------------------------------

const API_TEMPLATES = {
  express: {
    keywords: '^查快递\\s*(.+)',
    match: 'regex',
    method: 'GET',
    url: 'https://api.example.com/express?no={keyword}',
    body: '',
    resultPath: 'data.status',
    fallback: '未查到该单号，请替换成你的快递 API 地址与 Key',
    tip: '已填入查快递模板，请替换为你的快递 API 地址与 Key',
  },
  hot: {
    keywords: '头条热搜, 实时热点',
    match: 'contains',
    method: 'GET',
    url: 'https://www.toutiao.com/hot-event/hot-board/?origin=toutiao_pc',
    body: '',
    resultPath: 'data.0.Title',
    fallback: '热搜获取失败，请稍后重试',
    tip: '已填入头条热搜模板，可直接点击「测试请求」验证',
  },
  webhook: {
    keywords: '咨询, 工单',
    match: 'contains',
    method: 'POST',
    url: 'https://api.example.com/webhook',
    body: '{"text": "{text}", "sender": "{sender_name}", "group": "{group}"}',
    resultPath: 'reply',
    fallback: '已收到，请稍候',
    tip: '已填入 Webhook POST JSON 模板',
  },
  image: {
    keywords: '随机图, 来张图',
    match: 'contains',
    method: 'GET',
    url: 'https://api.example.com/image',
    body: '',
    resultPath: '',
    fallback: '图片接口暂不可用',
    tip: '返回 {"type":"image","url":"https://..."} 即可发送图片',
  },
};

$('api-tpl-bar').addEventListener('click', (event) => {
  const chip = event.target.closest('.tpl-chip');
  if (!chip) return;
  const tpl = API_TEMPLATES[chip.dataset.tpl];
  if (!tpl) return;
  $('api-keywords').value = tpl.keywords;
  $('api-match').value = tpl.match;
  $('api-method').value = tpl.method;
  $('api-url').value = tpl.url;
  $('api-body').value = tpl.body;
  $('api-result-path').value = tpl.resultPath;
  $('api-fallback').value = tpl.fallback;
  syncApiMethod();
  toast(tpl.tip);
});

$('btn-export-rules').addEventListener('click', async () => {
  const res = await call('export_rules_json');
  if (!res.ok) {
    toast('导出失败：' + res.error, 'err');
    return;
  }
  const blob = new Blob([res.data], { type: 'application/json;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = `wxbot-rules-${new Date().toISOString().slice(0, 10)}.json`;
  document.body.appendChild(a);
  a.click();
  a.remove();
  URL.revokeObjectURL(url);
  toast('已导出规则 JSON 文件', 'ok');
});

$('btn-import-rules').addEventListener('click', () => {
  $('import-rules-file').value = '';
  $('import-rules-file').click();
});

$('import-rules-file').addEventListener('change', async (event) => {
  const file = event.target.files && event.target.files[0];
  if (!file) return;
  const raw = await file.text();
  const ok = window.confirm('确定将文件中的规则合并导入吗？（现有规则会保留）');
  if (!ok) return;
  const res = await call('import_rules_json', { raw, mode: 'merge' });
  if (!res.ok) {
    toast('导入失败：' + res.error, 'err');
    return;
  }
  app.rules = res.data;
  renderRules();
  toast('已导入规则备份', 'ok');
});

async function runSimulator() {
  const text = $('sim-text').value.trim();
  const thread = $('sim-group').value || '';
  const box = $('sim-result');
  if (!text) {
    box.classList.add('hidden');
    return;
  }
  const res = await call('simulate_match', { thread, text });
  if (!res.ok) {
    box.className = 'sim-out miss';
    box.textContent = '测试失败：' + res.error;
    box.classList.remove('hidden');
    return;
  }
  const d = res.data;
  const hit = d.matchedBy && d.matchedBy !== 'none';
  box.className = 'sim-out ' + (hit ? 'hit' : 'miss');
  const lines = [d.title || '未命中'];
  if (d.replyPreview) lines.push('预览：' + d.replyPreview);
  if (d.note) lines.push(d.note);
  box.textContent = lines.join('\n');
  box.classList.remove('hidden');
}

$('btn-sim-run').addEventListener('click', runSimulator);
$('sim-text').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') {
    e.preventDefault();
    runSimulator();
  }
});

// ---------------------------------------------------------------------------
// 设置 / AI 对话 / 入群欢迎语 / 关于
// ---------------------------------------------------------------------------

function applySettingsToUI(s) {
  app.settings = s;
  $('set-cooldown').value = (s.cooldownMs / 1000).toFixed(1).replace(/\.0$/, '');
  $('set-group-only').checked = !!s.groupOnly;
  $('set-weather-source').value = s.weatherSource || 'auto';
  $('set-qweather-host').value = s.qweatherHost || '';
  $('set-qweather-key').value = s.qweatherKey || '';
  $('set-blocked-senders').value = (s.blockedSenders || []).join('\n');

  $('set-welcome-enabled').checked = !!s.welcomeEnabled;
  $('set-welcome-text').value = s.welcomeText || '';
  app.formGroups.welcome = new Set(s.welcomeGroups || []);

  $('ai-enabled').checked = !!s.aiEnabled;
  $('ai-base-url').value = s.aiBaseUrl || '';
  $('ai-api-key').value = s.aiApiKey || '';
  $('ai-model').value = s.aiModel || '';
  $('ai-prefix').value = s.aiTriggerPrefix || 'ai, /ai, 问';
  $('ai-turns').value = String(s.aiHistoryTurns ?? 6);
  $('ai-mention').checked = s.aiReplyMention !== false;
  $('ai-prompt').value = s.aiSystemPrompt || '';
  app.formGroups.ai = new Set(s.aiGroups || []);

  renderGroupPickers();
  updateBadgesAndStats();
}

function collectSettings() {
  const secs = parseFloat($('set-cooldown').value);
  const cooldownMs = Number.isFinite(secs) && secs >= 0 ? Math.round(secs * 1000) : 1200;
  const blockedSenders = $('set-blocked-senders')
    .value.split(/[,，\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  const turns = parseInt($('ai-turns').value, 10);
  return {
    cooldownMs,
    groupOnly: $('set-group-only').checked,
    weatherSource: $('set-weather-source').value,
    qweatherHost: $('set-qweather-host').value.trim(),
    qweatherKey: $('set-qweather-key').value.trim(),
    blockedSenders,
    welcomeEnabled: $('set-welcome-enabled').checked,
    welcomeText: $('set-welcome-text').value.trim(),
    welcomeGroups: Array.from(app.formGroups.welcome),
    aiEnabled: $('ai-enabled').checked,
    aiBaseUrl: $('ai-base-url').value.trim(),
    aiApiKey: $('ai-api-key').value.trim(),
    aiModel: $('ai-model').value.trim(),
    aiSystemPrompt: $('ai-prompt').value.trim(),
    aiTriggerPrefix: $('ai-prefix').value.trim(),
    aiReplyMention: $('ai-mention').checked,
    aiHistoryTurns: Number.isFinite(turns) ? Math.min(20, Math.max(0, turns)) : 6,
    aiGroups: Array.from(app.formGroups.ai),
  };
}

async function saveAllSettings(hintId = 'settings-hint', okMsg = '设置已保存') {
  const res = await call('save_settings', { settings: collectSettings() });
  if (!res.ok) {
    if (hintId && $(hintId)) {
      $(hintId).textContent = '保存失败：' + res.error;
      $(hintId).className = 'hint';
    }
    toast('保存失败：' + res.error, 'err');
    return false;
  }
  applySettingsToUI(res.data);
  if (hintId && $(hintId)) {
    $(hintId).className = 'hint ok';
    $(hintId).textContent = '✓ 已保存';
    setTimeout(() => {
      if ($(hintId) && $(hintId).textContent === '✓ 已保存') $(hintId).textContent = '';
    }, 2000);
  }
  toast(okMsg, 'ok');
  return true;
}

async function loadSettings() {
  const res = await call('get_settings');
  if (!res.ok) return;
  applySettingsToUI(res.data);
}

$('btn-save-settings').addEventListener('click', () => saveAllSettings('settings-hint', '设置已保存'));
$('btn-save-welcome').addEventListener('click', () => saveAllSettings('', '欢迎语已保存'));
$('btn-ai-save').addEventListener('click', () => saveAllSettings('ai-hint', 'AI 配置已保存'));
$('ai-enabled').addEventListener('change', () => saveAllSettings('ai-hint', $('ai-enabled').checked ? '已开启 AI 对话' : '已关闭 AI 对话'));
$('set-welcome-enabled').addEventListener('change', () => saveAllSettings('', $('set-welcome-enabled').checked ? '已开启入群欢迎语' : '已关闭入群欢迎语'));

$('ai-preset-bar').addEventListener('click', (event) => {
  const chip = event.target.closest('.tpl-chip');
  if (!chip) return;
  const presets = {
    deepseek: { url: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
    openai: { url: 'https://api.openai.com/v1', model: 'gpt-4o-mini' },
    qwen: { url: 'https://dashscope.aliyuncs.com/compatible-mode/v1', model: 'qwen-plus' },
  };
  const p = presets[chip.dataset.preset];
  if (!p) return;
  $('ai-base-url').value = p.url;
  $('ai-model').value = p.model;
  toast('已填入 ' + chip.textContent + ' 默认地址与模型');
});

$('btn-ai-clear').addEventListener('click', async () => {
  const res = await call('clear_ai_history');
  if (!res.ok) toast('清空失败：' + res.error, 'err');
  else toast(`已清空 ${res.data} 个会话记忆`, 'ok');
});

$('btn-ai-test').addEventListener('click', async () => {
  const box = $('ai-test-result');
  const prompt = $('ai-test-prompt').value.trim();
  box.className = 'test-result';
  box.textContent = '请求中…';
  box.classList.remove('hidden');
  const res = await call('test_ai', { settings: collectSettings(), prompt });
  if (!res.ok) {
    box.className = 'test-result err';
    box.textContent = '测试失败：' + res.error;
  } else {
    box.className = 'test-result ok';
    box.textContent = res.data;
  }
});

$('btn-test-weather').addEventListener('click', async () => {
  const hint = $('weather-test-hint');
  hint.className = 'hint';
  hint.textContent = '查询中…';
  const city = $('weather-test-city').value.trim();
  const res = await call('test_weather', { city });
  if (!res.ok) {
    hint.textContent = '测试失败：' + res.error;
    return;
  }
  const ok = /数据来源：/.test(res.data);
  hint.className = ok ? 'hint ok' : 'hint';
  hint.textContent = res.data;
});

async function loadAppInfo() {
  const res = await call('get_app_info');
  if (!res.ok) return;
  const ver = 'v' + res.data.version;
  if ($('side-ver')) $('side-ver').textContent = ver;
  if ($('tut-ver')) $('tut-ver').innerHTML = '<i></i>' + ver;
  $('about-version').textContent = ver;
  $('about-daemon').textContent = res.data.daemonBase;
  $('about-data').textContent = res.data.dataDir;
}

// ---------------------------------------------------------------------------
// 启动与事件监听
// ---------------------------------------------------------------------------

listen('bot-log', (event) => {
  const text = (event.payload && event.payload.text) || '';
  appendLog(text);
  if (text.indexOf('已回复') >= 0 || text.indexOf('失败') >= 0) refreshOverview();
  if (text.indexOf('素材「') >= 0) loadMaterials();
  if (
    text.indexOf('已读取群聊') >= 0 ||
    text.indexOf('已启用机器人') >= 0 ||
    text.indexOf('已停用机器人') >= 0 ||
    text.indexOf('全部群聊') >= 0
  ) {
    loadGroups();
  }
  if (text.indexOf('内置玩法') >= 0 && (text.indexOf('已开启') >= 0 || text.indexOf('已关闭') >= 0)) {
    loadFeatures();
  }
  if (text.indexOf('定时任务') >= 0) loadSchedules();
});

listen('schedule-updated', () => {
  loadSchedules();
});

listen('bot-status', () => {
  refreshOverview();
});

(async function init() {
  await refreshOverview();
  renderGroupPickers();
  await loadGroups();
  await loadRules();
  await loadMaterials();
  await loadFeatures();
  await loadSchedules();
  await loadSettings();
  await loadAppInfo();
  const logs = await call('get_logs');
  if (logs.ok && Array.isArray(logs.data)) {
    $('log-box').innerHTML = '';
    for (const item of logs.data) appendLog(item.text, item.time);
  }
  setInterval(refreshOverview, 5000);
  setInterval(() => {
    if (app.page === 'schedules') renderSchedules();
  }, 30000);
})();
