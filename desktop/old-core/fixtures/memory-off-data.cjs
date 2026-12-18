// Made-up memory for the vault-off golden test (memory-off.json); fixed timestamps so the index is stable.
const fs = require('node:fs'), path = require('node:path');
const line = o => JSON.stringify(o);
const project = [
  line({ type: 'entity', name: 'deploy', entityType: 'convention', observations: ['Tags release', 'Main only'], summary: 'Deploy from main', pinned: true, updatedAt: '2026-01-02T10:00:00.000Z' }),
  line({ type: 'entity', name: 'tests', entityType: 'fact', observations: ['E2E uses playwright'], summary: '', pinned: false, updatedAt: '2026-01-03T10:00:00.000Z' }),
  line({ type: 'relation', from: 'tests', to: 'deploy', relationType: 'gates' }),
].join('\n') + '\n';
const global = line({ type: 'entity', name: 'user', entityType: 'user', observations: ['Writes Turkish'], summary: 'Turkish', pinned: false, updatedAt: '2026-01-01T10:00:00.000Z' }) + '\n';
const patches = [{}, { askBeforeSave: false }, { bossCanWrite: false, includeGlobal: false }, { autoInject: false }, { budgetTokens: 20 }, { projectEnabled: false }];
// Writes the data and the settings (global keys and project keys split as the app saves them) into root.
function write(root, patch) {
  const globalDir = path.join(root, 'home', '.dispatch'), projectDir = path.join(root, 'ws', '.dispatch');
  fs.rmSync(path.join(root, 'home'), { recursive: true, force: true }); fs.rmSync(path.join(root, 'ws'), { recursive: true, force: true });
  fs.mkdirSync(path.join(globalDir, 'memory'), { recursive: true }); fs.mkdirSync(path.join(projectDir, 'memory'), { recursive: true });
  fs.writeFileSync(path.join(globalDir, 'memory', 'global.jsonl'), global);
  fs.writeFileSync(path.join(projectDir, 'memory', 'project.jsonl'), project);
  const projectKeys = ['projectEnabled', 'includeGlobal'];
  const g = Object.fromEntries(Object.entries(patch).filter(([k]) => !projectKeys.includes(k))), p = Object.fromEntries(Object.entries(patch).filter(([k]) => projectKeys.includes(k)));
  if (Object.keys(g).length) fs.writeFileSync(path.join(globalDir, 'memory-global.json'), JSON.stringify(g));
  if (Object.keys(p).length) fs.writeFileSync(path.join(projectDir, 'memory-project.json'), JSON.stringify(p));
  return { globalDir, projectDir, log: '' };
}
module.exports = { patches, write };
