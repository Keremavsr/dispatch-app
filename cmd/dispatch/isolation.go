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
	cmd := exec.CommandContext(ctx, "git", append([]string{"--no-pager", "-c", "core.hooksPath=" + os.DevNull, "-c", "core.fsmonitor=false", "-c", "submodule.recurse=false"}, args...)...)
	cmd.Dir = dir
	for _, e := range os.Environ() {
		if !strings.HasPrefix(strings.ToUpper(e), "GIT_") {
			cmd.Env = append(cmd.Env, e)
		}
	}
	cmd.Env = append(cmd.Env, "GIT_NO_LAZY_FETCH=1", "GIT_TERMINAL_PROMPT=0", "GIT_NO_REPLACE_OBJECTS=1", "GIT_LFS_SKIP_SMUDGE=1")
	cmd.Env = append(cmd.Env, env...)
	cmd.Stdout = out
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
	case "start", "status", "diff", "reset", "turn":
	default:
		return fmt.Errorf("workspace expects start, status, diff or reset")
	}
	b := bus.Bus{Root: filepath.Join(filepath.Dir(board), "task-workspaces")}
	if err := os.MkdirAll(b.Root, 0700); err != nil {
		return err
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
		file := filepath.Join(b.Root, filepath.Base(reviewFile(board, c)))
		var w workspaceRecord
		raw, err := os.ReadFile(file)
		if os.IsNotExist(err) {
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
			if err != nil || here != w.Repository {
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
		if action == "turn" && len(w.Attempts) > 0 {
			return fmt.Errorf("turn already started, use reset for another attempt")
		}
		if action == "turn" || action == "reset" || (action == "start" && len(w.Attempts) == 0) {
			if !isOpen(c) {
				return fmt.Errorf("workspace creation requires an open task")
			}
			dir, err := os.MkdirTemp(filepath.Dir(w.Repository), "dispatch-task-")
			if err != nil {
				return err
			}
			if err = localGit(w.Repository, io.Discard, "worktree", "add", "--quiet", "--detach", dir, w.Base); err != nil {
				_ = os.Remove(dir) // Only removes an empty directory.
				return fmt.Errorf("could not prepare %q: %w", dir, err)
			}
			if action == "turn" || w.TurnBase != "" {
				if err := prepareTurn(board, c, &w, dir); err != nil {
					return fmt.Errorf("turn not registered, checkout retained at %q: %w", dir, err)
				}
			}
			w.Attempts = append(w.Attempts, dir)
			if err = writeState(file, w); err != nil {
				return fmt.Errorf("workspace retained at %q, registration failed: %w", dir, err)
			}
		}
		if len(w.Attempts) == 0 {
			return fmt.Errorf("missing workspace")
		}
		dir := w.Attempts[len(w.Attempts)-1]
		real, err := canonicalFile(dir)
		if err != nil || real != dir || filepath.Dir(real) != filepath.Dir(w.Repository) || !strings.HasPrefix(filepath.Base(real), "dispatch-task-") {
			return fmt.Errorf("workspace missing or redirected")
		}
		root, err := gitLine(dir, "rev-parse", "--show-toplevel")
		if err != nil || filepath.Clean(root) != dir {
			return fmt.Errorf("workspace is no longer a git checkout")
		}
		mainGit, err := gitLine(w.Repository, "rev-parse", "--path-format=absolute", "--git-common-dir")
		if err != nil {
			return err
		}
		linked, err := gitLine(dir, "rev-parse", "--path-format=absolute", "--git-common-dir")
		if err != nil || mainGit != linked {
			return fmt.Errorf("workspace repository changed")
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
