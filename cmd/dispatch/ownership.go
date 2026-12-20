package main

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"github.com/fatihacan1/dispatch-app/internal/bus"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"
)

// Claims coordinate cooperating writers on this board. They are not OS access controls.
// Keep baselines, never file contents. Missing files can be claimed before creation.
type claim struct{ Task, Start, Agent, Lead, Path, Before, Base string }

func (x claim) belongs(c taskCard) bool {
	return x.Task == c.ID && x.Agent == c.Agent && x.Start == c.StartedAt && x.Lead == c.Lead
}
func fingerprint(path string) (string, error) {
	info, err := os.Lstat(path)
	if os.IsNotExist(err) {
		return "missing", nil
	}
	if err != nil {
		return "", err
	}
	if !info.Mode().IsRegular() {
		return "", fmt.Errorf("expected a regular file")
	}
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	h := sha256.New()
	if _, err = io.Copy(h, f); err != nil {
		return "", err
	}
	return fmt.Sprintf("%x", h.Sum(nil)), nil
}
func canonicalFile(path string) (string, error) {
	abs, err := filepath.Abs(path)
	if err != nil {
		return "", err
	}
	real, err := filepath.EvalSymlinks(abs)
	if os.IsNotExist(err) {
		parent, e := filepath.EvalSymlinks(filepath.Dir(abs))
		if e != nil {
			return "", e
		}
		real = filepath.Join(parent, filepath.Base(abs))
	} else if err != nil {
		return "", err
	}

	return real, nil
}
func taskFiles(board string, opt taskOptions, path string, changes bool, out io.Writer) error {
	if opt.ID == "" || opt.All || opt.Agent != "" || opt.Results || opt.Brief || opt.Usage || opt.Review != "" || opt.Reason != "" || opt.RetryOf != "" || (changes && path != "") {
		return fmt.Errorf("use full --id with --claim FILE or --changes")
	}
	b := bus.Bus{Root: filepath.Dir(board)}
	return b.LocalUpdate(func() error {
		cards, err := readCards(board)
		if err != nil {
			return err
		}
		var c taskCard
		for _, card := range cards {
			if card.ID == opt.ID && (party(card.Lead) == party(opt.Caller) || card.Agent == opt.Caller) {
				c = card
			}
		}
		if c.ID == "" {
			return fmt.Errorf("expected a task assigned to or by caller")
		}
		file := filepath.Join(b.Root, "task-files.json")
		var claims []claim
		raw, err := os.ReadFile(file)
		if err == nil {
			if err = json.Unmarshal(raw, &claims); err != nil {
				return err
			}
		} else if !os.IsNotExist(err) {
			return err
		}
		if changes {
			for _, x := range claims {
				if x.belongs(c) {
					now, err := fingerprint(x.Path)
					if err != nil {
						return err
					}
					status := "unchanged"
					if now != x.Before {
						switch {
						case now == "missing":
							status = "removed"
						case x.Before == "missing":
							status = "created"
						default:
							status = "modified"
						}
					}
					fmt.Fprintf(out, "%s\t%q\tgit-base=%s\n", status, x.Path, usageLabel(x.Base))
				}
			}
			return nil
		}
		if !isOpen(c) {
			return fmt.Errorf("cannot claim files for a closed task")
		}
		real, err := canonicalFile(path)
		if err != nil {
			return err
		}
		before, err := fingerprint(real)
		if err != nil {
			return err
		}
		keep := claims[:0]
		for _, x := range claims {
			for _, card := range cards {
				if !x.belongs(card) {
					continue
				}
				if x.Path == real || (runtime.GOOS == "windows" && strings.EqualFold(x.Path, real)) {
					if x.belongs(c) {
						return nil
					}
					if isOpen(card) {
						return fmt.Errorf("file already assigned to %s on task %s", card.Agent, card.ID)
					}
				}
				keep = append(keep, x)
				break
			}
		}
		base := ""
		if before != "missing" {
			base = gitBaseline(real, before)
		}
		keep = append(keep, claim{c.ID, c.StartedAt, c.Agent, c.Lead, real, before, base})
		return writeState(file, keep)
	})
}

// Reference an existing committed blob only if the file is byte-for-byte
// identical. No staging, external filters, network fetches or workspace writes.
func gitBaseline(path, before string) string {
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	run := func(output io.Writer, args ...string) bool {
		cmd := exec.CommandContext(ctx, "git", args...)
		cmd.Dir = filepath.Dir(path)
		cmd.Env = append(os.Environ(), "GIT_NO_LAZY_FETCH=1", "GIT_TERMINAL_PROMPT=0", "GIT_NO_REPLACE_OBJECTS=1")
		cmd.Stdout = output
		return cmd.Run() == nil
	}
	var rev strings.Builder
	if !run(&rev, "rev-parse", "--verify", "HEAD") {
		return ""
	}
	id := strings.TrimSpace(rev.String())
	if (len(id) != 40 && len(id) != 64) || strings.Trim(id, "0123456789abcdef") != "" {
		return ""
	}
	h := sha256.New()
	if !run(h, "cat-file", "blob", id+":./"+filepath.Base(path)) || fmt.Sprintf("%x", h.Sum(nil)) != before {
		return ""
	}
	return id
}
