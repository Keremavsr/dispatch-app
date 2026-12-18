const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const vpns = require('./vpns.cjs');

test('vpns: parseWireGuardConfig strips secrets/ignored keys and validates required sections', () => {
  const raw = [
    '[Interface]',
    'PrivateKey = SECRET_PRIV',
    'Address = 10.0.0.2/24',
    'PreUp = echo evil',
    'PostDown = echo evil',
    '[Peer]',
    'PublicKey = PUB_KEY',
    'PresharedKey = SECRET_PSK',
    'Endpoint = 1.2.3.4:51820',
  ].join('\n');

  const parsed = vpns.parseWireGuardConfig(raw);
  assert.equal(parsed.secrets.privateKey, 'SECRET_PRIV');
  assert.equal(parsed.secrets.presharedKey, 'SECRET_PSK');
  assert.ok(!parsed.redactedConfig.includes('SECRET_PRIV'));
  assert.ok(!parsed.redactedConfig.includes('SECRET_PSK'));
  assert.ok(!parsed.redactedConfig.includes('PreUp'));
  assert.ok(!parsed.redactedConfig.includes('PostDown'));
  assert.ok(parsed.redactedConfig.includes('PublicKey = PUB_KEY'));

  assert.throws(() => vpns.parseWireGuardConfig('[Interface]\nAddress = 10.0.0.2/24'), /\[Interface\] and \[Peer\]/);
  assert.throws(() => vpns.parseWireGuardConfig('[Interface]\n[Peer]\nPublicKey = x'), /PublicKey and Endpoint/);
});

test('vpns: buildWireproxyConfig binds TCPClientTunnel only to 127.0.0.1', () => {
  const out = vpns.buildWireproxyConfig(
    '[Interface]\nAddress = 10.0.0.2/24\n[Peer]\nPublicKey = PUB\nEndpoint = 1.2.3.4:51820',
    { privateKey: 'PRIV', presharedKey: 'PSK' },
    [{ localPort: 41234, targetHost: '10.0.0.10', targetPort: 22 }]
  );
  assert.ok(out.includes('PrivateKey = PRIV'));
  assert.ok(out.includes('PresharedKey = PSK'));
  assert.ok(out.includes('BindAddress = 127.0.0.1:41234'));
  assert.ok(out.includes('Target = 10.0.0.10:22'));
  assert.ok(!out.includes('0.0.0.0'));
});

test('vpns: store validates proxy/jump/wireguard configs and redacts secrets', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dispatch-vpns-'));
  try {
    const store = vpns.create(path.join(dir, 'vpns.json'), {
      seal: s => 'sealed:' + s,
      unseal: s => s.replace(/^sealed:/, ''),
    });

    assert.throws(() => store.save({ name: 'bad', type: 'proxy', protocol: 'socks5', host: 'bad host;rm', port: 1080 }), /valid proxy host/i);
    assert.throws(() => store.save({ name: 'badp', type: 'proxy', protocol: 'socks5', host: '127.0.0.1', port: 70000 }), /1-65535/);
    assert.throws(() => store.save({ name: 'badj', type: 'jump', host: '-oProxyCommand=x', port: 22 }), /valid jump host/i);

    const saved = store.save({ name: 'corp-proxy', type: 'proxy', protocol: 'socks5', host: '127.0.0.1', port: 1080, user: 'alice', password: 'pw' });
    assert.equal(saved.hasPassword, true);
    assert.equal('secret' in saved, false);
    assert.equal(store.list().length, 1);

    store.remove(saved.id);
    assert.equal(store.list().length, 0);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test('vpns: wireproxyAsset maps platforms and architectures', () => {
  assert.deepEqual(vpns.wireproxyAsset('win32', 'x64'), { asset: 'wireproxy_windows_amd64.tar.gz', binName: 'wireproxy.exe' });
  assert.deepEqual(vpns.wireproxyAsset('darwin', 'arm64'), { asset: 'wireproxy_darwin_arm64.tar.gz', binName: 'wireproxy' });
  assert.deepEqual(vpns.wireproxyAsset('linux', 'x64'), { asset: 'wireproxy_linux_amd64.tar.gz', binName: 'wireproxy' });
  assert.throws(() => vpns.wireproxyAsset('freebsd', 'x64'), /Unsupported platform/);
});
