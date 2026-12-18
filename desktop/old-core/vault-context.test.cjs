const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs'), os = require('node:os'), path = require('node:path');
const V = require('./vault.cjs');
const C = require('./vault-context.cjs');
const { create } = require('./memory.cjs');

const tmp = () => fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-l0-'));
const put = (root, rel, text) => { const f = path.join(root, ...rel.split('/')); fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, text); return f; };
const rm = d => fs.rmSync(d, { recursive: true, force: true, maxRetries: 10, retryDelay: 50 });

test('companion views: scoped rules, newest card, active threads, newest journal entry', () => {
  const rules = '- Genel kural.\n- [kapsam: billsieve] Yalnız billsieve.\n  alt satır\n- [kapsam: genel] Herkese.\n- [scope: hoops, billsieve] İkisine.\n';
  assert.equal(C.filterScoped(rules, 'Hoops'), '- Genel kural.\n- [kapsam: genel] Herkese.\n- [scope: hoops, billsieve] İkisine.\n');
  assert.equal(C.filterScoped(rules, ''), rules);
  assert.equal(C.topCard('# Last\n\n## 2026-12-12 10:00 · a · 1\n**Karar:** x\n\n## 2026-12-11 · b\neski\n\n## Önceki\n- y'), '## 2026-12-12 10:00 · a · 1\n**Karar:** x');
  assert.equal(C.activeThreads('# T\n## Aktif\n### A\nDurum\n## Kapanan\n### B'), '### A\nDurum');
  assert.equal(C.newestJournal('## 2026-12-01\nbir\n## 2026-12-10\niki\n## 2026-12-05\nüç'), '## 2026-12-10\niki');
});

test('clipping: rules drop reasons first, never half an item, and the marker names the file', () => {
  const rules = Array.from({ length: 80 }, (_, i) => `- **kural:** Kural ${i}. **neden:** ${'gerekçe '.repeat(8)}`).join('\n');
  const lean = C.clip(rules, 1200, 'C:/Beyin/Ana/Kurallar.md', 'rules');
  assert.doesNotMatch(lean, /neden/);
  assert.match(lean, /Kural 0\./); assert.match(lean, /Kural 79\./, 'head and tail kept');
  assert.match(lean, /\[clipped: \d+ characters left out; read C:\/Beyin\/Ana\/Kurallar\.md\]/);
  assert.ok(lean.length <= 1200);
  for (const line of lean.split('\n')) assert.ok(/^- \*\*kural:\*\* Kural \d+\.$/.test(line) || /^\[clipped/.test(line), line);
  const sizes = C.allocate([{ text: 'x'.repeat(5000), w: 0.4 }, { text: 'y'.repeat(100), w: 0.08 }, { text: 'z'.repeat(5000), w: 0.15 }], 3000);
  assert.equal(sizes[1], 100, 'a short file is shown whole'); assert.ok(sizes.reduce((a, b) => a + b) <= 3000); assert.ok(sizes[0] > sizes[2]);
});

function vaultFixture(root) {
  put(root, 'Ana/Core.md', '# Core\n\nKerem, Türkçe.\n');
  put(root, 'Ana/Kurallar.md', '---\ntitle: Kurallar\n---\n# Kurallar\n\n- Push yalnız Kerem isteyince.\n- [kapsam: billsieve] billsieve testleri önce.\n- [kapsam: hoops] Hoops oyun kuralı.\n');
  put(root, 'Ana/Last-Session.md', '# Last-Session\n\n## 2026-12-12 09:00 · ortak-beyin · abcd1234\n**Açık:** kasa\n\n## 2026-12-10 · eski\neski kart\n');
  put(root, 'Ana/Threads.md', '# Threads\n## Aktif\n### Kasa\n**Durum:** kod\n## Kapanan\n### Eski iş\n');
  put(root, 'projeler/billsieve/Kurallar.md', '# Kurallar\n\n- Fiş görselleri D diskinde.\n');
  put(root, 'projeler/billsieve/Last-Session.md', '## 2026-12-11 · billsieve\nOCR denendi.\n');
  put(root, 'projeler/hoops/hafiza/oyun-dongusu.md', '---\n{"name": "oyun-dongusu", "kind": "pattern", "summary": "Sabit adımlı oyun döngüsü", "updated_at": "2026-12-01"}\n---\n# oyun-dongusu\n\n- 60 Hz\n');
  put(root, 'knowledge/dersler/junction.md', '---\nkind: lesson\npinned: true\nsummary: Git deposundaki klasörü taşıma, junction kur\n---\n# junction\n');
  put(root, 'projeler/billsieve/hafiza/kendi-dersi.md', '---\n{"name": "kendi-dersi", "kind": "lesson", "summary": "Bu projenin dersi"}\n---\n# kendi-dersi\n');
}

test('L0 build: main and project files, other projects\' lessons, budget and markers', () => {
  const root = tmp(), state = tmp();
  let v;
  try {
    vaultFixture(root);
    v = V.open({ root, stateDir: state });
    const o = C.build(v, { project: 'billsieve', budgetTokens: 3000, sharedBudgetTokens: 400 });
    assert.match(o.text, /### Ana\/Kurallar\.md\n# Kurallar\n\n- Push yalnız Kerem isteyince\.\n- \[kapsam: billsieve\] billsieve testleri önce\./);
    assert.doesNotMatch(o.text, /Hoops oyun kuralı/, 'another project\'s scoped rule stays out');
    assert.match(o.text, /## 2026-12-12 09:00 · ortak-beyin · abcd1234\n\*\*Açık:\*\* kasa/); assert.doesNotMatch(o.text, /eski kart/);
    assert.match(o.text, /### Kasa\n\*\*Durum:\*\* kod/); assert.doesNotMatch(o.text, /Eski iş/);
    assert.match(o.text, /### projeler\/billsieve\/Kurallar\.md\n# Kurallar\n\n- Fiş görselleri D diskinde\./);
    assert.match(o.text, /## Lessons from other projects\n- junction \[lesson, global\]: Git deposundaki klasörü taşıma, junction kur\n- oyun-dongusu \[pattern, hoops\]: Sabit adımlı oyun döngüsü\n/);
    assert.doesNotMatch(o.text, /kendi-dersi/, 'own project\'s lessons are not "from other projects"');
    const small = C.build(v, { project: 'billsieve', budgetTokens: 60, sharedBudgetTokens: 18 });
    assert.match(small.text, /read .*(Kurallar|Core|Last-Session|Threads)\.md\]/, 'a clipped or left-out file names its path');
    assert.match(small.text, /1 more; memory_search finds them\./);
    assert.equal(C.build(v, { project: 'billsieve', sharedBudgetTokens: 0 }).text.includes('Lessons from other projects'), false);
  } finally { v?.close(); rm(root); rm(state); }
});

test('files Claude Code already loads through CLAUDE.md (also through a junction) are not repeated', () => {
  const root = tmp(), state = tmp(), home = tmp(), ws = tmp();
  try {
    vaultFixture(root);
    fs.mkdirSync(path.join(home, '.claude'), { recursive: true });
    fs.symlinkSync(path.join(root, 'Ana'), path.join(home, '.claude', 'beyin'), 'junction');
    put(home, '.claude/CLAUDE.md', '# Genel\n@~/.claude/beyin/Core.md\n@~/.claude/beyin/Kurallar.md\n```\n@~/.claude/beyin/Threads.md\n```\n');
    put(ws, 'CLAUDE.md', 'Proje\n@beyin/Kurallar.md\n');
    fs.symlinkSync(path.join(root, 'projeler', 'billsieve'), path.join(ws, 'beyin'), 'junction');
    const loaded = C.claudeImports([path.join(home, '.claude', 'CLAUDE.md'), path.join(ws, 'CLAUDE.md')], home);
    assert.equal(loaded.size, 3);
    const v = V.open({ root, stateDir: state });
    const o = C.build(v, { project: 'billsieve', alreadyLoaded: loaded });
    assert.deepEqual(o.loaded, ['Ana/Core.md', 'Ana/Kurallar.md', 'projeler/billsieve/Kurallar.md']);
    assert.doesNotMatch(o.text, /Push yalnız Kerem/); assert.match(o.text, /Already loaded from CLAUDE\.md, not repeated: Ana\/Core\.md/);
    assert.match(o.text, /### Ana\/Threads\.md/, 'an import inside a code fence does not count');
    v.close();
    // Through memory.cjs: vault on, Claude provider
    const gdir = path.join(home, '.dispatch'), pdir = path.join(ws, '.dispatch');
    put(home, '.dispatch/memory-global.json', JSON.stringify({ vaultEnabled: true, vaultPath: root }));
    put(ws, '.dispatch/memory-project.json', JSON.stringify({ vaultProject: 'billsieve' }));
    const m = create({ globalDir: gdir, projectDir: pdir });
    const claude = m.promptText({ provider: 'claude', home }), codex = m.promptText({ provider: 'codex', home });
    assert.doesNotMatch(claude, /Push yalnız Kerem/); assert.match(codex, /Push yalnız Kerem/);
    assert.match(claude, /one Markdown vault for every project/); assert.match(claude, /project "billsieve"/);
    m.vault.close();
  } finally { for (const d of [root, state, home, ws]) rm(d); }
});
