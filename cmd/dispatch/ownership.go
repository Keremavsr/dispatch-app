package main

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"github.com/fatihacan1/dispatch-app/internal/bus"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"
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
	real, err := resolvedPath(abs)
	if os.IsNotExist(err) {
		parent, e := resolvedPath(filepath.Dir(abs))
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
		if !opt.Release && (!isOpen(c) || c.Status == "stalled") {
			return fmt.Errorf("cannot claim files for a closed or stalled task")
		}
		real, err := canonicalFile(path)
		if err != nil {
			return err
		}
		real, err = repoClaim(board, real)
		if err != nil {
			return err
		}
		if opt.Release {
			if party(c.Lead) != party(opt.Caller) {
				return fmt.Errorf("only the assigning lead can release a claim")
			}
			for i, x := range claims {
				if x.belongs(c) && samePath(x.Path, real) {
					return writeState(file, append(claims[:i], claims[i+1:]...))
				}
			}
			return fmt.Errorf("no matching claim")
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
				if samePath(x.Path, real) {
					if x.belongs(c) {
						return nil
					}
					if isOpen(card) && card.Status != "stalled" {
						return fmt.Errorf("file already assigned to %s on task %s", card.Agent, card.ID)
					}
					break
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

func samePath(a, b string) bool {
	return a == b || runtime.GOOS == "windows" && strings.EqualFold(a, b)
}

// A claim made inside any registered attempt must conflict with the same
// path in the original checkout. The turn's file set stays frozen at start.
func repoClaim(board, path string) (string, error) {
	root, err := canonicalFile(filepath.Join(filepath.Dir(board), "task-workspaces"))
	if err != nil {
		return "", err
	}
	rel, err := filepath.Rel(root, path)
	if err != nil || !filepath.IsLocal(rel) {
		return path, nil
	}
	parts := strings.SplitN(rel, string(filepath.Separator), 3)
	if len(parts) != 3 || len(parts[0]) != 64 {
		return "", fmt.Errorf("invalid attempt path")
	}
	raw, err := os.ReadFile(filepath.Join(root, parts[0]+".json"))
	if err != nil {
		return "", err
	}
	var w workspaceRecord
	if err = json.Unmarshal(raw, &w); err != nil {
		return "", err
	}
	for _, dir := range w.Attempts {
		if samePath(dir, filepath.Join(root, parts[0], parts[1])) {
			return turnPath(w.Repository, parts[2])
		}
	}
	return "", fmt.Errorf("unregistered attempt")
}

// Compare the Git-normalized blob (including CRLF conversion), while
// --changes still compares the original on-disk bytes.
func gitBaseline(path, before string) string {
	dir, name := filepath.Dir(path), filepath.Base(path)
	id, err := gitLine(dir, "rev-parse", "--verify", "HEAD")
	if err != nil || (len(id) != 40 && len(id) != 64) || strings.Trim(id, "0123456789abcdef") != "" {
		return ""
	}
	blob, err := gitLine(dir, "rev-parse", "--verify", id+":./"+name)
	if err != nil {
		return ""
	}
	actual, err := gitLine(dir, "hash-object", "--path="+name, "--", name)
	if err != nil || actual != blob {
		return ""
	}
	if current, err := fingerprint(path); err != nil || current != before {
		return ""
	}
	return id
}
