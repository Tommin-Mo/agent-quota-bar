function sampleTime(value) {
  if (typeof value !== 'string') return null;
  const time = new Date(value);
  return time <= Date.now() ? time : null;
}

function localTime(time) {
  if (!time) return '时间未知';
  const today = new Date();
  const clock = time.toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
  if (time.toDateString() === today.toDateString()) return clock;
  const year = time.getFullYear() === today.getFullYear() ? '' : time.getFullYear() + '/';
  return year + (time.getMonth() + 1) + '/' + time.getDate() + ' ' + clock;
}

async function load() {
  const list = document.getElementById('list');
  let connected = false;
  try {
    const res = await fetch('http://127.0.0.1:17890/snapshot', { cache: 'no-store' });
    connected = true;
    const data = await res.json();
    if (!res.ok || data.ok === false || !Array.isArray(data.providers)) throw new Error('unavailable');
    const providers = (data.providers || []).filter(p => p.presentation?.visible !== false && p.status !== 'disabled');

    list.innerHTML = '';
    if (!providers.length) list.textContent = '没有启用的服务';
    // Older bridges expose only the batch time. Never use it to date a
    // missing observation from a bridge that supplies individual timestamps.
    let latest = providers.length && !providers.some(p => 'sampledAt' in p)
      ? sampleTime(data.sampledAt || data.updatedAt) : null;
    for (const p of providers) {
      const sampled = p.status === 'error' || p.status === 'unconfigured' ? null : sampleTime(p.sampledAt);
      if (sampled && (!latest || sampled > latest)) latest = sampled;
      const fallback = p.status === 'error' ? '获取失败' : p.status === 'unconfigured' ? '未配置' : '暂无额度数据';
      const value = p.presentation?.primary || fallback;
      const row = document.createElement('div');
      row.className = 'row';
      row.innerHTML = '<span class="name"></span><span class="reading"><span class="val"></span><span class="note muted"></span></span>';
      row.querySelector('.name').textContent = p.name;
      row.querySelector('.val').textContent = value;
      if (sampled) row.title = sampled.toLocaleString('zh-CN');
      if (p.stale || p.refreshFailed) {
        row.querySelector('.note').textContent = (p.refreshFailed ? '刷新失败 · 缓存 ' : '缓存 ') + localTime(sampled);
      }
      list.appendChild(row);
    }
    document.getElementById('time').textContent = latest ? '最近更新 ' + localTime(latest) : '';
  } catch {
    document.getElementById('time').textContent = '';
    list.textContent = connected ? '额度读取失败，稍后会重试。' : '无法连接本机额度服务。';
  }
}
load();
setInterval(load, 30000);
