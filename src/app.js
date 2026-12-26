// wxbot 桌面前端逻辑（纯原生 JS，通过 window.__TAURI__ 调用后端命令）
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const MATCH_LABEL = { contains: '包含关键词', exact: '完全相等', regex: '正则匹配' };

const app = {
  overview: null,
  rules: [],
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
// 规则（固定回复 + 接口回复共用一份列表）
// ---------------------------------------------------------------------------

function isApiRule(rule) {
  return rule.action === 'api';
}

function defaultApi() {
  return { url: '', method: 'GET', body: '', resultPath: '', timeoutSecs: 8, fallback: '' };
}

async function loadRules() {
  const res = await call('get_rules');
  if (!res.ok) return;
  app.rules = Array.isArray(res.data) ? res.data : [];
  renderRules();
}

function renderRules() {
  renderStaticRules();
  renderApiRules();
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
      meta.textContent = `${MATCH_LABEL[rule.match] || rule.match} · 回复：${rule.reply}`;
      main.appendChild(meta);
    });
    list.appendChild(li);
  }
}

$('static-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const rawKeywords = $('static-keywords').value.trim();
  const reply = $('static-reply').value.trim();
  if (!rawKeywords) {
    $('static-error').textContent = '请填写关键词';
    return;
  }
  if (!reply) {
    $('static-error').textContent = '请填写回复内容';
    return;
  }
  const rule = {
    id: '',
    enabled: true,
    action: 'static',
    match: $('static-match').value,
    keywords: splitKeywords(rawKeywords),
    reply,
    api: defaultApi(),
  };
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
    reply: '',
    api: {
      url,
      method: $('api-method').value,
      body: $('api-body').value,
      resultPath: $('api-result-path').value.trim(),
      timeoutSecs: Number.isFinite(timeout) && timeout > 0 ? timeout : 8,
      fallback: $('api-fallback').value.trim(),
    },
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
  refreshOverview();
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
}

$('btn-save-settings').addEventListener('click', async () => {
  const secs = parseFloat($('set-cooldown').value);
  const cooldownMs = Number.isFinite(secs) && secs >= 0 ? Math.round(secs * 1000) : 1200;
  const res = await call('save_settings', {
    settings: { cooldownMs, groupOnly: $('set-group-only').checked },
  });
  if (!res.ok) {
    $('settings-hint').textContent = '保存失败：' + res.error;
    $('settings-hint').className = 'hint';
    return;
  }
  app.settings = res.data;
  $('set-cooldown').value = (res.data.cooldownMs / 1000).toFixed(1).replace(/\.0$/, '');
  $('settings-hint').className = 'hint ok';
  $('settings-hint').textContent = '✓ 已保存';
  setTimeout(() => {
    if ($('settings-hint').textContent === '✓ 已保存') $('settings-hint').textContent = '';
  }, 2000);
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
});

listen('bot-status', () => {
  refreshOverview();
});

(async function init() {
  await refreshOverview();
  await loadRules();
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