package main

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
)

// Agents receive the engine's path. A standalone CLI uses the same project key.
func requireCoordination(root string) error {
	file := os.Getenv("DISPATCH_ROUTING_FILE")
	if file == "" {
		home, err := os.UserHomeDir()
		project, e := resolvedPath(filepath.Dir(root))
		if err == nil && e == nil {
			if runtime.GOOS == "windows" {
				project = strings.ToLower(project)
			}
			file = filepath.Join(home, ".dispatch", "routing", fmt.Sprintf("%x.json", sha256.Sum256([]byte(project))))
		}
	}
	var cfg struct{ Coordination bool }
	data, err := os.ReadFile(file)
	if err != nil || json.Unmarshal(data, &cfg) != nil || !cfg.Coordination {
		return fmt.Errorf("Task coordination is off. Enable it in project settings.")
	}
	return nil
}
