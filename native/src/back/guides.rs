//! What an agent needs only now and then stays out of its instructions: every word there is read again with every request. The instructions
//! name the subject and when it matters; the text lies in `.dispatch/guides/<subject>.md`, and the agent reads it when it gets there.
use super::{engine::Engine, js};
use std::fs;

const BROWSER: &str = "agent-browser (CLI) drives the user's own browser through the Dispatch extension (or else Dispatch's own Chrome), where the user's sign-ins stay (click, fill forms, signed-in sites). Use it only when the user or your lead asks for a browser; for search and reading use your web tools.\n\n- Run dispatch browser start first, and agent-browser skills get core once before the first use.\n- If a site needs a sign-in, ask the user to sign in there once.\n- Save tokens: read pages with agent-browser snapshot -i (text with refs to click) and get text; take a screenshot only when the text is not enough (a canvas, a chart, a layout to check, or you are stuck).\n";
const TELEGRAM: &str = "- Send a file: dispatch telegram send --text \"<message>\" --file <path>\n- Change the bot's profile: dispatch telegram profile [--photo <jpg|png>] [--name \"<name>\"] [--description \"<text>\"] [--about \"<short text>\"]\n- Only the boss: hand Telegram to another agent with dispatch telegram owner <agent>, back with dispatch telegram owner boss.\n";
const PLUGINS: &str = "Long plugin jobs (video, image, audio generation, exports): plugins do not call back when a job finishes, so do not end your turn while a job you started is running. Poll its status tool at a calm pace with a shell sleep between checks (about 30s, then 60s, then every 60-90s), and stop after about 20 minutes to tell your lead.\n\nFiles for plugins: remote plugins cannot read local files, so use the plugin's upload tool if it accepts file content (base64) or a URL. If it only accepts a public URL and none exists, ask the user instead of guessing.\n";
const SPECIAL: &str = "- Media work (images, video, audio, music, 3D): an agent with the `comfyui` tool. It can search ComfyUI's official templates, download the models a template needs and run the workflow; ComfyUI starts automatically when needed, and results appear under Outputs for the user. Tell that agent to call comfy_stop when the media work is finished, so the GPU is free.\n- 3D model work in Blender (cleanup, remesh, UVs, baking, materials, export to FBX/glTF for the game): an agent with the `blender` tool; Blender opens by itself when needed.\n- Unreal Engine work (Blueprints, actors, levels, C++, automation tests): an agent with the `unreal` tool. It works through the open Unreal editor, so if its tools fail, tell the user to open the project from Tools > Unreal Engine.\n- Voice work (voice cloning, speech and narration, voice design, transcription): an agent with the `voicestudio` tool. VoiceStudio starts on demand and the audio it produces appears under Outputs.\n";
const BOARD: &str = "When the user asks to group or sort their skills, edit \"board\" in ~/.dispatch/skills-settings.json (keep the other keys):\n\n{\"groups\":[{\"id\":\"<short id>\",\"name\":\"<group>\"}],\"assign\":{\"<skill key>\":\"<group id>\"}}\n\nA skill key is c:<id> for skills Claude Code or Codex load (id = provider:kind:plugin:folder, e.g. c:claude:user::seo-audit; read the current file first to see existing keys) or d:<scope>:<name> for skills installed with Dispatch. The Skills page shows the change when it is opened again.\n";

impl Engine {
    /// The line about the guides for this agent. The files are written first; where that fails the agent gets the texts themselves.
    pub(crate) fn guides(&self, name: &str, browser: bool, apps: bool) -> String {
        let mut l: Vec<(&str, &str, String)> = vec![("diagrams", "before you draw one in a reply; only when a picture teaches more than a few sentences would, never for lists, short answers or status reports, at most one per reply", self.diagram_help())];
        if browser { l.push(("browser", "before you use agent-browser, the CLI that drives the user's own signed-in browser; only when the user or your lead asks for a browser", BROWSER.into())); }
        if apps { l.push(("plugins", "before you start a long job in a connected app or give it a file; never end your turn while such a job runs", PLUGINS.into())); }
        if name == "boss" {
            l.push(("schedules", "when the user asks for repeated or timed work; Dispatch has its own schedules (dispatch schedule), so use no cron and no task scheduler", super::engine_agent::SCHEDULE_HELP.into()));
            l.push(("special-tools", "before you give an agent media, voice, Blender or Unreal work", SPECIAL.into()));
            l.push(("skill-board", "when the user asks to group or sort their skills on the Skills page of Dispatch", BOARD.into()));
        }
        let dir = self.dot().join("guides"); let telegram = ("telegram", "", TELEGRAM.to_string());
        let kept = |(id, _, text): &(&str, &str, String)| { let f = dir.join(format!("{id}.md")); js::read_text(&f).is_some_and(|old| old == *text) || js::write_over(&f, text.as_bytes()).is_ok() };
        if self.demo || fs::create_dir_all(&dir).is_ok() && l.iter().chain([&telegram]).all(kept) {
            format!("\nGuides: read the file in {} when its moment comes, not earlier:\n{}", dir.display(), l.iter().map(|(id, when, _)| format!("- {id}.md: {when}.")).collect::<Vec<_>>().join("\n"))
        } else { l.iter().map(|(id, _, text)| format!("\n{id}: {}", text.trim())).collect() }
    }
    pub(crate) fn guide_file(&self, id: &str) -> String { self.dot().join("guides").join(format!("{id}.md")).display().to_string() }
}

#[cfg(test)]
mod tests {
    #[test]
    fn rare_subjects_are_named_and_their_text_is_in_a_file() {
        let root = std::env::temp_dir().join(super::js::uuid()); std::fs::create_dir_all(&root).unwrap();
        let (e, _) = crate::back::engine::isolated_test_engine(&root, Default::default());
        let boss = e.guides("boss", true, true); let worker = e.guides("coder", false, false);
        for id in ["diagrams", "browser", "plugins", "schedules", "special-tools", "skill-board"] {
            assert!(boss.contains(&format!("- {id}.md: ")), "{id}"); assert!(std::fs::metadata(e.guide_file(id)).unwrap().len() > 200, "{id}");
        }
        assert!(std::path::Path::new(&e.guide_file("telegram")).exists());
        assert!(worker.contains("diagrams.md") && !worker.contains("browser.md") && !worker.contains("schedules.md") && !worker.contains("skill-board.md"));
        assert!(boss.len() < 1400 && worker.len() < 500, "{} {}", boss.len(), worker.len());
        // Without a place for the files nothing may be lost.
        std::fs::remove_dir_all(e.dot().join("guides")).unwrap(); std::fs::write(e.dot().join("guides"), "in the way").unwrap();
        assert!(e.guides("boss", true, true).contains("dispatch schedule add"));
        let _ = std::fs::remove_dir_all(root);
    }
}
