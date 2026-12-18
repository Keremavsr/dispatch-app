const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const lsp = require('./lsp-servers.cjs');

test('lsp-servers: targetOf, keepFlag, and expand handle cross-compiler flags and @files', () => {
  assert.deepEqual(lsp.targetOf('/opt/xtensa-esp32-elf-gcc'), ['--target=i386-unknown-none-elf']);
  assert.deepEqual(lsp.targetOf('riscv32-esp-elf-gcc.exe'), ['--target=riscv32-unknown-elf']);
  assert.deepEqual(lsp.targetOf('arm-none-eabi-gcc'), ['--target=arm-none-eabi']);
  assert.deepEqual(lsp.targetOf('avr-gcc'), ['--target=avr']);
  assert.deepEqual(lsp.targetOf('clang'), []);

  assert.equal(lsp.keepFlag('-std=c++17'), true);
  assert.equal(lsp.keepFlag('-DFOO=1'), true);
  assert.equal(lsp.keepFlag('-Werror'), false);

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-lsp-'));
  try {
    fs.writeFileSync(path.join(dir, 'flags.rsp'), '-DFROM_RSP=1 "-std=c11"', 'utf8');
    assert.deepEqual(lsp.expand(['-Wall', '@flags.rsp'], dir), ['-Wall', '-DFROM_RSP=1', '"-std=c11"']);
    assert.deepEqual(lsp.expand(['@missing.rsp'], dir), []);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('lsp-servers: rootFor, pioEnvs, databases, cOptions, setChoice, and resolveChoice', () => {
  const ws = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-lsp-ws-'));
  try {
    const fw = path.join(ws, 'firmware');
    const src = path.join(fw, 'src');
    const buildDir = path.join(fw, 'build');
    fs.mkdirSync(src, { recursive: true });
    fs.mkdirSync(buildDir, { recursive: true });
    fs.writeFileSync(path.join(fw, 'platformio.ini'), '[platformio]\ndefault_envs = esp32dev\n[env:uno]\n[env:esp32dev]\n', 'utf8');
    fs.writeFileSync(path.join(src, 'CMakeLists.txt'), '', 'utf8');
    fs.writeFileSync(path.join(buildDir, 'compile_commands.json'), '[]', 'utf8');

    // PlatformIO root wins over nested CMakeLists.txt
    assert.equal(lsp.rootFor('cpp', ws, path.join(src, 'main.cpp')), fw);
    assert.deepEqual(lsp.pioEnvs(fw), ['uno', 'esp32dev']);
    assert.deepEqual(lsp.databases(fw), ['build']);

    assert.equal(lsp.resolveChoice(ws, fw), 'pio:esp32dev');
    lsp.setChoice(ws, fw, 'db:build');
    assert.equal(lsp.resolveChoice(ws, fw), 'db:build');
    lsp.setChoice(ws, fw, 'auto');
    assert.equal(lsp.resolveChoice(ws, fw), 'pio:esp32dev');
  } finally {
    fs.rmSync(ws, { recursive: true, force: true });
  }
});
