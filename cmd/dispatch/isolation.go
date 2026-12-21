package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"

	"github.com/fatihacan1/dispatch-app/internal/bus"
)

// A new attempt always starts at the original commit. Never reset, clean or
// checkout over an existing directory, including an earlier agent attempt.
type workspaceRecord struct {
	Repository, Base string
	Attempts         []string
	TurnFiles        []string
	TurnBase         string
}

func localGit(dir string, out io.Writer, args ...string) error {
	return gitEnv(dir, out, nil, args...)
}
func gitEnv(dir string, out io.Writer, env []string, args ...string) error {
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, "git", append([]string{"--no-pager", "-c", "core.hooksPath=" + os.DevNull, "-c", "core.quotePath=false", "-c", "core.fsmonitor=false", "-c", "submodule.recurse=false"}, args...)...)
	cmd.Dir = dir
	for _, e := range os.Environ() {
		if !strings.HasPrefix(strings.ToUpper(e), "GIT_") {
			cmd.Env = append(cmd.Env, e)
		}
	}
	cmd.Env = append(cmd.Env, "GIT_NO_LAZY_FETCH=1", "GIT_TERMINAL_PROMPT=0", "GIT_NO_REPLACE_OBJECTS=1", "GIT_LFS_SKIP_SMUDGE=1")
	cmd.Env = append(cmd.Env, env...)
	cmd.Stdout = out
	cmd.WaitDelay = 2 * time.Second
	if err := cmd.Run(); err != nil {
		if ctx.Err() != nil {
			return ctx.Err()
		}
		return fmt.Errorf("git %s in %q: %w", args[0], dir, err)
	}
	return nil
}

func gitLine(dir string, args ...string) (string, error) {
	var buf strings.Builder
	err := localGit(dir, &buf, args...)
	return strings.TrimRight(buf.String(), "\r\n"), err
}

func workspaceAction(board, cwd string, opt taskOptions, action string, out io.Writer) error {
	if opt.ID == "" || opt.All || opt.Agent != "" || opt.Usage || opt.Results || opt.Brief || opt.Review != "" || opt.Reason != "" || opt.RetryOf != "" {
		return fmt.Errorf("use --workspace with a full --id only")
	}
	switch action {
	case "start", "status", "diff", "reset", "turn", "remove", "cleanup":
	default:
		return fmt.Errorf("workspace expects start, turn, status, diff, reset or remove")
	}
	b := bus.Bus{Root: filepath.Join(filepath.Dir(board), "task-workspaces")}
	if err := os.MkdirAll(b.Root, 0700); err != nil {
		return err
	}
	root, err := canonicalFile(b.Root)
	if err != nil {
		return err
	}
	dot, err := canonicalFile(filepath.Dir(board))
	if err != nil || !samePath(root, filepath.Join(dot, "task-workspaces")) {
		return fmt.Errorf("workspace root redirected")
	}
	return b.LocalUpdate(func() error {
		cards, err := readCards(board)
		if err != nil {
			return err
		}
		var c taskCard
		for _, t := range cards {
			if t.ID == opt.ID && (party(t.Lead) == party(opt.Caller) || t.Agent == opt.Caller) {
				if c.ID != "" {
					return fmt.Errorf("ambiguous task")
				}
				c = t
			}
		}
		if c.ID == "" {
			return fmt.Errorf("expected a task assigned to or by caller")
		}
		file := filepath.Join(root, filepath.Base(reviewFile(board, c)))
		parent := strings.TrimSuffix(file, ".json")
		var w workspaceRecord
		raw, err := os.ReadFile(file)
		if os.IsNotExist(err) {
			if action == "cleanup" {
				return nil
			}
			if action != "start" && action != "turn" {
				return fmt.Errorf("no workspace, use --workspace start at the repository root")
			}
			root, err := gitLine(cwd, "rev-parse", "--show-toplevel")
			if err != nil {
				return err
			}
			w.Repository, err = canonicalFile(root)
			if err != nil {
				return err
			}
			here, err := canonicalFile(cwd)
			if err != nil || !samePath(here, w.Repository) {
				return fmt.Errorf("start from the repository root")
			}
			w.Base, err = gitLine(w.Repository, "rev-parse", "--verify", "HEAD^{commit}")
			if err != nil {
				return err
			}
		} else if err != nil {
			return err
		} else if err = json.Unmarshal(raw, &w); err != nil {
			return err
		}
		if !filepath.IsAbs(w.Repository) || (len(w.Base) != 40 && len(w.Base) != 64) || strings.Trim(w.Base, "0123456789abcdef") != "" {
			return fmt.Errorf("invalid workspace metadata")
		}
		if action == "cleanup" && isOpen(c) {
			return fmt.Errorf("task is still open")
		}
		if action == "turn" || action == "start" || action == "reset" {
			if err = os.MkdirAll(parent, 0700); err != nil {
				return err
			}
		}
		if real, e := canonicalFile(parent); e != nil || !samePath(real, parent) {
			return fmt.Errorf("workspace parent redirected")
		}
		if action == "remove" || action == "cleanup" {
			return removeAttempts(file, parent, &w, action == "cleanup", out)
		}
		if action == "reset" && w.TurnBase != "" {
			if len(w.Attempts) == 0 {
				return fmt.Errorf("missing original turn")
			}
			if err = checkAttempt(parent, w.Attempts[0], &w); err != nil {
				return err
			}
		}
		if action == "turn" && len(w.Attempts) > 0 {
			return fmt.Errorf("turn already started, use reset for another attempt")
		}
		if action == "turn" || action == "reset" || (action == "start" && len(w.Attempts) == 0) {
			if !isOpen(c) {
				return fmt.Errorf("workspace creation requires an open task")
			}
			dir, err := os.MkdirTemp(parent, "attempt-")
			if err != nil {
				return err
			}
			registered := false
			defer func() {
				if registered {
					return
				}
				// Only this call's unpublished attempt can be partial after a timeout.
				if real, e := canonicalFile(dir); e == nil && samePath(real, dir) && filepath.Dir(dir) == parent {
					if e = localGit(w.Repository, io.Discard, "worktree", "remove", "--force", dir); e != nil {
						_ = os.RemoveAll(dir)
						// Git may still have an admin entry for a missing worktree.
						_ = localGit(w.Repository, io.Discard, "worktree", "remove", "--force", "--force", dir)
					}
					_ = os.Remove(parent)
				}
			}()
			if err = localGit(w.Repository, io.Discard, "worktree", "add", "--quiet", "--detach", dir, w.Base); err != nil {
				return fmt.Errorf("could not prepare %q: %w", dir, err)
			}
			if action == "turn" || w.TurnBase != "" {
				if err := prepareTurn(board, c, &w, dir); err != nil {
					return fmt.Errorf("failed to prepare turn %q: %w", dir, err)
				}
			}
			w.Attempts = append(w.Attempts, dir)
			if err = writeState(file, w); err != nil {
				return fmt.Errorf("workspace registration failed for %q: %w", dir, err)
			}
			registered = true
		}
		if len(w.Attempts) == 0 {
			return fmt.Errorf("missing workspace")
		}
		dir := w.Attempts[len(w.Attempts)-1]
		if err = checkAttempt(parent, dir, &w); err != nil {
			return err
		}
		if action == "diff" || action == "status" {
			if err = warnExcluded(dir, &w, out); err != nil {
				return err
			}
		}
		if w.TurnBase != "" {
			if action != "diff" {
				fmt.Fprintf(out, "Isolated turn %s (only claimed paths)\n", w.TurnBase)
				for i, path := range w.Attempts {
					fmt.Fprintf(out, "Attempt %d: %s\n", i+1, path)
				}
			}
			return turnDiff(dir, &w, action == "diff", out)
		}
		if action == "diff" {
			return localGit(dir, out, "diff", "--no-ext-diff", "--no-textconv", "--binary", w.Base, "--")
		}
		fmt.Fprintf(out, "Base %s (committed files only)\n", w.Base)
		for i, path := range w.Attempts {
			fmt.Fprintf(out, "Attempt %d: %s\n", i+1, path)
		}
		fmt.Fprintln(out, "Current tracked changes relative to base:")
		if err = localGit(dir, out, "diff", "--no-ext-diff", "--no-textconv", "--stat", w.Base, "--"); err != nil {
			return err
		}
		fmt.Fprintln(out, "Untracked paths excluded from diff:")
		return localGit(dir, out, "ls-files", "--others", "--exclude-standard", "--directory")
	})
}

func checkAttempt(parent, dir string, w *workspaceRecord) error {
	real, err := canonicalFile(dir)
	if err != nil || !samePath(real, dir) || !samePath(filepath.Dir(real), parent) || !strings.HasPrefix(filepath.Base(real), "attempt-") {
		return fmt.Errorf("workspace missing or redirected")
	}
	root, err := gitLine(dir, "rev-parse", "--show-toplevel")
	if err != nil || !samePath(filepath.Clean(root), dir) {
		return fmt.Errorf("workspace is no longer a git checkout")
	}
	mainGit, err := gitLine(w.Repository, "rev-parse", "--path-format=absolute", "--git-common-dir")
	if err != nil {
		return err
	}
	linked, err := gitLine(dir, "rev-parse", "--path-format=absolute", "--git-common-dir")
	if err != nil || !samePath(mainGit, linked) {
		return fmt.Errorf("workspace repository changed")
	}

	return nil
}

func removeAttempts(file, parent string, w *workspaceRecord, automatic bool, out io.Writer) error {
	// A final report can arrive before the lead reads the patch. Never
	// auto-discard edits or commits. The explicit remove action can do so.
	for _, dir := range w.Attempts {
		if err := checkAttempt(parent, dir, w); err != nil {
			return err
		}
		if automatic {
			head, err := gitLine(dir, "rev-parse", "HEAD")
			if err != nil {
				return err
			}
			dirty, err := gitLine(dir, "status", "--porcelain", "--untracked-files=all", "--ignored")
			if err != nil {
				return err
			}
			if head != w.Base || dirty != "" {
				fmt.Fprintf(out, "Retained changes in %s. Inspect and use --workspace remove when finished.\n", dir)
				return nil
			}
		}
	}
	for len(w.Attempts) > 0 {
		i := len(w.Attempts) - 1
		args := []string{"worktree", "remove"}
		if !automatic {
			args = append(args, "--force")
		}
		if err := localGit(w.Repository, io.Discard, append(args, w.Attempts[i])...); err != nil {
			return err
		}
		w.Attempts = w.Attempts[:i]
		if len(w.Attempts) > 0 {
			if err := writeState(file, w); err != nil {
				return err
			}
		}
	}
	if err := os.Remove(file); err != nil {
		return err
	}
	return os.Remove(parent)
}

func warnExcluded(dir string, w *workspaceRecord, out io.Writer) error {
	commands := [][]string{{"ls-files", "-z", "--others", "--exclude-standard"}}
	if w.TurnBase != "" {
		commands = append(commands, []string{"diff", "--name-only", "--no-renames", "-z", w.Base, "--"})
	}
	for _, args := range commands {
		names, err := gitLine(dir, args...)
		if err != nil {
			return err
		}
		for _, name := range strings.Split(names, "\x00") {
			if name == "" {
				continue
			}
			included := false
			for _, rel := range w.TurnFiles {
				if samePath(filepath.FromSlash(name), rel) {
					included = true
					break
				}
			}
			if !included {
				fmt.Fprintf(out, "Warning: outside the turn or untracked, excluded from diff: %q\n", name)
			}
		}
	}
	return nil
}
