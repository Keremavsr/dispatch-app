package main

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"github.com/fatihacan1/dispatch-app/internal/bus"
	"os"
	"path/filepath"
	"time"
)

// Keep review metadata separate from the native board, which is rewritten on every update.
type assessment struct {
	Review   string
	Reason   string
	Previous string
	Retries  int
	Updated  time.Time
}

func reviewFile(board string, c taskCard) string {
	key := sha256.Sum256([]byte(c.ID + "\x00" + c.StartedAt + "\x00" + c.Agent + "\x00" + party(c.Lead)))
	return filepath.Join(filepath.Dir(board), "task-reviews", fmt.Sprintf("%x.json", key))
}
func readReview(board string, c taskCard) (assessment, error) {
	var a assessment
	data, err := os.ReadFile(reviewFile(board, c))
	if os.IsNotExist(err) {
		return a, nil
	}
	if err != nil {
		return a, err
	}
	err = json.Unmarshal(data, &a)
	return a, err
}
func updateReview(board string, opt taskOptions) error {
	if opt.ID == "" || opt.Agent != "" || opt.All || opt.Usage || opt.Brief || opt.Results {
		return fmt.Errorf("use --id TASK with --review or --retry-of alone")
	}
	b := bus.Bus{Root: filepath.Dir(board)}
	return b.LocalUpdate(func() error {
		cards, err := readCards(board)
		if err != nil {
			return err
		}
		get := func(id string) (taskCard, error) {
			var matches []taskCard
			for _, c := range cards {
				if c.ID == id && party(c.Lead) == party(opt.Caller) {
					matches = append(matches, c)
				}
			}
			if len(matches) != 1 {
				return taskCard{}, fmt.Errorf("expected one task assigned by caller, use its full id")
			}
			return matches[0], nil
		}
		c, err := get(opt.ID)
		if err != nil {
			return err
		}
		a, err := readReview(board, c)
		if err != nil {
			return err
		}
		before := a
		if opt.RetryOf != "" {
			prev, err := get(opt.RetryOf)
			if err != nil {
				return err
			}
			start, ok := cardTime(c.StartedAt)
			end, ended := cardTime(prev.EndedAt)
			prior, valid := cardTime(prev.StartedAt)
			if prev.ID == c.ID || isOpen(prev) || !valid || !ok || !ended || end.After(start) || !prior.Before(start) {
				return fmt.Errorf("retry must follow a separate closed task")
			}
			if a.Previous != "" && a.Previous != prev.ID {
				return fmt.Errorf("retry already linked")
			}
			if a.Previous == "" {
				for _, other := range cards {
					if party(other.Lead) != party(c.Lead) {
						continue
					}
					r, err := readReview(board, other)
					if err != nil {
						return err
					}
					if r.Previous == c.ID {
						return fmt.Errorf("link retries oldest first")
					}
				}
				parent, err := readReview(board, prev)
				if err != nil {
					return err
				}
				a.Previous = prev.ID
				a.Retries = parent.Retries + 1
			}
		}
		if opt.Review != "" {
			if c.Status != "done" && c.Status != "stopped" {
				return fmt.Errorf("review requires a closed task")
			}
			switch opt.Review {
			case "accepted":
				if c.Status != "done" || c.Reason == "Superseded" {
					return fmt.Errorf("only completed work can be accepted")
				}
			case "rework", "rejected":
			default:
				return fmt.Errorf("review must be accepted, rework or rejected")
			}
			a.Review = opt.Review
			a.Reason = opt.Reason
		}
		switch opt.Reason {
		case "":
		case "tool", "context", "scope", "logic", "verification", "other":
			if opt.Review == "" {
				return fmt.Errorf("--reason requires --review")
			}
		default:
			return fmt.Errorf("invalid review reason")
		}
		if a == before {
			return nil
		}
		a.Updated = time.Now().UTC()
		return writeState(reviewFile(board, c), a)
	})
}
func writeState(file string, a any) error {
	dir := filepath.Dir(file)
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	f, err := os.CreateTemp(dir, ".pending-")
	if err != nil {
		return err
	}
	defer os.Remove(f.Name())
	err = json.NewEncoder(f).Encode(a)
	closeErr := f.Close()
	if err != nil {
		return err
	}
	if closeErr != nil {
		return closeErr
	}
	return os.Rename(f.Name(), file)
}
