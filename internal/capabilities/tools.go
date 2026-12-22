// Package capabilities answers "what can I use here?" for agents: the user's local custom tools (Tools page) and the
// skills on this computer. It only reads files and asks local pages whether they answer; it never starts a tool and
// never prints a tool's command, environment or settings files.
package capabilities

import (
	"encoding/json"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

// Tool is what an agent may know about one custom tool. The command line is left out on purpose: it can hold secrets.
type Tool struct {
	ID        string    `json:"id"`
	Name      string    `json:"name"`
	Kind      string    `json:"kind"` // "service" (Dispatch runs a command) or "note" (only a note for the agents)
	Note      string    `json:"note,omitempty"`
	Folder    string    `json:"folder,omitempty"`
	Page      string    `json:"page,omitempty"`
	HealthURL string    `json:"healthUrl,omitempty"`
	Autostart bool      `json:"autostart"`
	KeepAlive bool      `json:"keepAlive,omitempty"`
	Stopped   bool      `json:"stoppedByUser,omitempty"`
	Log       string    `json:"log,omitempty"`
	LogAt     time.Time `json:"logUpdated,omitempty"`
	Health    *Health   `json:"health,omitempty"`
}

// rawTool is one entry of custom-tools.json; only the fields that are safe to show are read.
type rawTool struct {
	ID           string `json:"id"`
	Name         string `json:"name"`
	Command      string `json:"command"`
	Cwd          string `json:"cwd"`
	Note         string `json:"note"`
	Page         string `json:"page"`
	DetectedPage string `json:"detectedPage"`
	Hidden       bool   `json:"hidden"`
	Autostart    bool   `json:"autostart"`
	KeepAlive    bool   `json:"keepAlive"`
	Stopped      bool   `json:"stopped"`
	Agents       *bool  `json:"agents"`
}

var (
	noteURL     = regexp.MustCompile("(?i)https?://[^\\s\"<>]+")
	loopbackURL = regexp.MustCompile(`(?i)https?://(?:127\.0\.0\.1|localhost|\[::1\])(?::[0-9]{1,5})?(?:/[^\s"'<>()\],;]*)?`)
	spaces      = regexp.MustCompile(`\s*\n\s*`)
)

// IsLoopback reports whether a URL points at this computer only.
func IsLoopback(raw string) bool {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") {
		return false
	}
	h := strings.ToLower(u.Hostname())
	return h == "127.0.0.1" || h == "localhost" || h == "::1"
}

// cleanNoteURL is cleanURL for an address inside a sentence: the comma or bracket after it is not part of it, and stays.
func cleanNoteURL(raw string) string {
	bare := strings.TrimRight(raw, ".,:;!?)]}'")
	return cleanURL(bare) + raw[len(bare):]
}

// cleanURL drops the query and fragment, so a token in a link is never shown or sent.
func cleanURL(raw string) string {
	u, err := url.Parse(strings.TrimRight(strings.TrimSpace(raw), ".:"))
	if err != nil {
		return ""
	}
	u.RawQuery, u.Fragment, u.User = "", "", nil
	return u.String()
}

// healthURL picks the address to check: a health route named in the note, else the tool's page, else any local
// address in the note. Only loopback addresses qualify.
func healthURL(page, note string) string {
	found := loopbackURL.FindAllString(note, -1)
	for _, f := range found {
		if u, err := url.Parse(cleanURL(f)); err == nil && (u.Path == "/health" || u.Path == "/healthz" || u.Path == "/api/health") {
			return cleanURL(f)
		}
	}
	if page != "" && IsLoopback(page) {
		return cleanURL(page)
	}
	for _, raw := range found {
		u, err := url.Parse(cleanURL(raw))
		if err == nil && IsLoopback(u.String()) {
			u.Path = "/"
			u.RawPath = ""
			return u.String()
		}
	}
	return ""
}

// LoadTools reads <global>/custom-tools.json. Tools the user hid from agents are left out unless all is set.
func LoadTools(global string, all bool) ([]Tool, error) {
	data, err := os.ReadFile(filepath.Join(global, "custom-tools.json"))
	if os.IsNotExist(err) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	data = []byte(strings.TrimPrefix(string(data), "\xEF\xBB\xBF"))
	var raw []rawTool
	if err := json.Unmarshal(data, &raw); err != nil {
		return nil, err
	}
	out := make([]Tool, 0, len(raw))
	for _, r := range raw {
		if r.ID == "" || r.Name == "" || (!all && (r.Agents == nil || !*r.Agents)) {
			continue
		}
		t := Tool{ID: r.ID, Name: r.Name, Kind: "note", Note: noteURL.ReplaceAllStringFunc(strings.TrimSpace(r.Note), cleanNoteURL), Folder: r.Cwd, Autostart: r.Autostart, KeepAlive: r.KeepAlive, Stopped: r.Stopped}
		if !r.Hidden {
			if r.Page != "" {
				t.Page = cleanURL(r.Page)
			} else if r.DetectedPage != "" {
				t.Page = cleanURL(r.DetectedPage)
			}
		}
		if strings.TrimSpace(r.Command) != "" {
			t.Kind = "service"
			t.Log = filepath.Join(global, "tools", r.ID+".log")
			if st, err := os.Stat(t.Log); err == nil {
				t.LogAt = st.ModTime()
			}
		}
		t.HealthURL = healthURL(t.Page, t.Note)
		out = append(out, t)
	}
	return out, nil
}

// Summary is the note on one line, cut to n runes.
func Summary(note string, n int) string {
	s := spaces.ReplaceAllString(strings.TrimSpace(note), " ")
	r := []rune(s)
	if n > 0 && len(r) > n {
		return strings.TrimSpace(string(r[:n-1])) + "…"
	}
	return s
}

// terms splits a query into lower-case words.
func terms(q string) []string { return strings.Fields(strings.ToLower(q)) }

// score ranks a match: every term must appear somewhere; hits in the name count more. 0 means no match.
func score(qs []string, name, rest string) int {
	if len(qs) == 0 {
		return 1
	}
	name, rest = strings.ToLower(name), strings.ToLower(rest)
	total := 0
	for _, q := range qs {
		switch {
		case name == q:
			total += 10
		case strings.Contains(name, q):
			total += 5
		case strings.Contains(rest, q):
			total += 1
		default:
			return 0
		}
	}
	return total
}

// SearchTools keeps the tools that match every word of the query, best first.
func SearchTools(tools []Tool, query string) []Tool {
	qs := terms(query)
	type hit struct {
		t Tool
		s int
	}
	var hits []hit
	for _, t := range tools {
		if s := score(qs, t.ID+" "+t.Name, t.Note+" "+t.Page); s > 0 {
			hits = append(hits, hit{t, s})
		}
	}
	sort.SliceStable(hits, func(i, j int) bool { return hits[i].s > hits[j].s })
	out := make([]Tool, len(hits))
	for i, h := range hits {
		out[i] = h.t
	}
	return out
}

// FindTool finds a tool by id, or by name when no id matches (case-insensitive).
func FindTool(tools []Tool, key string) (Tool, bool) {
	k := strings.ToLower(strings.TrimSpace(key))
	for _, t := range tools {
		if strings.ToLower(t.ID) == k {
			return t, true
		}
	}
	for _, t := range tools {
		if strings.ToLower(t.Name) == k {
			return t, true
		}
	}
	return Tool{}, false
}
