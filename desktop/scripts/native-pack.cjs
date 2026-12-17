// Dispatch.exe becomes the Rust window; Electron's program stays next to it as DispatchCore.exe.
const fs = require('node:fs'), path = require('node:path'), os = require('node:os');
exports.default = async ({ appOutDir, packager, arch }) => {
  const exe = path.join(appOutDir, 'Dispatch.exe'), core = path.join(appOutDir, 'DispatchCore.exe');
  const target = process.env.CARGO_TARGET_DIR || [path.join(os.homedir(), '.cache', 'dispatch-native-target'), path.join(__dirname, '../../native/target')].find(d => fs.existsSync(path.join(d, 'release'))) || '';
  const rust = process.env.DISPATCH_NATIVE_EXE || path.join(target, 'release', 'dispatch-native.exe');
  if (!fs.existsSync(rust)) throw new Error(`Build the window first (cargo build --release in native/): ${rust}`);
  if (fs.readFileSync(rust).includes('vcruntime140')) throw new Error('This window needs the Visual C++ runtime, which many computers do not have. Build it with: npm run dist:native');
  fs.renameSync(exe, core); fs.copyFileSync(rust, exe);
  // electron-builder gives Dispatch.exe its icon and version after this step; the core gets the same ones here.
  if (packager.signAndEditResources) await packager.signAndEditResources(core, arch, appOutDir, 'DispatchCore', null);
};
