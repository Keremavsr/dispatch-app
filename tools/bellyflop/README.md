# Bellyflop

Computer use for any model. Skydive's clumsy cousin: it lands every time, just not gracefully.

Bellyflop is a small MCP server (Rust, Windows) that lets an agent use the computer. Instead of sending a screenshot every step, it reads the window in front through Windows UI Automation and gives the model a short numbered list:

```
Window "Calculator" (ApplicationFrameHost.exe) 336x541
 [165] button "One"
 [159] button "Multiply by"
 [139] text "Display is 12"
```

After each action it answers with only what changed (`~ [139] text "Display is 408"`), so a whole task costs a few thousand tokens of text and no images. Models that cannot see images can use it too.

## Tools

| Tool | What it does |
|---|---|
| `look` | The window in front as a numbered list |
| `click` | Click an element by number (or x/y in the last screenshot) |
| `type` | Type text, optionally into a field; checks every character arrived |
| `key` | Keys and shortcuts: `ctrl+s`, `alt+f4`, `win+r`, `down` |
| `scroll`, `drag` | Scroll in an element, drag one onto another |
| `windows`, `focus` | List open windows, bring one forward |
| `open` | Programs, files, folders, URLs, `ms-settings:` pages; unknown names are searched in Start |
| `read` | Full text of a document or container |
| `see` | When the list is not enough: a question about the screen. With an image model chosen in Dispatch, that model looks and the agent gets only its text answer (with x,y to click); otherwise the agent gets the picture |
| `wait` | Wait, then report what changed |
| `task` | Hand a whole job to the helper agent (when chosen in Dispatch) and get its one-line report |

## Settings

Dispatch's Bellyflop screen (Tools, Bellyflop, Settings) writes `~/.dispatch/bellyflop.json`; Bellyflop rereads it before every step, so changes reach agents mid-task: image model (Claude or Codex on your own sign-in, or any custom AI provider that reads images; on Evren `qwen3.8-flash-next`), who sees pictures, whose pointer moves, pointer speed and typing pace, and goggles. The image model's key stays in Dispatch: Bellyflop sends the picture to a 127.0.0.1 bridge in Dispatch (address in `~/.dispatch/bellyflop-bridge.json`), which asks the model.

**Who does the steps.** Each step is a model call, so a long job on an expensive model adds up. With "A helper agent" chosen on the Bellyflop page, the calling agent gets only `task`: Dispatch runs the helper on the provider and model you pick (Claude Haiku by default; Codex and custom providers work too) with its own Bellyflop (`BELLYFLOP_INNER=1`) and the pilot instructions, and returns its report. The other tools then answer that `task` is the way; with "The agent itself" chosen, `task` is refused. The setting is read on every call, so it applies mid-task.

## goggles support

Some apps draw their own interface (game engines, image editors, games), so Windows lists almost none of their controls. Bellyflop reads the text of such a window with the OCR built into Windows. Download **goggles** on the Bellyflop page and it also finds the buttons, icons, links, fields and toggles in the picture, names them by the text on them and lists them by number like any other element. Icons without text are listed with their place in the window; `see` with their id tells what one is.

goggles is our own small detection model, trained by us: code at [fatihacan1/goggles](https://github.com/fatihacan1/goggles), model at [huggingface.co/fatihacan1/goggles](https://huggingface.co/fatihacan1/goggles). It runs on this computer and sends nothing anywhere.

- Choices: off (default), automatic, graphics card, processor. Any DirectX 12 graphics card works (ONNX Runtime with DirectML); CUDA is not needed.
- It is only used for windows that list fewer than 15 elements.
- It does not come with Dispatch. The Download button on the Bellyflop page fetches the model and its runtime (140 MB) and switches it on; Remove deletes them. They live in `~/.dispatch/tools/bellyflop/goggles`.
- `bellyflop goggles <file.png> [auto|gpu|cpu]` prints what it finds in a picture as JSON. `BELLYFLOP_GOGGLES` (off, auto, gpu, cpu) and `BELLYFLOP_GOGGLES_DIR` override the setting and the folder.

## Safety and feel

- Bellyflop has its own pointer, an orange arrow with a name tag, that glides on a curved, eased path; your pointer stays where you left it and the real one only visits the target for the instant of a click. A frame marks the element in use, a label says what happens, and a ring shows each click. A chip at the top names the current step.
- Move the mouse, press a key, or press Esc during an action and Bellyflop stops at once and tells the model `STOPPED`.
- Before each click it checks that the point really lands on the element, not on a window covering it.
- The model is told to ask before anything that cannot be undone or reaches other people.

## Build

```
cargo build --release
```

Dispatch's `npm run build:core` builds it and copies `bellyflop.exe` into `desktop/resources/bin`. Turn it on for an agent in Agent templates, under Tools, or use the built-in `pilot` template.

`bellyflop look [seconds]` prints the window in front, for testing. `BELLYFLOP_SNAP_DIR=<dir>` with `BELLYFLOP_SHOW_IN_CAPTURE=1` saves a picture at every click, overlay included, for demos.

## Releasing a new Bellyflop (without a Dispatch release)

Bump `version` in `Cargo.toml`, commit, then:

```
cargo build --release
gh release create bellyflop-vX.Y.Z target/release/bellyflop.exe --prerelease --title "Bellyflop X.Y.Z" --notes "..."
```

It must stay a pre-release so it never becomes Dispatch's "latest". Installed Dispatch apps pick it up within hours (checked at start and every 6 hours) and use it from the next start. Dispatch releases still bundle a copy; the app uses whichever is newer.
