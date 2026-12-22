package capabilities

import (
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func write(t *testing.T, path, text string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
}

const toolsJSON = `[
 {"id":"n8n","name":"n8n","command":"secret-start --token=SHOULD-NOT-LEAK","cwd":"C:/x","note":"Local n8n. Check http://127.0.0.1:5678/healthz?key=abc first.","autostart":true,"agents":true},
 {"id":"social","name":"Social","command":"run.cmd","page":"http://127.0.0.1:3220","note":"Social accounts.","agents":true,"stopped":true},
 {"id":"private","name":"Private","command":"x","note":"hidden from agents","agents":false},
 {"agents":true,"id":"memo","name":"Memo","note":"Just a note, see http://localhost:9999/"},
 {"id":"","name":"broken"},
 {"agents":true,"id":"hid","name":"Hid","command":"y","page":"http://127.0.0.1:1","hidden":true}
]`

func TestLoadToolsKeepsSecretsOutAndRespectsAgentsFlag(t *testing.T) {
	g := t.TempDir()
	write(t, filepath.Join(g, "custom-tools.json"), "\xEF\xBB\xBF"+toolsJSON)
	write(t, filepath.Join(g, "tools", "n8n.log"), "Editor is now accessible")
	tools, err := LoadTools(g, false)
	if err != nil {
		t.Fatal(err)
	}
	ids := []string{}
	for _, x := range tools {
		ids = append(ids, x.ID)
	}
	if strings.Join(ids, ",") != "n8n,social,memo,hid" {
		t.Fatalf("ids = %v", ids)
	}
	n8n, _ := FindTool(tools, "N8N")
	if strings.Contains(n8n.Note, "key=abc") {
		t.Fatal("query in tool note")
	}
	if n8n.Kind != "service" || n8n.HealthURL != "http://127.0.0.1:5678/healthz" || n8n.LogAt.IsZero() || !n8n.Autostart {
		t.Fatalf("n8n = %+v", n8n)
	}
	social, _ := FindTool(tools, "Social")
	if social.Page != "http://127.0.0.1:3220" || social.HealthURL != social.Page || !social.Stopped || social.LogAt.IsZero() == false {
		t.Fatalf("social = %+v", social)
	}
	memo, _ := FindTool(tools, "memo")
	if memo.Kind != "note" || memo.Log != "" || memo.HealthURL != "http://localhost:9999/" {
		t.Fatalf("memo = %+v", memo)
	}
	hid, _ := FindTool(tools, "hid")
	if hid.Page != "" || hid.HealthURL != "" {
		t.Fatalf("a hidden page must not be shown: %+v", hid)
	}
	all, _ := LoadTools(g, true)
	if len(all) != 5 {
		t.Fatalf("all = %d", len(all))
	}
}

func TestAddressesInANoteStay(t *testing.T) {
	g := t.TempDir()
	write(t, filepath.Join(g, "custom-tools.json"), `[{"id":"yard","name":"Yard","agents":true,"note":"Local API at http://127.0.0.1:3270, no token (see http://127.0.0.1:3270/help?key=abc). Read only."}]`)
	tools, err := LoadTools(g, false)
	if err != nil || len(tools) != 1 {
		t.Fatal(err, tools)
	}
	if want := "Local API at http://127.0.0.1:3270, no token (see http://127.0.0.1:3270/help). Read only."; tools[0].Note != want {
		t.Fatalf("note = %q", tools[0].Note)
	}
}

func TestLoadToolsWithoutFile(t *testing.T) {
	tools, err := LoadTools(t.TempDir(), false)
	if err != nil || len(tools) != 0 {
		t.Fatalf("tools=%v err=%v", tools, err)
	}
}

func TestHealthURLOnlyLoopback(t *testing.T) {
	cases := map[[2]string]string{
		{"", "see https://example.com/health and http://10.0.0.2:80/"}:  "",
		{"http://192.168.1.2:80", ""}:                                   "",
		{"http://localhost:3210/", "API http://127.0.0.1:3210/health."}: "http://127.0.0.1:3210/health",
		{"http://localhost:3210/", "no address"}:                        "http://localhost:3210/",
		{"", "Health: GET http://127.0.0.1:18501/health. API /v1"}:      "http://127.0.0.1:18501/health",
		{"", "panel http://[::1]:8080/x?token=1#y"}:                     "http://[::1]:8080/",
	}
	for in, want := range cases {
		if got := healthURL(in[0], in[1]); got != want {
			t.Errorf("healthURL(%q, %q) = %q, want %q", in[0], in[1], got, want)
		}
	}
}

func TestCheck(t *testing.T) {
	ok := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(204) }))
	defer ok.Close()
	bad := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.WriteHeader(503) }))
	defer bad.Close()
	away := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "http://example.com/", http.StatusFound)
	}))
	defer away.Close()
	closed := httptest.NewServer(http.NotFoundHandler())
	gone := closed.URL
	closed.Close()

	tools := []Tool{
		{ID: "ok", Kind: "service", HealthURL: ok.URL},
		{ID: "bad", Kind: "service", HealthURL: bad.URL},
		{ID: "away", Kind: "service", HealthURL: away.URL},
		{ID: "gone", Kind: "service", HealthURL: gone},
		{ID: "off", Kind: "service", HealthURL: gone, Stopped: true},
		{ID: "nourl", Kind: "service", Log: "x.log"},
		{ID: "note", Kind: "note"},
		{ID: "far", Kind: "service", HealthURL: "http://example.com/"},
	}
	CheckAll(tools, 2*time.Second)
	want := []string{"up", "error", "up", "down", "stopped", "unknown", "n/a", "unknown"}
	for i, x := range tools {
		if x.Health == nil || x.Health.State != want[i] {
			t.Errorf("%s: %+v, want %s", x.ID, x.Health, want[i])
		}
	}
	if tools[2].Health.Status != http.StatusFound {
		t.Errorf("a redirect away from this computer must not be followed: %+v", tools[2].Health)
	}
}

func TestSearchTools(t *testing.T) {
	tools := []Tool{
		{ID: "grab", Name: "Grab", Note: "Paste a link, get the video"},
		{ID: "atolye", Name: "Atolye", Note: "video editing and sound"},
		{ID: "n8n", Name: "n8n", Note: "workflows"},
	}
	got := SearchTools(tools, "VIDEO")
	if len(got) != 2 {
		t.Fatalf("got %v", got)
	}
	if got := SearchTools(tools, "video grab"); len(got) != 1 || got[0].ID != "grab" {
		t.Fatalf("every word must match: %v", got)
	}
	if got := SearchTools(tools, "sound atolye"); got[0].ID != "atolye" {
		t.Fatalf("got %v", got)
	}
	if got := SearchTools(tools, ""); len(got) != 3 {
		t.Fatalf("empty query keeps all: %v", got)
	}
}

func TestFrontmatter(t *testing.T) {
	m := Frontmatter("\uFEFF---\r\nname: \"pdf\"\r\ndescription: Reads PDFs: text,\r\n  tables and forms.\r\nlicense: MIT\r\n---\r\nBody")
	if m["name"] != "pdf" || m["description"] != "Reads PDFs: text, tables and forms." || m["license"] != "MIT" {
		t.Fatalf("m = %v", m)
	}
	m = Frontmatter("---\nname: x\ndescription: >-\n  Folded\n  text.\n---\n")
	if m["description"] != "Folded text." {
		t.Fatalf("block = %q", m["description"])
	}
	if len(Frontmatter("no front matter")) != 0 {
		t.Fatal("expected empty")
	}
}

func skillMD(name, desc string) string {
	return "---\nname: " + name + "\ndescription: " + desc + "\n---\n# " + name + "\n"
}

func TestRootsAndScan(t *testing.T) {
	root := t.TempDir()
	home := filepath.Join(root, "home")
	ws := filepath.Join(root, "ws")
	p := Places{Global: filepath.Join(home, ".dispatch"), Project: filepath.Join(ws, ".dispatch"), Workspace: ws, Home: home, Claude: filepath.Join(home, ".claude")}
	write(t, filepath.Join(p.Project, "skills", "skills", "deploy", "SKILL.md"), skillMD("deploy", "Ships the project."))
	write(t, filepath.Join(p.Project, "skills", "disabled", "old", "SKILL.md"), skillMD("old", "Disabled one."))
	write(t, filepath.Join(p.Global, "skills", "skills", "upload", "skill.md"), skillMD("youtube-upload", "Uploads a video."))
	write(t, filepath.Join(home, ".agents", "skills", "agent-reach", "SKILL.md"), skillMD("agent-reach", "Reads many platforms."))
	write(t, filepath.Join(home, ".claude", "skills", "pdf", "SKILL.md"), skillMD("pdf", "Reads and fills PDF files."))
	write(t, filepath.Join(home, ".claude", "skills", "notes", "README.md"), "not a skill")
	write(t, filepath.Join(home, ".claude", "skills", ".hidden", "SKILL.md"), skillMD("hidden", "x"))

	roots := Roots(p)
	scopes := []string{}
	for _, r := range roots {
		scopes = append(scopes, r.Scope)
	}
	if strings.Join(scopes, ",") != "dispatch-project,dispatch-global,shared-project,claude-project,shared-user,claude-user" {
		t.Fatalf("scopes = %v", scopes)
	}
	skills := Scan(roots)
	names := []string{}
	for _, s := range skills {
		names = append(names, s.Name+"@"+s.Scope)
	}
	if strings.Join(names, ",") != "deploy@dispatch-project,youtube-upload@dispatch-global,agent-reach@shared-user,pdf@claude-user" {
		t.Fatalf("names = %v", names)
	}
	for _, r := range roots {
		if (r.Scope == "shared-project" || r.Scope == "claude-project") && r.Found {
			t.Errorf("%s should be missing", r.Scope)
		}
	}
	pdf := FindSkill(skills, "PDF")
	if len(pdf) != 1 || !strings.Contains(pdf[0].Note, "Codex") || !strings.Contains(pdf[0].Note, "by hand") {
		t.Fatalf("Claude user skills need the manual note for Codex: %+v", pdf)
	}
	if up := FindSkill(skills, "upload"); len(up) != 1 || up[0].Name != "youtube-upload" {
		t.Fatalf("find by folder: %+v", up)
	}
	if got := SearchSkills(skills, "reads"); len(got) != 2 {
		t.Fatalf("search = %+v", got)
	}
	if got := SearchSkills(skills, "pdf reads"); len(got) != 1 || got[0].Name != "pdf" {
		t.Fatalf("search = %+v", got)
	}
}

func TestRootsDropTheSameFolderTwice(t *testing.T) {
	home := t.TempDir()
	// a project in the home folder: its .dispatch is the global folder and its .agents is the shared one
	p := Places{Global: filepath.Join(home, ".dispatch"), Project: filepath.Join(home, ".dispatch"), Workspace: home, Home: home, Claude: filepath.Join(home, ".claude")}
	roots := Roots(p)
	if len(roots) != 3 {
		t.Fatalf("roots = %+v", roots)
	}
}

func TestSummary(t *testing.T) {
	if got := Summary("a\n  b   c", 0); got != "a b   c" {
		t.Fatalf("got %q", got)
	}
	if got := Summary("abcdefghij", 5); got != "abcd…" {
		t.Fatalf("got %q", got)
	}
}
