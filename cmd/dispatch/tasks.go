package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"regexp"
	"strings"
	"time"
	"unicode/utf8"
)

type observedUsage struct {
	Events        uint64
	Input         uint64
	Model, Effort string
	CacheRead     *uint64
	CacheWrite    *uint64
	Output        uint64
}

type taskCard struct {
	ObservedUsage  map[string]observedUsage `json:"observedUsage"`
	Text           string                   `json:"text"`
	FinalMessageID string                   `json:"finalMessageId"`
	ID             string                   `json:"id"`
	Agent          string                   `json:"agent"`
	Lead           string                   `json:"lead"`
	Title          string                   `json:"title"`
	Status         string                   `json:"status"`
	Reason         string                   `json:"reason"`
	StartedAt      string                   `json:"startedAt"`
	EndedAt        string                   `json:"endedAt"`
}

// taskOptions selects cards. ID matches a card id or a unique prefix of at least 4 characters; Agent matches the worker.
// Caller is who runs the command: --results shows only the reports written to it.
type taskOptions struct {
	Review, Reason, RetryOf string
	Costs                   string
	All                     bool
	Results                 bool
	Brief                   bool
	Usage                   bool
	ID                      string
	Agent                   string
	Caller                  string
}

func readCards(file string) ([]taskCard, error) {
	var cards []taskCard
	data, err := os.ReadFile(file)
	if os.IsNotExist(err) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(data, &cards); err != nil {
		return nil, fmt.Errorf("the task board %s could not be read: %v", file, err)
	}
	return cards, nil
}

// party folds the two names the user goes by.
func party(name string) string {
	if name == "" || name == "you" {
		return "user"
	}
	return name
}

func isOpen(c taskCard) bool {
	return c.Status == "working" || c.Status == "waiting" || c.Status == "stalled"
}

// filterCards keeps the cards that match --id and --agent. An id prefix that fits several cards is an error.
func filterCards(cards []taskCard, opt taskOptions) ([]taskCard, error) {
	var out []taskCard
	exact := false
	for _, c := range cards {
		if opt.Agent != "" && c.Agent != opt.Agent {
			continue
		}
		if opt.ID != "" {
			if c.ID == opt.ID {
				if !exact {
					out, exact = nil, true
				}
			} else if exact || len(opt.ID) < 4 || !strings.HasPrefix(c.ID, opt.ID) {
				continue
			}
		}
		out = append(out, c)
	}
	if opt.ID != "" && !exact && len(out) > 1 {
		ids := make([]string, len(out))
		for i, c := range out {
			ids[i] = c.ID
		}
		return nil, fmt.Errorf("task id %q fits %d tasks (%s); give more of it", opt.ID, len(out), strings.Join(ids, ", "))
	}
	return out, nil
}

func cardTime(s string) (time.Time, bool) {
	t, err := time.Parse(time.RFC3339Nano, s)
	return t, err == nil
}

func cardLine(c taskCard, now time.Time, out io.Writer) {
	start, _ := cardTime(c.StartedAt)
	end := now
	if !isOpen(c) {
		if e, ok := cardTime(c.EndedAt); ok {
			end = e
		}
	}
	title := []rune(strings.Join(strings.Fields(c.Title), " "))
	if len(title) > 80 {
		title = append(title[:79], '…')
	}
	status := c.Status
	if c.Reason != "" && !isOpen(c) {
		status += " (" + c.Reason + ")"
	}
	fmt.Fprintf(out, "%s\t%s\t%s\t%s\t%s\t%s\n", c.ID, c.Agent, status, elapsed(end.Sub(start)), c.Lead, string(title))
}

// Show only counts from the caller's tasks. A missing sample is not zero cost.
func usageCount(n *uint64) string {
	if n == nil {
		return "-"
	}
	return fmt.Sprint(*n)
}
func usageLabel(s string) string {
	if s == "" || len(s) > 96 || strings.ContainsAny(s, "\r\n\t") {
		return "-"
	}
	return s
}
func printTaskUsage(file string, opt taskOptions, now time.Time, out io.Writer) error {
	if opt.Results || opt.Brief {
		return fmt.Errorf("--usage cannot be combined with --brief or --results")
	}
	cards, err := readCards(file)
	if err != nil {
		return err
	}
	own := cards[:0]
	for _, c := range cards {
		if party(c.Lead) == party(opt.Caller) {
			own = append(own, c)
		}
	}
	cards, err = filterCards(own, opt)
	if err != nil {
		return err
	}
	if !opt.All && opt.ID == "" && opt.Agent == "" && len(cards) > 10 {
		cards = cards[len(cards)-10:]
	}
	if opt.Costs != "" {
		if err := showCosts(opt.Costs, cards, out); err != nil {
			return err
		}
	} else {
		fmt.Fprintln(out, "Observed worker tokens only. Missing values are unknown. Quota remaining: unknown | API equivalent: unknown | Actual payment: unknown")
	}
	fmt.Fprintln(out, "TASK\tAGENT\tSTATUS\tTIME\tPROVIDER\tEVENTS\tINPUT\tCACHE_READ\tCACHE_WRITE\tOUTPUT\tMODEL\tEFFORT\tLEAD_REVIEW\tREASON\tLINKED_RETRIES\tPREVIOUS")
	for _, c := range cards {
		a, err := readReview(file, c)
		if err != nil {
			return err
		}
		suffix := fmt.Sprintf("\t%s\t%s\t%d\t%s", usageLabel(a.Review), usageLabel(a.Reason), a.Retries, usageLabel(a.Previous))
		duration := "-"
		if start, ok := cardTime(c.StartedAt); ok {
			end := now
			if !isOpen(c) {
				end, _ = cardTime(c.EndedAt)
			}
			if !end.Before(start) {
				duration = elapsed(end.Sub(start))
			}
		}
		prefix := fmt.Sprintf("%s\t%s\t%s\t%s", c.ID, c.Agent, c.Status, duration)
		found := false
		for _, p := range []string{"claude", "codex"} {
			u := c.ObservedUsage[p]
			if u.Events == 0 {
				continue
			}
			found = true
			fmt.Fprintf(out, "%s\t%s\t%d\t%d\t%s\t%s\t%d\t%s\t%s%s\n", prefix, p, u.Events, u.Input, usageCount(u.CacheRead), usageCount(u.CacheWrite), u.Output, usageLabel(u.Model), usageLabel(u.Effort), suffix)
		}
		if !found {
			fmt.Fprintln(out, prefix+"\t-\t-\t-\t-\t-\t-\t-\t-"+suffix)
		}
	}
	return nil
}

// printTasks writes the open cards (working, waiting, stalled) one per line: id, agent, status, elapsed, lead, title.
// With All, or when --id or --agent narrows the board, it adds the last 10 done or stopped cards that match.
func printTasks(file string, opt taskOptions, now time.Time, out io.Writer) error {
	cards, err := readCards(file)
	if err != nil {
		return err
	}
	if cards, err = filterCards(cards, opt); err != nil {
		return err
	}
	var closed []taskCard
	count := 0
	for _, c := range cards {
		if isOpen(c) {
			cardLine(c, now, out)
			count++
		} else if c.Status == "done" || c.Status == "stopped" {
			closed = append(closed, c)
		}
	}
	if opt.All || opt.ID != "" || opt.Agent != "" {
		if len(closed) > 10 {
			closed = closed[len(closed)-10:]
		}
		for _, c := range closed {
			cardLine(c, now, out)
			count++
		}
	}
	if count == 0 {
		if opt.ID != "" || opt.Agent != "" {
			fmt.Fprintln(out, "No task matches.")
		} else {
			fmt.Fprintln(out, "No open tasks.")
		}
	}
	return nil
}

// Resolve the card now, before a later assignment changes the time window.
func progressTask(file, from, to, id string) (string, error) {
	cards, err := readCards(file)
	if err != nil {
		return "", err
	}
	var found string
	for _, c := range cards {
		if c.Agent == from && c.Lead == to && isOpen(c) && c.ID != "" && (id == "" || id == c.ID) {
			if found != "" {
				return "", fmt.Errorf("multiple open tasks: specify --re <task id>")
			}
			found = c.ID
		}
	}
	if found == "" {
		return "", fmt.Errorf("no matching open task for this worker and lead")
	}
	return found, nil
}

type taskReport struct {
	ID   string
	Kind string
	Time time.Time
	Text string
}

func (r taskReport) label() string {
	if r.Kind == "progress" {
		return "progress update"
	}
	return "report"
}

// collectReports reads the message log for what each worker sent back on the chosen cards. A report counts only when its
// sender is the card's worker and its recipient is the card's lead, which is also the caller. A report that names a card
// (--re <task id>) goes to that card; any other belongs to the card the worker held when it was sent, from the card's
// start until the worker's next card. The log is written the moment a message is sent, so a report is here before
// the lead's turn ends and the message reaches it.
func collectReports(logFile string, all, chosen []taskCard, caller string, warnings io.Writer) (map[string][]taskReport, error) {
	reports := map[string][]taskReport{}
	if len(chosen) == 0 {
		return reports, nil
	}
	type window struct {
		card       taskCard
		start, end time.Time
	}
	ends := map[int]time.Time{}
	last := map[string]int{}
	for i, c := range all {
		if j, ok := last[c.Agent]; ok {
			if t, ok := cardTime(c.StartedAt); ok {
				ends[j] = t
			}
		}
		last[c.Agent] = i
	}
	chosenID := map[string]bool{}
	for _, c := range chosen {
		chosenID[c.ID] = true
	}
	var windows []window
	byID := map[string]taskCard{}
	finalOwner := map[string]string{}
	for i, c := range all {
		// A filtered-out task still owns its explicit replies.
		if c.ID != "" {
			byID[c.ID] = c
			if c.FinalMessageID != "" {
				finalOwner[c.FinalMessageID] = c.ID
			}
		}
		if !chosenID[c.ID] {
			continue
		}
		start, ok := cardTime(c.StartedAt)
		if !ok {
			continue
		}
		windows = append(windows, window{c, start, ends[i]})
	}
	f, err := os.Open(logFile)
	if os.IsNotExist(err) {
		return reports, nil
	}
	if err != nil {
		return nil, err
	}
	defer f.Close()
	r := bufio.NewReaderSize(f, 1<<16)
	seen := map[string]bool{}
	lineNo, bad, firstBad := 0, 0, 0
	for {
		line, err := r.ReadBytes('\n')
		lineNo++
		if len(bytes.TrimSpace(line)) > 0 {
			var m struct {
				ID      string    `json:"id"`
				From    string    `json:"from"`
				To      string    `json:"to"`
				Text    string    `json:"text"`
				Kind    string    `json:"kind"`
				ReplyTo string    `json:"reply_to"`
				Time    time.Time `json:"time"`
			}
			if json.Unmarshal(line, &m) != nil || m.From == "" || m.To == "" || m.Kind == "" || ((m.Kind == "send" || m.Kind == "reply" || m.Kind == "progress") && (m.Text == "" || m.Time.IsZero())) {
				bad++
				if firstBad == 0 {
					firstBad = lineNo
				}
			} else if (m.Kind == "send" || m.Kind == "reply" || m.Kind == "progress") && m.From != m.To &&
				party(m.To) == caller && (m.ID == "" || !seen[m.ID]) {
				var home *taskCard
				target := m.ReplyTo
				if original := finalOwner[m.ID]; original != "" {
					target = original
				}
				if c, ok := byID[target]; ok {
					if chosenID[c.ID] && c.Agent == m.From && party(c.Lead) == caller {
						home = &c
					}
				} else if m.Kind != "progress" {
					for i := range windows {
						w := &windows[i]
						if w.card.Agent == m.From && party(w.card.Lead) == caller && !m.Time.Before(w.start) && (w.end.IsZero() || m.Time.Before(w.end)) {
							home = &w.card
							break
						}
					}
				}
				if home != nil {
					if m.ID != "" {
						seen[m.ID] = true
					}
					reports[home.ID] = append(reports[home.ID], taskReport{m.ID, m.Kind, m.Time, m.Text})
				}
			}
		}
		if err == io.EOF {
			break
		}
		if err != nil {
			return nil, err
		}
	}
	if bad > 0 {
		fmt.Fprintf(warnings, "Warning: %d incomplete or incompatible log records, first at line %d. Original log retained.\n", bad, firstBad)
	}
	return reports, nil
}

// printResults writes each chosen card with every report its worker sent to the caller, oldest first. Only cards the
// caller handed out are shown: a card led by someone else is not the caller's to read.
func printResults(boardFile, logFile string, opt taskOptions, now time.Time, out io.Writer) error {
	caller := party(opt.Caller)
	cards, err := readCards(boardFile)
	if err != nil {
		return err
	}
	matched, err := filterCards(cards, opt)
	if err != nil {
		return err
	}
	var chosen []taskCard
	for _, c := range matched {
		if party(c.Lead) == caller {
			chosen = append(chosen, c)
		}
	}
	if len(chosen) == 0 {
		switch {
		case len(matched) > 0 && opt.ID != "":
			fmt.Fprintf(out, "Task %s was handed out by %s; its reports go to %s, not to %s.\n", matched[0].ID, matched[0].Lead, matched[0].Lead, caller)
		case opt.ID != "" || opt.Agent != "":
			fmt.Fprintf(out, "No task of yours matches (you are %s).\n", caller)
		default:
			fmt.Fprintf(out, "No tasks handed out by %s.\n", caller)
		}
		return nil
	}
	if !opt.All && opt.ID == "" && opt.Agent == "" && len(chosen) > 10 {
		chosen = chosen[len(chosen)-10:]
	}
	reports, err := collectReports(logFile, cards, chosen, caller, out)
	if err != nil {
		return err
	}
	loc := now.Location()
	for i, c := range chosen {
		if i > 0 {
			fmt.Fprintln(out)
		}
		cardLine(c, now, out)
		list := reports[c.ID]
		if len(list) == 0 {
			fmt.Fprintln(out, "(no report yet)")
			continue
		}
		if opt.Brief {
			r := list[len(list)-1]
			preview, clipped := reportPreview(r.Text)
			if summary := handoff(r.Text); summary != "" {
				preview = summary
				clipped = true
			}
			fmt.Fprintf(out, "--- latest %s (%d total), id %s\n%s\n", r.label(), len(list), r.ID, preview)
			if clipped || len(list) > 1 {
				fmt.Fprintf(out, "Full reports: dispatch tasks --results --id %s\n", c.ID)
			}
			continue
		}
		for j, r := range list {
			fmt.Fprintf(out, "--- %s %d of %d from %s, %s, id %s\n%s\n", r.label(), j+1, len(list), c.Agent, r.Time.In(loc).Format("2006-01-02 15:04:05"), r.ID, strings.TrimRight(r.Text, "\n"))
		}
	}
	return nil
}

func elapsed(d time.Duration) string {
	if d < 0 {
		d = 0
	}
	switch {
	case d < time.Minute:
		return fmt.Sprintf("%ds", int(d.Seconds()))
	case d < time.Hour:
		return fmt.Sprintf("%dm", int(d.Minutes()))
	case d < 48*time.Hour:
		return fmt.Sprintf("%dh%02dm", int(d.Hours()), int(d.Minutes())%60)
	}
	return fmt.Sprintf("%dd", int(d.Hours()/24))
}

var failureLine = regexp.MustCompile(`(?im)^[ \t]*(?:--- FAIL:|FAIL(?:ED)?\b|error(?:\[|:| )|fatal:|panic:|traceback \(|hata:|engel:)`)

func previewPrefix(text string, limit int) string {
	for i := range text {
		if limit == 0 {
			return text[:i]
		}
		limit--
	}
	return text
}

// Prefer an explicit diagnostic over a long run of successful steps.
func reportPreview(text string) (string, bool) {
	text = strings.TrimSpace(text)
	head := previewPrefix(text, 480)
	if len(head) == len(text) {
		return text, false
	}
	if loc := failureLine.FindStringIndex(text); loc != nil && loc[0] >= len(previewPrefix(head, 160)) {
		intro := previewPrefix(head, 140)
		start := loc[0]
		for n := 0; n < 80 && start > len(intro); n++ {
			_, size := utf8.DecodeLastRuneInString(text[:start])
			start -= size
		}
		context := previewPrefix(text[start:], 334)
		if start+len(context) < len(text) {
			context += "\u2026"
		}
		return intro + "\n\u2026\n" + context, true
	}
	return previewPrefix(head, 479) + "\u2026", true
}
