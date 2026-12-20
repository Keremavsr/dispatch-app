package main

import "strings"

// Only compress a complete, explicit handoff. Do not infer a decision from prose.
func handoff(text string) string {
	var lines []string
	tags := []string{"Decision:", "Evidence:", "Open:", "Files:"}
	for line := range strings.SplitSeq(text, "\n") {
		line = strings.TrimSpace(line)
		if line == "" {
			continue
		}
		if len(lines) >= len(tags) || !strings.HasPrefix(line, tags[len(lines)]) {
			return ""
		}
		value := strings.TrimSpace(strings.TrimPrefix(line, tags[len(lines)]))
		if value == "" {
			return ""
		}
		prefix := previewPrefix(value, 105)
		if prefix != value {
			prefix += "\u2026"
		}
		lines = append(lines, tags[len(lines)]+" "+prefix)
	}
	if len(lines) != len(tags) {
		return ""
	}
	return strings.Join(lines, "\n")
}
