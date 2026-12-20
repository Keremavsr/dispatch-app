package capabilities

import (
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strings"
)

// Root is one folder of skills: <dir>/<name>/SKILL.md.
type Root struct {
	Scope string `json:"scope"`
	Label string `json:"label"`
	Dir   string `json:"dir"`
	Loads string `json:"loadedBy"` // who loads these skills on their own
	Note  string `json:"note,omitempty"`
	Count int    `json:"count"`
	Found bool   `json:"exists"`
}

// Skill is one SKILL.md and what its front matter says.
type Skill struct {
	Name        string `json:"name"`
	Folder      string `json:"folder"`
	Description string `json:"description,omitempty"`
	Scope       string `json:"scope"`
	Dir         string `json:"dir"`
	File        string `json:"file"`
	Note        string `json:"note,omitempty"`
}

// Places tells where the skill folders are.
type Places struct {
	Global    string // the app's global folder (~/.dispatch)
	Project   string // the project's Dispatch folder (<project>/.dispatch)
	Workspace string // the project folder
	Home      string // the user's home folder
	Claude    string // Claude Code's folder (CLAUDE_CONFIG_DIR, else ~/.claude)
}

// Manual is the note on skills an agent must read and follow by hand because its CLI does not load them.
const (
	manualCodex  = "Claude Code loads these on its own. Codex and other agents do not: open the SKILL.md and follow it by hand (paths in it are relative to its folder)."
	manualClaude = "Codex loads these on its own. Claude Code does not: open the SKILL.md and follow it by hand."
	dispatchNote = "Dispatch hands enabled skills to Claude agents as a plugin. Other agents: open the SKILL.md and follow it by hand."
)

// Roots lists the skill folders in the order an agent should prefer them: the project's first, then the user's.
// Only enabled Dispatch skills count (<root>/skills); <root>/disabled is skipped.
func Roots(p Places) []Root {
	var out []Root
	add := func(scope, label, dir, loads, note string) {
		if dir == "" {
			return
		}
		out = append(out, Root{Scope: scope, Label: label, Dir: filepath.Clean(dir), Loads: loads, Note: note})
	}
	if p.Project != "" {
		add("dispatch-project", "Dispatch project skills (enabled)", filepath.Join(p.Project, "skills", "skills"), "Dispatch (Claude agents)", dispatchNote)
	}
	if p.Global != "" {
		add("dispatch-global", "Dispatch global skills (enabled)", filepath.Join(p.Global, "skills", "skills"), "Dispatch (Claude agents)", dispatchNote)
	}
	if p.Workspace != "" {
		add("shared-project", "Shared project skills (.agents)", filepath.Join(p.Workspace, ".agents", "skills"), "Codex and other agents", manualClaude)
		add("claude-project", "Claude Code project skills", filepath.Join(p.Workspace, ".claude", "skills"), "Claude Code", manualCodex)
	}
	if p.Home != "" {
		add("shared-user", "Shared user skills (~/.agents)", filepath.Join(p.Home, ".agents", "skills"), "Codex and other agents", manualClaude)
	}
	if p.Claude != "" {
		add("claude-user", "Claude Code user skills", filepath.Join(p.Claude, "skills"), "Claude Code", manualCodex)
	}
	// One folder can be reached two ways (a project in the home folder); keep the first.
	seen := map[string]bool{}
	uniq := out[:0]
	for _, r := range out {
		k := r.Dir
		if runtime.GOOS == "windows" {
			k = strings.ToLower(k)
		}
		if seen[k] {
			continue
		}
		seen[k] = true
		uniq = append(uniq, r)
	}
	return uniq
}

// skillFile finds SKILL.md in a folder, whatever its case.
func skillFile(dir string) string {
	entries, err := os.ReadDir(dir)
	if err != nil {
		return ""
	}
	for _, e := range entries {
		if strings.EqualFold(e.Name(), "SKILL.md") && !e.IsDir() {
			return filepath.Join(dir, e.Name())
		}
	}
	return ""
}

// Scan reads every skill under the roots and fills in each root's count.
func Scan(roots []Root) []Skill {
	var out []Skill
	for i := range roots {
		r := &roots[i]
		entries, err := os.ReadDir(r.Dir)
		if err != nil {
			continue
		}
		r.Found = true
		for _, e := range entries {
			name := e.Name()
			if strings.HasPrefix(name, ".") {
				continue
			}
			full := filepath.Join(r.Dir, name)
			// links and junctions (shared skills) count when they lead to a folder
			if st, err := os.Stat(full); err != nil || !st.IsDir() {
				continue
			}
			file := skillFile(full)
			if file == "" {
				continue
			}
			s := Skill{Name: name, Folder: name, Scope: r.Scope, Dir: full, File: file, Note: r.Note}
			if data, err := os.ReadFile(file); err == nil {
				m := Frontmatter(string(data))
				if m["name"] != "" {
					s.Name = m["name"]
				}
				s.Description = m["description"]
			}
			out = append(out, s)
			r.Count++
		}
	}
	return out
}

var (
	frontBlock = regexp.MustCompile(`(?s)^---\r?\n(.*?)\r?\n---`)
	keyValue   = regexp.MustCompile(`^([A-Za-z0-9_-]+):[ \t]*(.*)$`)
)

// Frontmatter reads the key: value lines on top of a SKILL.md. A value may go on over indented lines, and a YAML
// block (> or |) is joined into one line. Many SKILL.md files are not strict YAML, so this does not need them to be.
func Frontmatter(text string) map[string]string {
	out := map[string]string{}
	text = strings.TrimPrefix(text, "\uFEFF")
	m := frontBlock.FindStringSubmatch(text)
	if m == nil {
		return out
	}
	key := ""
	for _, line := range strings.Split(m[1], "\n") {
		line = strings.TrimSuffix(line, "\r")
		if kv := keyValue.FindStringSubmatch(line); kv != nil {
			key = kv[1]
			v := strings.TrimSpace(kv[2])
			if v == ">" || v == "|" || v == ">-" || v == "|-" || v == ">+" || v == "|+" {
				v = ""
			}
			out[key] = unquote(v)
			continue
		}
		if key != "" && (strings.HasPrefix(line, " ") || strings.HasPrefix(line, "\t")) && strings.TrimSpace(line) != "" {
			out[key] = strings.TrimSpace(out[key] + " " + strings.TrimSpace(line))
		}
	}
	return out
}

func unquote(v string) string {
	if len(v) >= 2 && (v[0] == '"' || v[0] == '\'') && v[len(v)-1] == v[0] {
		return v[1 : len(v)-1]
	}
	return v
}

// SearchSkills keeps the skills that match every word of the query, best first; roots keep their order on a tie.
func SearchSkills(skills []Skill, query string) []Skill {
	qs := terms(query)
	type hit struct {
		s     Skill
		score int
	}
	var hits []hit
	for _, s := range skills {
		if sc := score(qs, s.Name+" "+s.Folder, s.Description); sc > 0 {
			hits = append(hits, hit{s, sc})
		}
	}
	sort.SliceStable(hits, func(i, j int) bool { return hits[i].score > hits[j].score })
	out := make([]Skill, len(hits))
	for i, h := range hits {
		out[i] = h.s
	}
	return out
}

// FindSkill finds skills by name or folder name (case-insensitive); the same skill may sit in several roots.
func FindSkill(skills []Skill, key string) []Skill {
	k := strings.ToLower(strings.TrimSpace(key))
	var out []Skill
	for _, s := range skills {
		if strings.ToLower(s.Name) == k || strings.ToLower(s.Folder) == k {
			out = append(out, s)
		}
	}
	return out
}
