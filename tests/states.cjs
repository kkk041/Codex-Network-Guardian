const test = require('node:test');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const read = file => readFileSync(path.join(__dirname, '..', file), 'utf8');
const { guardianStates, guardianState } = vm.runInNewContext(
  read('ui/states.js') + '\n;({ guardianStates, guardianState })',
);
function status({ lane, diagnostics, ...overrides } = {}, now = 100) {
  return guardianState({
    core: true, feeds: [{}], enabled: true, running: true, dns: true,
    provider: 'api.example.com', codex: true, ready: true, lastConfirmed: 100,
    diagnostics: { entry: true, ...diagnostics },
    lane: { verified: true, available: 1, total: 1, tested: 1, ...lane },
    ...overrides,
  }, now);
}

test('the widget names connection, standby and optimization states consistently', () => {
  const labels = {
    active: '连接正常', idle: '线路待命中', waiting: '等待启动 Codex',
    first: '等待首次连接', preparing: '正在选择线路', slow: '正在优化线路',
    retry: '正在重新检测', failed: '暂无可用线路', off: '未开启优化',
  };
  for (const [id, label] of Object.entries(labels)) assert.equal(guardianStates[id].label, label);
});

test('only a confirmed route turns idle, starting at 30 seconds', () => {
  assert.equal(status({}, 129), 'active');
  assert.equal(status({}, 130), 'idle');
  assert.equal(status({}, 3600), 'idle');
  assert.equal(status({ lastConfirmed: 3600 }, 3600), 'active');
  for (const lastConfirmed of [null, undefined, 0, 101]) {
    assert.equal(status({ lastConfirmed, lane: { slow: true } }), 'first');
  }
});

test('startup, route changes and failures take priority over an old confirmation', () => {
  const cases = {
    waiting: { codex: false },
    opening: { codex: false, launching: true },
    old: { lastConfirmed: null, diagnostics: { previousRoute: true } },
    slow: { lane: { slow: true } },
    retry: { lane: { retrying: true, slow: true } },
    failed: { lane: { allFailed: true, retrying: true }, ready: false },
    checking: { diagnostics: { entry: false } },
    busy: { backoff: true },
    local: { diagnostics: { viaSwitch: true } },
    provider: { provider: null },
    dns: { dns: false },
    preparing: { ready: false },
    off: { enabled: false },
    empty: { feeds: [] },
    adding: { feeds: [], busy: true },
    missing: { core: false },
  };
  for (const [id, input] of Object.entries(cases)) assert.equal(status(input, 500), id);
  assert.equal(status({ unobserved: true }, 500), 'checking');
  assert.equal(status({ diagnostics: { previousRoute: true } }), 'active');
  assert.equal(status({ ready: false, lane: { available: 0 } }), 'retry');
  assert.equal(status({ ready: false, lane: { available: 0, tested: 0 } }), 'preparing');
  assert.deepEqual(Object.keys(guardianStates).sort(),
    [...Object.keys(cases), 'active', 'idle', 'first', 'alert'].sort());
});

test('the portable guide explains every widget label and what to do', () => {
  const guide = read('docs/使用说明.md');
  for (const [id, { label, meaning, action }] of Object.entries(guardianStates)) {
    assert.match(id, /^[a-z]{1,26}$/);
    assert.ok(label && meaning && action);
    assert.ok(guide.includes(`| ${label} | ${meaning} | ${action} |`), label);
  }
});
