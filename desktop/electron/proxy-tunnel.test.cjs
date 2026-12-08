const test = require('node:test');
const assert = require('node:assert/strict');
const net = require('node:net');
const { connectViaProxy } = require('./proxy-tunnel.cjs');

function listenLocal(handler) {
  return new Promise(resolve => {
    const srv = net.createServer(handler);
    srv.listen(0, '127.0.0.1', () => resolve(srv));
  });
}

test('proxy-tunnel: HTTP CONNECT with Basic auth and extra bytes', async () => {
  let seenReq = '';
  const srv = await listenLocal(sock => {
    sock.on('data', d => {
      seenReq += d.toString('latin1');
      if (seenReq.includes('\r\n\r\n')) {
        sock.write('HTTP/1.1 200 Connection Established\r\n\r\nPAYLOAD');
      }
    });
  });
  try {
    const { port } = srv.address();
    const { sock, extra } = await connectViaProxy({
      type: 'http',
      host: '127.0.0.1',
      port,
      user: 'u',
      pass: 'p',
      targetHost: '10.0.0.5',
      targetPort: 22,
    });
    sock.destroy();
    assert.ok(seenReq.startsWith('CONNECT 10.0.0.5:22 HTTP/1.1\r\n'));
    assert.ok(seenReq.includes(`Proxy-Authorization: Basic ${Buffer.from('u:p').toString('base64')}`));
    assert.equal(extra.toString('utf8'), 'PAYLOAD');
  } finally {
    await new Promise(r => srv.close(r));
  }
});

test('proxy-tunnel: HTTP CONNECT rejects non-200 status', async () => {
  const srv = await listenLocal(sock => {
    sock.once('data', () => sock.write('HTTP/1.1 407 Proxy Authentication Required\r\n\r\n'));
  });
  try {
    const { port } = srv.address();
    await assert.rejects(
      () => connectViaProxy({ type: 'http', host: '127.0.0.1', port, targetHost: '10.0.0.5', targetPort: 22 }),
      /rejected CONNECT.*407/
    );
  } finally {
    await new Promise(r => srv.close(r));
  }
});

test('proxy-tunnel: SOCKS5 username/password auth and connect', async () => {
  const srv = await listenLocal(sock => {
    let step = 0;
    sock.on('data', d => {
      if (step === 0) {
        step = 1;
        sock.write(Buffer.from([0x05, 0x02])); // require user/pass auth
      } else if (step === 1) {
        step = 2;
        assert.equal(d[0], 0x01);
        sock.write(Buffer.from([0x01, 0x00])); // auth ok
      } else if (step === 2) {
        step = 3;
        assert.equal(d[0], 0x05);
        assert.equal(d[1], 0x01); // CONNECT
        // Reply: VER=5, REP=0, RSV=0, ATYP=1 (IPv4 127.0.0.1:22)
        sock.write(Buffer.from([0x05, 0x00, 0x00, 0x01, 127, 0, 0, 1, 0, 22]));
      }
    });
  });
  try {
    const { port } = srv.address();
    const { sock } = await connectViaProxy({
      type: 'socks5',
      host: '127.0.0.1',
      port,
      user: 'alice',
      pass: 'secret',
      targetHost: 'example.internal',
      targetPort: 22,
    });
    sock.destroy();
  } finally {
    await new Promise(r => srv.close(r));
  }
});

test('proxy-tunnel: rejects unsupported proxy type', async () => {
  await assert.rejects(
    () => connectViaProxy({ type: 'ftp', host: '127.0.0.1', port: 1, targetHost: 'x', targetPort: 22 }),
    /Unsupported proxy type/
  );
});
