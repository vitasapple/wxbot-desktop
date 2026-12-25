// wxbot 桌面前端逻辑（纯原生 JS，通过 window.__TAURI__ 调用后端命令）
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const MATCH_LABEL = { contains: '包含关键词', exact: '完全相等', regex: '正则匹配' };

const app = {
  overview: null,
  rules: [],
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

function setPill(id, cls, text) {
  const el = $(id);
  el.className = 'pill' + (cls ? ' ' + cls : '');
  el.innerHTML = '';
  el.appendChild(document.createElement('i'));
  el.appendChild(document.createTextNode(text));
}

// ---------------------------------------------------------------------------
// 总览 / 状态
// ---------------------------------------------------------------------------

async function refreshOverview() {
  const res = await call('get_overview');
  if (!res.ok) return;
  const ov = res.data;
  app.overview = ov;

  if (!ov.daemonRunning) {
    setPill('pill-daemon', 'warn', 'daemon 未连接');
    setPill('pill-login', 'off', '未登录');
    setPill('pill-bot', 'off', '机器人未运行');
  } else {
    setPill('pill-daemon', 'ok', 'daemon 在线');
    setPill(
      'pill-login',
      ov.authenticated ? 'ok' : 'off',
      ov.authenticated ? '已登录 ' + (ov.ownUsername || ov.accountAlias || '') : '未登录'
    );
    setPill(
      'pill-bot',
      ov.botRunning ? 'ok' : 'off',
      ov.botRunning ? `机器人运行中 · 已回复 ${ov.botHandled} 条` : '机器人未运行'
    );
  }

  showLoginView();

  $('btn-bot-start').disabled = !ov.daemonRunning || !ov.authenticated || ov.botRunning;
  $('btn-bot-stop').disabled = !ov.botRunning;
  $('btn-start-login').disabled = !ov.daemonRunning;

  if (!ov.daemonRunning) {
    $('bot-summary').textContent = ov.message || '后台服务（wx）未启动，请稍后重试。';
  } else if (ov.botRunning) {
    $('bot-summary').textContent = `正在监听群消息：有人发消息命中关键词就会自动回复（已回复 ${ov.botHandled} 条）。`;
  } else if (ov.authenticated) {
    $('bot-summary').textContent = '点击「启动机器人」，群里有消息命中关键词就会自动回复。';
  } else {
    $('bot-summary').textContent = '先在上方完成微信扫码登录，再点击「启动机器人」。';
  }
  $('rules-count').textContent = `${ov.ruleCount} 条规则`;
}

function showLoginView() {
  const ov = app.overview || { authenticated: false };
  const idle = $('login-idle');
  const qr = $('login-qr');
  const ok = $('login-ok');

  if (ov.authenticated) {
    stopLoginPolling();
    app.login.active = false;
    idle.classList.add('hidden');
    qr.classList.add('hidden');
    ok.classList.remove('hidden');
    $('login-ok-text').textContent = '机器人账号：' + (ov.ownUsername || ov.accountAlias || ov.accountId || '-');
  } else if (app.login.active) {
    idle.classList.add('hidden');
    ok.classList.add('hidden');
    qr.classList.remove('hidden');
  } else {
    idle.classList.remove('hidden');
    qr.classList.add('hidden');
    ok.classList.add('hidden');
  }
  $('login-account').textContent = ov.accountId ? '账号：' + ov.accountId : '';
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
    $('login-hint').textContent = view.message || '二维码已失效，请重新获取';
    return;
  }
  const hintMap = {
    starting: '二维码生成中…',
    queued: '排队中…',
    running: '正在准备登录…',
    awaiting_scan: '等待扫码…',
    awaiting_approval: '已扫码，请在手机微信上点击「确认登录」',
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
  showLoginView();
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
// 关键词回复规则
// ---------------------------------------------------------------------------

async function loadRules() {
  const res = await call('get_rules');
  if (!res.ok) return;
  app.rules = Array.isArray(res.data) ? res.data : [];
  renderRules();
}

function renderRules() {
  const ul = $('rule-list');
  ul.innerHTML = '';
  $('rules-empty').classList.toggle('hidden', app.rules.length > 0);
  $('rules-count').textContent = `${app.rules.length} 条规则`;

  for (const rule of app.rules) {
    const li = document.createElement('li');
    li.className = 'rule-item' + (rule.enabled ? '' : ' disabled');

    // 启用开关
    const sw = document.createElement('label');
    sw.className = 'switch';
    const cb = document.createElement('input');
    cb.type = 'checkbox';
    cb.checked = !!rule.enabled;
    cb.addEventListener('change', async () => {
      rule.enabled = cb.checked;
      await persistRules();
    });
    const slider = document.createElement('span');
    slider.className = 'slider';
    sw.appendChild(cb);
    sw.appendChild(slider);
    li.appendChild(sw);

    // 主信息
    const main = document.createElement('div');
    main.className = 'rule-main';
    const kw = document.createElement('div');
    kw.className = 'rule-kw';
    kw.textContent = (rule.keywords || []).join(' / ');
    const meta = document.createElement('div');
    meta.className = 'rule-meta';
    meta.textContent = `${MATCH_LABEL[rule.match] || rule.match} · 回复：${rule.reply}`;
    main.appendChild(kw);
    main.appendChild(meta);
    li.appendChild(main);

    // 删除
    const del = document.createElement('button');
    del.className = 'btn small danger';
    del.textContent = '删除';
    del.addEventListener('click', async () => {
      app.rules = app.rules.filter((r) => r.id !== rule.id);
      await persistRules();
    });
    li.appendChild(del);

    ul.appendChild(li);
  }
}

function showRuleError(msg) {
  $('rule-error').textContent = msg || '';
}

async function persistRules() {
  const res = await call('save_rules', { rules: app.rules });
  if (!res.ok) {
    showRuleError('保存失败：' + res.error);
    await loadRules();
    return;
  }
  showRuleError('');
  app.rules = res.data;
  renderRules();
}

$('rule-form').addEventListener('submit', async (event) => {
  event.preventDefault();
  const rawKeywords = $('input-keywords').value.trim();
  const reply = $('input-reply').value.trim();
  if (!rawKeywords) {
    showRuleError('请填写关键词');
    return;
  }
  if (!reply) {
    showRuleError('请填写回复内容');
    return;
  }
  const keywords = rawKeywords
    .split(/[,，\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);
  const next = app.rules.concat([
    { id: '', enabled: true, match: $('input-match').value, keywords, reply },
  ]);
  const res = await call('save_rules', { rules: next });
  if (!res.ok) {
    showRuleError('保存失败：' + res.error);
    return;
  }
  showRuleError('');
  app.rules = res.data;
  renderRules();
  $('input-keywords').value = '';
  $('input-reply').value = '';
  await refreshOverview();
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
  const logs = await call('get_logs');
  if (logs.ok && Array.isArray(logs.data)) {
    $('log-box').innerHTML = '';
    for (const item of logs.data) appendLog(item.text, item.time);
  }
  // 定时刷新状态（机器人回复计数、登录状态变化等）
  setInterval(refreshOverview, 5000);
})();