// wxbot 桌面前端逻辑（纯原生 JS，通过 window.__TAURI__ 调用后端命令）
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const MATCH_LABEL = { contains: '包含关键词', exact: '完全相等', regex: '正则匹配' };
const REPLY_TYPE_LABEL = { text: '文本', image: '图片', link: '链接', card: '名片', forward: '合并转发', api: '接口' };

const MEDIA_CFG = {
  image: {
    label: '图片文件路径或图片链接（每行一个，可发多张）',
    placeholder: '例如：C:\\pics\\1.jpg\n或 https://example.com/a.png',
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
  formGroups: { static: new Set(), api: new Set(), schedule: new Set() },
  settings: null,
  page: 'login',
  login: { active: false, generation: -1, timer: null },
};

// 统一封装 invoke：成功 {ok:true,data}，失败 {ok:false,error}
async function call(cmd, args) {
  try {
    return { ok: true, data: await invoke(cmd, args) };
  } catch (err) {
    const msg = typeof err === 'string' ? err : (err && err.message) || String(err);
    return { ok: false, error: msg };
  }
}

function fmtNow() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

function appendLog(text, time) {
  const box = $('log-box');
  const line = document.createElement('div');
  line.className = 'log-line';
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

// ---------------------------------------------------------------------------
// 导航（左侧切换页面）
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
  setSidePill('side-bot', ov.botRunning ? 'ok' : '', ov.botRunning ? `运行中 · 回复 ${ov.botHandled}` : '机器人未运行');

  updateLoginView(ov);
  updateBotView(ov);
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
    $('login-ok-text').textContent = '机器人账号：' + (ov.ownUsername || ov.accountAlias || ov.accountId || '-');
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
    $('bot-summary').textContent = `正在监听消息：命中关键词就会自动回复（已回复 ${ov.botHandled} 条）。`;
  } else if (ov.authenticated) {
    $('bot-summary').textContent = '点击「启动机器人」，群里有消息命中关键词就会自动回复。';
  } else {
    $('bot-summary').textContent = '先在上方完成微信扫码登录，再点「启动机器人」。';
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
    starting: '二维码生成中…',
    queued: '排队中…',
    running: '正在准备登录…',
    awaiting_scan: '等待扫码…',
    awaiting_approval: '已扫码，请在手机上点「确认登录」',
  };
  $('login-hint').textContent = view.message || hintMap[state] || '等待中…';

  // 二维码过期后 daemon 会自动换新，qrGeneration 增加时重新取图
  if (view.qrGeneration && view.qrGeneration !== app.login.generation) {
    const qr = await call('fetch_qr');
    if (qr.ok && qr.data) {
      $('qr-img').src = qr.data;
      app.login.generation = view.qrGeneration;
      if (state === 'awaiting_scan') {
        $('login-hint').textContent = '二维码已更新，请用手机重新扫码';
      }
    }
  }
}

async function onLoginSuccess() {
  app.login.active = false;
  stopLoginPolling();
  appendLog('微信登录成功');
  await refreshOverview();
  // 登录后自动启动机器人（如果还没启动）
  if (app.overview && app.overview.authenticated && !app.overview.botRunning) {
    const res = await call('start_bot');
    if (res.ok) {
      await refreshOverview();
    } else {
      appendLog('机器人未自动启动：' + res.error);
    }
  }
  // 登录后自动读一次群聊列表（失败了可以到「群聊」页手动点刷新）
  refreshGroups();
}

$('btn-start-login').addEventListener('click', async () => {
  const btn = $('btn-start-login');
  btn.disabled = true;
  btn.textContent = '正在生成二维码…';
  const res = await call('start_login');
  btn.disabled = false;
  btn.textContent = '获取登录二维码';
  if (!res.ok) {
    alert('获取登录二维码失败：' + res.error);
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
    $('login-hint').textContent = '查询登录状态失败：' + res.error;
    return;
  }
  if (res.data.authenticated) {
    await applyLoginView(res.data);
  } else {
    $('login-hint').textContent = res.data.message || '请先在手机微信上确认登录';
  }
});

$('btn-refresh-qr').addEventListener('click', async () => {
  const res = await call('fetch_qr');
  if (res.ok && res.data) {
    $('qr-img').src = res.data;
    $('login-hint').textContent = '二维码已刷新，请用手机扫码';
  } else {
    $('login-hint').textContent = res.ok ? '暂时取不到二维码，请稍后重试' : res.error;
  }
});

$('btn-logout').addEventListener('click', async () => {
  if (!window.confirm('确定退出当前微信登录吗？退出后机器人将停止回复。')) return;
  await call('stop_bot');
  const res = await call('logout');
  if (!res.ok) alert('退出登录失败：' + res.error);
  app.login.active = false;
  await refreshOverview();
});

// ---------------------------------------------------------------------------
// 规则（固定回复 + 接口回复 + 内置任务表共用一份列表）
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

// 群 ID → 群名（用于显示规则「适用群聊」）
function groupName(id) {
  const g = (app.groups || []).find((x) => x.id === id);
  return g ? g.name : id;
}

function scopeText(rule) {
  const gs = rule.groups || [];
  if (!gs.length) return '';
  return '仅群：' + gs.map(groupName).join('、');
}

// 一条规则的简短摘要（列表和任务表共用）
function ruleSummary(rule) {
  if (isApiRule(rule)) {
    const api = rule.api || defaultApi();
    const parts = [`${api.method || 'GET'} ${api.url || ''}`];
    parts.push(api.resultPath ? `取字段 ${api.resultPath}` : '用整段响应');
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
    if (sources.length > 1) return `${sources[0]} 等 ${sources.length} 条`;
    return sources[0];
  }
  if (type === 'link') {
    const l = rule.link || defaultLink();
    return `「${l.title || ''}」${l.url || ''}${l.description ? ' · ' + l.description : ''}`;
  }
  if (type === 'card') {
    const id = (rule.card && rule.card.contactId) || '';
    return id === 'self' ? '机器人自己的名片（self）' : `名片 ${id}`;
  }
  if (type === 'forward') {
    const f = rule.forward || defaultForward();
    return f.alias ? `转发素材「${f.alias}」` : '（未填素材名称）';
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

// 通用：生成一条规则行（开关 + 主信息 + 删除）
function buildRuleItem(rule, buildMain) {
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
    if (res.ok) {
      app.rules = res.data;
    }
    renderRules();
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

  const later = document.createElement('button');
  later.className = 'btn yellow small';
  later.textContent = '⏰ 定时';
  later.title = '设置日期和时间，到点自动发送这条回复';
  later.addEventListener('click', () => {
    const label = rule.builtin
      ? `${rule.title || '内置任务'}「${(rule.keywords || []).join(' / ')}」`
      : `关键词「${(rule.keywords || []).join(' / ')}」`;
    openScheduleModal({ kind: 'rule', rule: rule.id, title: label });
  });
  li.appendChild(later);

  const del = document.createElement('button');
  del.className = 'btn danger small';
  del.textContent = '删除';
  del.addEventListener('click', async () => {
    app.rules = app.rules.filter((r) => r.id !== rule.id);
    const res = await persistRules();
    if (res.ok) app.rules = res.data;
    renderRules();
  });
  li.appendChild(del);
  return li;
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

// ----- 任务表（内置 + 自定义，一览） -----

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
    td.textContent = '还没有内置任务，点右上角「恢复默认任务」可重新载入';
    tr.appendChild(td);
    tbody.appendChild(tr);
  }
  rules.forEach((rule, index) => {
    const tr = document.createElement('tr');
    if (!rule.enabled) tr.className = 'off';

    const tdName = document.createElement('td');
    tdName.className = 't-name';
    if (rule.builtin) {
      const badge = document.createElement('span');
      badge.className = 'badge-builtin';
      badge.textContent = '内置';
      tdName.appendChild(badge);
    }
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
    later.className = 'btn yellow small';
    later.textContent = '⏰';
    later.title = '定时发送这条内置任务';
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
  });

  const enabledCount = rules.filter((r) => r.enabled).length;
  $('tasks-summary').textContent = `共 ${rules.length} 条内置任务，已开启 ${enabledCount} 条；内置任务排在匹配顺序最前面，命中第一条即回复。`;
}

$('btn-reset-builtin').addEventListener('click', async () => {
  if (!window.confirm('恢复默认任务会把内置任务全部重新开启并还原默认内容，你自己添加的任务不受影响。继续吗？')) return;
  const res = await call('reset_builtin_rules');
  if (!res.ok) {
    alert('恢复默认任务失败：' + res.error);
    return;
  }
  app.rules = res.data;
  renderRules();
});

// ----- 已保存的素材（聊天记录 / 折叠消息） -----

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
    main.appendChild(kw);

    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    const parts = [];
    if (m.savedAt) parts.push(`保存于 ${formatSavedAt(m.savedAt)}`);
    if (m.count) parts.push(`共 ${m.count} 条`);
    parts.push(m.title || '聊天记录');
    meta.textContent = parts.join(' · ');
    main.appendChild(meta);

    const preview = document.createElement('div');
    preview.className = 'rule-meta';
    preview.textContent = m.preview || '（没有文字预览）';
    main.appendChild(preview);

    li.appendChild(main);

    const later = document.createElement('button');
    later.className = 'btn yellow small';
    later.textContent = '⏰ 定时';
    later.title = '设置日期和时间，到点自动把这个素材转发到群里';
    later.addEventListener('click', () => {
      openScheduleModal({ kind: 'forward', alias: m.alias, title: `素材「${m.alias}」` });
    });
    li.appendChild(later);

    const del = document.createElement('button');
    del.className = 'btn danger small';
    del.textContent = '删除';
    del.addEventListener('click', async () => {
      if (!window.confirm(`确定删除素材「${m.alias}」吗？引用它的合并转发规则会转发失败。`)) return;
      const res = await call('delete_material', { alias: m.alias });
      if (!res.ok) {
        alert('删除失败：' + res.error);
        return;
      }
      app.materials = Array.isArray(res.data) ? res.data : [];
      renderMaterials();
    });
    li.appendChild(del);
    list.appendChild(li);
  }
}

// ----- 固定回复 -----

function renderStaticRules() {
  const list = $('static-list');
  list.innerHTML = '';
  const statics = app.rules.filter((r) => !isApiRule(r));
  $('static-empty').classList.toggle('hidden', statics.length > 0);
  $('static-count').textContent = `${statics.length} 条`;

  for (const rule of statics) {
    const li = buildRuleItem(rule, (main) => {
      main.appendChild(keywordLine(rule));
      const meta = document.createElement('div');
      meta.className = 'rule-meta';
      meta.appendChild(typeChip(rule));
      const scope = scopeText(rule);
      meta.appendChild(document.createTextNode(`${MATCH_LABEL[rule.match] || rule.match} · ${ruleSummary(rule)}${scope ? ' · ' + scope : ''}`));
      main.appendChild(meta);
    });
    list.appendChild(li);
  }
}

// 切换回复类型时，显示对应输入区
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

$('static-type').addEventListener('change', syncStaticFormType);
syncStaticFormType();

// 调系统文件选择框（Tauri dialog 插件），返回选中的路径；浏览器预览里失败时返回空串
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
    $('static-pick-hint').textContent = '没选到文件，也可以直接在输入框里粘贴路径或链接';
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
  const rule = {
    id: '',
    enabled: true,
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
      $('static-error').textContent = '请填写' + REPLY_TYPE_LABEL[type] + '的文件路径或链接';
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
      $('static-error').textContent = '请填写联系人 ID（填 self 表示机器人自己的名片）';
      return;
    }
  } else if (type === 'forward') {
    rule.forward = { alias: $('static-fwd-alias').value.trim() };
    if (!rule.forward.alias) {
      $('static-error').textContent = '请填写素材名称（先私聊机器人，引用聊天记录卡片并发送 存%名称 保存素材）';
      return;
    }
  }

  const res = await call('save_rules', { rules: app.rules.concat([rule]) });
  if (!res.ok) {
    $('static-error').textContent = '保存失败：' + res.error;
    return;
  }
  $('static-error').textContent = '';
  app.rules = res.data;
  renderRules();
  $('static-keywords').value = '';
  $('static-reply').value = '';
  $('static-media-source').value = '';
  $('static-link-url').value = '';
  $('static-link-title').value = '';
  $('static-link-desc').value = '';
  $('static-link-thumb').value = '';
  $('static-card-id').value = '';
  $('static-fwd-alias').value = '';
  $('static-pick-hint').textContent = '';
  app.formGroups.static.clear();
  renderGroupPickers();
  refreshOverview();
});

// ----- 接口回复 -----

function renderApiRules() {
  const list = $('api-list');
  list.innerHTML = '';
  const apis = app.rules.filter(isApiRule);
  $('api-empty').classList.toggle('hidden', apis.length > 0);
  $('api-count').textContent = `${apis.length} 条`;

  for (const rule of apis) {
    const api = rule.api || defaultApi();
    const li = buildRuleItem(rule, (main) => {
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
      const parts = [];
      parts.push(`${MATCH_LABEL[rule.match] || rule.match}`);
      parts.push(api.resultPath ? `取字段 ${api.resultPath}` : '用整段响应');
      if (api.fallback) parts.push(`兜底：${api.fallback}`);
      const scope = scopeText(rule);
      if (scope) parts.push(scope);
      meta2.textContent = parts.join(' · ');
      main.appendChild(meta2);
    });
    list.appendChild(li);
  }
}

$('api-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const rawKeywords = $('api-keywords').value.trim();
  const url = $('api-url').value.trim();
  if (!rawKeywords) {
    $('api-error').textContent = '请填写关键词';
    return;
  }
  if (!url) {
    $('api-error').textContent = '请填写接口地址';
    return;
  }
  const timeout = parseInt($('api-timeout').value, 10);
  const rule = {
    id: '',
    enabled: true,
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
    api: {
      url,
      method: $('api-method').value,
      body: $('api-body').value,
      resultPath: $('api-result-path').value.trim(),
      timeoutSecs: Number.isFinite(timeout) && timeout > 0 ? timeout : 8,
      fallback: $('api-fallback').value.trim(),
    },
    builtin: false,
    title: '',
  };
  const res = await call('save_rules', { rules: app.rules.concat([rule]) });
  if (!res.ok) {
    $('api-error').textContent = '保存失败：' + res.error;
    return;
  }
  $('api-error').textContent = '';
  app.rules = res.data;
  renderRules();
  $('api-keywords').value = '';
  $('api-url').value = '';
  $('api-body').value = '';
  $('api-result-path').value = '';
  $('api-fallback').value = '';
  app.formGroups.api.clear();
  renderGroupPickers();
  refreshOverview();
});

// ---------------------------------------------------------------------------
// 群聊管理（读出所有群 + 每群是否启用机器人）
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
  $('groups-empty').classList.toggle('hidden', groups.length > 0);
  const enabledCount = groups.filter((g) => g.enabled).length;
  $('groups-summary').textContent = groups.length
    ? `共 ${groups.length} 个群聊，已启用 ${enabledCount} 个；未启用的群机器人完全不会回复。`
    : '';
  for (const g of groups) {
    const li = document.createElement('li');
    li.className = 'rule-item' + (g.enabled ? '' : ' disabled');

    const sw = document.createElement('label');
    sw.className = 'switch';
    sw.title = g.enabled ? '点击停用' : '点击启用';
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
    main.appendChild(name);
    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    meta.textContent =
      (g.enabled ? '✅ 已启用机器人，会在本群自动回复' : '⏸ 未启用，机器人在本群保持沉默') + ' · 群 ID：' + g.id;
    main.appendChild(meta);
    li.appendChild(main);
    list.appendChild(li);
  }
}

async function refreshGroups() {
  const hint = $('groups-hint');
  const btn = $('btn-refresh-groups');
  if (!hint || !btn) return;
  hint.textContent = '正在读取群聊列表（会先从微信同步一次群目录，可能要几秒）…';
  btn.disabled = true;
  const res = await call('refresh_groups');
  btn.disabled = false;
  if (!res.ok) {
    hint.textContent = '读取群聊失败：' + res.error;
    return;
  }
  applyGroups(res.data);
  hint.textContent = app.groups.length
    ? `✓ 已读取 ${app.groups.length} 个群聊`
    : '没有读到群聊：确认这个微信号已经加入了群、登录正常后再试一次';
}

async function setAllGroups(enabled) {
  if (enabled && !window.confirm('确定对全部群聊开启机器人吗？开启后机器人在每个群都会按规则回复。')) return;
  const res = await call('set_all_groups_enabled', { enabled });
  if (!res.ok) {
    $('groups-hint').textContent = '保存失败：' + res.error;
    return;
  }
  applyGroups(res.data);
  $('groups-hint').textContent = enabled ? '✓ 已开启全部群聊' : '✓ 已关闭全部群聊';
}

$('btn-refresh-groups').addEventListener('click', refreshGroups);
$('btn-groups-all-on').addEventListener('click', () => setAllGroups(true));
$('btn-groups-all-off').addEventListener('click', () => setAllGroups(false));

// 规则表单里的「适用群聊」多选
function renderGroupPickers() {
  const cfgs = [
    ['static-groups', app.formGroups.static],
    ['api-groups', app.formGroups.api],
    ['schedule-groups', app.formGroups.schedule],
  ];
  for (const [boxId, selected] of cfgs) {
    const box = $(boxId);
    if (!box) continue;
    // 只保留仍然存在的群
    for (const id of Array.from(selected)) {
      if (!(app.groups || []).some((g) => g.id === id)) selected.delete(id);
    }
    box.innerHTML = '';
    if (!app.groups.length) {
      const empty = document.createElement('span');
      empty.className = 'muted';
      empty.textContent = '还没有群列表：先去「群聊」页点「🔄 刷新群列表」';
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
// 内置玩法 & 常用功能（每个功能单独开关）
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

function renderFeatureList(listId, items) {
  const list = $(listId);
  if (!list) return;
  list.innerHTML = '';
  if (!items.length) {
    const li = document.createElement('li');
    li.className = 'muted';
    li.textContent = '暂无';
    list.appendChild(li);
    return;
  }
  for (const f of items) {
    const li = document.createElement('li');
    li.className = 'rule-item';

    const sw = document.createElement('label');
    sw.className = 'switch';
    sw.title = f.enabled ? '点击关闭' : '点击开启';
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
    li.appendChild(sw);

    const emoji = document.createElement('div');
    emoji.className = 'feat-emoji';
    emoji.textContent = f.emoji || '✨';
    li.appendChild(emoji);

    const main = document.createElement('div');
    main.className = 'rule-main';

    const name = document.createElement('div');
    name.className = 'feat-name';
    name.appendChild(document.createTextNode(f.name || f.id));
    const badge = document.createElement('span');
    badge.className = 'feat-badge' + (f.online ? ' online' : '');
    badge.textContent = f.online ? '联网' : '本地';
    name.appendChild(badge);
    main.appendChild(name);

    const desc = document.createElement('div');
    desc.className = 'feat-desc';
    desc.textContent = f.desc || '';
    main.appendChild(desc);

    const kw = document.createElement('div');
    kw.className = 'feat-kw';
    const kwLabel = document.createElement('span');
    kwLabel.className = 'feat-kw-label';
    kwLabel.textContent = '发送：';
    kw.appendChild(kwLabel);
    for (const k of f.keywords || []) {
      const c = document.createElement('span');
      c.className = 'kw-chip';
      c.textContent = k;
      kw.appendChild(c);
    }
    main.appendChild(kw);

    const ex = document.createElement('div');
    ex.className = 'feat-example';
    ex.textContent = '示例：' + (f.example || '');
    main.appendChild(ex);

    li.appendChild(main);
    list.appendChild(li);
  }
}

function renderFeatures() {
  const all = app.features || [];
  const tools = all.filter((f) => f.category === 'tool');
  const funs = all.filter((f) => f.category === 'fun');
  renderFeatureList('features-tool-list', tools);
  renderFeatureList('features-fun-list', funs);
  const count = (arr) => `${arr.filter((f) => f.enabled).length}/${arr.length} 已开启`;
  $('features-tool-count').textContent = count(tools);
  $('features-fun-count').textContent = count(funs);
  const totalOn = all.filter((f) => f.enabled).length;
  $('features-hint').textContent = all.length
    ? totalOn
      ? `已开启 ${totalOn} 个玩法；只在「群聊」页已启用的群里回复。`
      : '目前全部关闭。打开对应开关即可启用该玩法，默认关闭不会打扰群聊。'
    : '';
}

async function setAllFeatures(enabled) {
  if (enabled && !window.confirm('确定开启全部内置玩法吗？所有群聊里发对应关键词都会触发。')) return;
  const res = await call('set_all_features', { enabled });
  if (!res.ok) {
    $('features-hint').textContent = '保存失败：' + res.error;
    return;
  }
  applyFeatures(res.data);
}

$('btn-features-all-on').addEventListener('click', () => setAllFeatures(true));
$('btn-features-all-off').addEventListener('click', () => setAllFeatures(false));

// ---------------------------------------------------------------------------
// 定时发送（给已保存的消息设置日期 + 时间，到点自动发送）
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

function renderSchedules() {
  const list = $('schedule-list');
  if (!list) return;
  list.innerHTML = '';
  const items = app.schedules || [];
  $('schedules-empty').classList.toggle('hidden', items.length > 0);
  const pending = items.filter((x) => !x.done).length;
  $('schedule-count').textContent = items.length ? `待发送 ${pending} · 已处理 ${items.length - pending}` : '';

  for (const s of items) {
    const li = document.createElement('li');
    li.className = 'rule-item' + (s.done ? ' disabled' : '');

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
    }
    main.appendChild(kw);

    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    meta.textContent = `⏰ ${fmtDateTime(s.runAt)} · ${s.groups && s.groups.length ? '发到：' + s.groups.map(groupName).join('、') : '发到：所有已启用的群'}`;
    main.appendChild(meta);

    const status = document.createElement('div');
    status.className = 'rule-meta';
    if (!s.done) {
      status.textContent = `待发送 · ${fmtRemain(s.runAt)}（需要机器人处于「运行中」）`;
    } else if (s.lastError) {
      status.textContent = `❌ 发送失败（${fmtDateTime(s.sentAt)}）：${s.lastError}`;
    } else {
      status.textContent = `✅ 已发送（${fmtDateTime(s.sentAt)}）`;
    }
    main.appendChild(status);
    li.appendChild(main);

    const del = document.createElement('button');
    del.className = 'btn danger small';
    del.textContent = '删除';
    del.addEventListener('click', async () => {
      const tip = s.done ? '确定删除这条定时记录吗？' : '确定删除这条还未发送的定时任务吗？';
      if (!window.confirm(tip)) return;
      const res = await call('delete_schedule', { id: s.id });
      if (!res.ok) {
        $('schedules-hint').textContent = '删除失败：' + res.error;
        return;
      }
      app.schedules = Array.isArray(res.data) ? res.data : [];
      renderSchedules();
    });
    li.appendChild(del);
    list.appendChild(li);
  }
}

function openScheduleModal(target) {
  app.scheduleTarget = target;
  $('schedule-target-desc').textContent = '定时发送：' + target.title;
  const d = new Date(Date.now() + 10 * 60 * 1000);
  $('schedule-date').value = `${d.getFullYear()}-${pad2(d.getMonth() + 1)}-${pad2(d.getDate())}`;
  $('schedule-time').value = `${pad2(d.getHours())}:${pad2(d.getMinutes())}`;
  app.formGroups.schedule.clear();
  const enabled = (app.groups || []).filter((g) => g.enabled).length;
  $('schedule-hint').textContent = enabled
    ? ''
    : '提示：还没有启用机器人的群，请先到「群聊」页打开至少一个群的开关。';
  renderGroupPickers();
  $('schedule-modal').classList.remove('hidden');
}

function closeScheduleModal() {
  $('schedule-modal').classList.add('hidden');
  app.scheduleTarget = null;
}

$('schedule-close').addEventListener('click', closeScheduleModal);
$('schedule-cancel').addEventListener('click', closeScheduleModal);
$('schedule-modal').addEventListener('click', (event) => {
  if (event.target === $('schedule-modal')) closeScheduleModal();
});

$('schedule-save').addEventListener('click', async () => {
  const target = app.scheduleTarget;
  if (!target) return;
  const date = $('schedule-date').value;
  const time = $('schedule-time').value;
  if (!date || !time) {
    $('schedule-hint').textContent = '请选择发送日期和时间';
    return;
  }
  const ms = new Date(`${date}T${time}:00`).getTime();
  if (!Number.isFinite(ms)) {
    $('schedule-hint').textContent = '日期或时间格式不对';
    return;
  }
  const at = Math.floor(ms / 1000);
  if (at <= Math.floor(Date.now() / 1000) + 2) {
    $('schedule-hint').textContent = '定时时间要晚于现在，请重新选择日期和时间';
    return;
  }
  const btn = $('schedule-save');
  btn.disabled = true;
  const res = await call('create_schedule', {
    kind: target.kind,
    rule: target.rule || '',
    alias: target.alias || '',
    title: target.title,
    at,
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
  $('schedules-hint').textContent = `✓ 已添加定时任务，将在 ${fmtDateTime(at)} 发送`;
});

// ---------------------------------------------------------------------------
// 机器人开关
// ---------------------------------------------------------------------------

$('btn-bot-start').addEventListener('click', async () => {
  const res = await call('start_bot');
  if (!res.ok) {
    appendLog('启动机器人失败：' + res.error);
    alert('启动机器人失败：' + res.error);
    return;
  }
  await refreshOverview();
});

$('btn-bot-stop').addEventListener('click', async () => {
  const res = await call('stop_bot');
  if (!res.ok) appendLog('停止失败：' + res.error);
  await refreshOverview();
});

$('btn-clear-log').addEventListener('click', () => {
  $('log-box').innerHTML = '';
});

// ---------------------------------------------------------------------------
// 设置 / 关于
// ---------------------------------------------------------------------------

async function loadSettings() {
  const res = await call('get_settings');
  if (!res.ok) return;
  app.settings = res.data;
  $('set-cooldown').value = (res.data.cooldownMs / 1000).toFixed(1).replace(/\.0$/, '');
  $('set-group-only').checked = !!res.data.groupOnly;
  $('set-weather-source').value = res.data.weatherSource || 'auto';
  $('set-qweather-host').value = res.data.qweatherHost || '';
  $('set-qweather-key').value = res.data.qweatherKey || '';
}

$('btn-save-settings').addEventListener('click', async () => {
  const secs = parseFloat($('set-cooldown').value);
  const cooldownMs = Number.isFinite(secs) && secs >= 0 ? Math.round(secs * 1000) : 1200;
  const res = await call('save_settings', {
    settings: {
      cooldownMs,
      groupOnly: $('set-group-only').checked,
      weatherSource: $('set-weather-source').value,
      qweatherHost: $('set-qweather-host').value.trim(),
      qweatherKey: $('set-qweather-key').value.trim(),
    },
  });
  if (!res.ok) {
    $('settings-hint').textContent = '保存失败：' + res.error;
    $('settings-hint').className = 'hint';
    return;
  }
  app.settings = res.data;
  $('set-cooldown').value = (res.data.cooldownMs / 1000).toFixed(1).replace(/\.0$/, '');
  $('set-qweather-host').value = res.data.qweatherHost || '';
  $('set-qweather-key').value = res.data.qweatherKey || '';
  $('set-weather-source').value = res.data.weatherSource || 'auto';
  $('settings-hint').className = 'hint ok';
  $('settings-hint').textContent = '✓ 已保存';
  setTimeout(() => {
    if ($('settings-hint').textContent === '✓ 已保存') $('settings-hint').textContent = '';
  }, 2000);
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
  $('about-version').textContent = 'v' + res.data.version;
  $('about-daemon').textContent = res.data.daemonBase;
  $('about-data').textContent = res.data.dataDir;
}

// ---------------------------------------------------------------------------
// 启动
// ---------------------------------------------------------------------------

listen('bot-log', (event) => {
  const text = (event.payload && event.payload.text) || '';
  appendLog(text);
  if (text.indexOf('已回复') >= 0 || text.indexOf('失败') >= 0) refreshOverview();
  // 私聊里 存% / 删% 之后，刷新素材列表
  if (text.indexOf('素材「') >= 0) loadMaterials();
  // 群开关 / 群列表变化后刷新群聊页
  if (text.indexOf('已读取群聊') >= 0 || text.indexOf('已启用机器人') >= 0 || text.indexOf('已停用机器人') >= 0 || text.indexOf('全部群聊') >= 0) {
    loadGroups();
  }
  // 玩法开关变化后刷新内置玩法页（命中玩法的回复日志不重复刷新）
  if (text.indexOf('内置玩法') >= 0 && (text.indexOf('已开启') >= 0 || text.indexOf('已关闭') >= 0)) {
    loadFeatures();
  }
  // 定时任务添加 / 到点发送 / 删除后刷新定时列表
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
  // 定时刷新状态（机器人回复计数、登录状态变化等）
  setInterval(refreshOverview, 5000);
})();