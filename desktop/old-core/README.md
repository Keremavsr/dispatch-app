# The old core (frozen)

Dispatch up to 0.2.0 ran this JavaScript core in Electron and later in Node. Since 0.2.1 the whole core is Rust (`native/src/back`),
and nothing here is built, shipped or started by the app.

It stays only as the reference the parity tests compare the Rust core against: `node --test native/tests/parity/`. Do not change it;
delete it together with `native/tests/parity` once the parity suite is no longer wanted.
