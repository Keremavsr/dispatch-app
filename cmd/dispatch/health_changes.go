package main

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/fatihacan1/dispatch-app/internal/bus"
	"github.com/fatihacan1/dispatch-app/internal/capabilities"
)

type healthSample struct {
	Config, State  string
	Status         int
	Checked, LogAt time.Time
}

// No request URLs, headers, log contents or timing noise in the comparison.
// Keep the last observation separate for each project, operation and reader.
func changedHealth(root string, tools []capabilities.Tool, all, fresh bool, now time.Time) ([]capabilities.Tool, error) {
	if root == "" {
		return nil, fmt.Errorf("missing project folder")
	}
	dir := filepath.Join(root, "health-state")
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}
	scope := os.Getenv("DISPATCH_OPERATION_ID") + "\x00" + party(envName("DISPATCH_AGENT", "MYARMY_AGENT"))
	file := filepath.Join(dir, fmt.Sprintf("%x.json", sha256.Sum256([]byte(scope))))
	var changed []capabilities.Tool
	err := (bus.Bus{Root: dir}).LocalUpdate(func() error {
		state := map[string]healthSample{}
		raw, err := os.ReadFile(file)
		if err == nil {
			if err = json.Unmarshal(raw, &state); err != nil || state == nil {
				return fmt.Errorf("invalid health cache, run health without --changes for fresh results")
			}
		} else if !os.IsNotExist(err) {
			return err
		}
		var check []capabilities.Tool
		config := map[string]string{}
		for _, t := range tools {
			if _, seen := config[t.ID]; seen {
				continue
			}
			key := fmt.Sprintf("%x", sha256.Sum256([]byte(fmt.Sprintf("%s\x00%s\x00%t", t.Kind, t.HealthURL, t.Stopped))))
			config[t.ID] = key
			old := state[t.ID]
			age := now.Sub(old.Checked)
			if fresh || !old.LogAt.Equal(t.LogAt) || old.Config != key || age < 0 || age >= 5*time.Second {
				check = append(check, t)
			}
		}
		capabilities.CheckAll(check, healthWait)
		dirty := len(check) > 0
		for _, t := range check {
			old := state[t.ID]
			next := healthSample{config[t.ID], t.Health.State, t.Health.Status, now, t.LogAt}
			if old.State != next.State || old.Status != next.Status || old.Config != next.Config {
				changed = append(changed, t)
			}
			state[t.ID] = next
		}
		if all {
			for id := range state {
				if _, ok := config[id]; !ok {
					delete(state, id)
					dirty = true
					changed = append(changed, capabilities.Tool{ID: id, Health: &capabilities.Health{State: "removed"}})
				}
			}
		}
		if dirty {
			return writeState(file, state)
		}
		return nil
	})
	return changed, err
}
