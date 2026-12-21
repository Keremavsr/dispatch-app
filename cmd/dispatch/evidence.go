package main

import (
	"fmt"
	"github.com/fatihacan1/dispatch-app/internal/bus"
	"io"
	"path/filepath"
	"strings"
	"time"
)

type costRow struct {
	StartedAt                                             string
	RemainingPercent, APIEquivalentUSDCents, PaidUSDCents *int
}

func showCosts(file string, cards []taskCard, out io.Writer) error {
	var snapshot struct {
		AsOf  time.Time
		Tasks map[string]costRow
	}
	if err := loadSnapshot(file, &snapshot); err != nil {
		return err
	}
	if snapshot.AsOf.IsZero() || snapshot.AsOf.After(time.Now()) {
		return fmt.Errorf("expected a dated usage snapshot")
	}
	fmt.Fprintf(out, "Reported snapshot %s (USD cents, no inference)\nTASK\tQUOTA_REMAINING_PERCENT\tAPI_EQUIVALENT\tPAID\n", snapshot.AsOf.UTC().Format(time.RFC3339))
	for _, c := range cards {
		r, ok := snapshot.Tasks[c.ID]
		if ok && (c.StartedAt == "" || r.StartedAt != c.StartedAt) {
			return fmt.Errorf("usage snapshot identity mismatch")
		}
		if r.RemainingPercent != nil && *r.RemainingPercent > 100 {
			return fmt.Errorf("invalid percentage")
		}
		fmt.Fprint(out, c.ID)
		for _, n := range []*int{r.RemainingPercent, r.APIEquivalentUSDCents, r.PaidUSDCents} {
			if n == nil {
				fmt.Fprint(out, "\tunknown")
			} else if *n < 0 {
				return fmt.Errorf("negative amount")
			} else {
				fmt.Fprintf(out, "\t%d", *n)
			}
		}
		fmt.Fprintln(out)
	}
	return nil
}
func preventRepeat(board, lead, assignment string) error {
	cards, err := readCards(board)
	if err != nil {
		return err
	}
	for _, c := range cards {
		if party(c.Lead) == party(lead) && isOpen(c) && strings.TrimSpace(c.Text) == strings.TrimSpace(assignment) {
			return fmt.Errorf("identical assignment active on task %s; check its result first", c.ID)
		}
	}
	return nil
}

// Operator annotations reference existing cards. Never copy task text, infer approval
// from a lead's review, or authorize other actions.
type correction struct {
	Rejected, Accepted, Reason, Origin string
	At                                 time.Time
}

func linkCorrection(board string, opt taskOptions, out io.Writer) error {
	if opt.Caller != "" || opt.ID == "" || opt.Agent != "" || opt.Reason == "" || opt.All || opt.Results || opt.Brief || opt.Usage || opt.Review != "" || opt.RetryOf != "" {
		return fmt.Errorf("only the local operator can mark a corrected task using --id and --reason")
	}
	switch opt.Reason {
	case "tool", "context", "scope", "logic", "verification", "other":
	default:
		return fmt.Errorf("unknown correction reason")
	}
	b := bus.Bus{Root: filepath.Dir(board)}
	return b.LocalUpdate(func() error {
		cards, err := readCards(board)
		if err != nil {
			return err
		}
		var good taskCard
		for _, c := range cards {
			if c.ID == opt.ID && c.Status == "done" && c.Reason == "" {
				good = c
			}
		}
		if good.ID == "" {
			return fmt.Errorf("expected completed correction")
		}
		a, err := readReview(board, good)
		if err != nil {
			return err
		}
		if a.Previous == "" || a.Review != "accepted" {
			return fmt.Errorf("expected accepted linked retry")
		}
		for _, c := range cards {
			if c.ID != a.Previous || party(c.Lead) != party(good.Lead) {
				continue
			}
			prev, err := readReview(board, c)
			if err != nil {
				return err
			}
			if prev.Review != "rejected" && prev.Review != "rework" {
				break
			}
			if a.Correction != nil {
				return fmt.Errorf("operator correction already recorded")
			}
			a.Correction = &correction{c.ID, good.ID, opt.Reason, "local-operator", time.Now().UTC()}
			if err = writeState(reviewFile(board, good), a); err != nil {
				return err
			}
			fmt.Fprintln(out, "Operator annotation saved, no permission granted.")
			return nil
		}
		return fmt.Errorf("previous task must have a negative lead assessment")
	})
}
