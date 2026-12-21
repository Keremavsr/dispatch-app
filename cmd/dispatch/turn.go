package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
)

// A turn uses a private index and object store under the linked worktree's
// gitdir. No user index changes, branches, stashes or published objects.
func privateGit(dir string, out io.Writer, args ...string) error {
	git, err := gitLine(dir, "rev-parse", "--absolute-git-dir")
	if err != nil {
		return err
	}
	common, err := gitLine(dir, "rev-parse", "--path-format=absolute", "--git-common-dir")
	if err != nil {
		return err
	}
	if filepath.Clean(git) == filepath.Clean(common) || strings.ContainsRune(common, os.PathListSeparator) {
		return fmt.Errorf("expected linked checkout")
	}
	store := filepath.Join(git, "dispatch-objects")
	if err = os.MkdirAll(store, 0700); err != nil {
		return err
	}
	return gitEnv(dir, out, []string{"GIT_INDEX_FILE=" + filepath.Join(git, "dispatch-index"), "GIT_OBJECT_DIRECTORY=" + store, "GIT_ALTERNATE_OBJECT_DIRECTORIES=" + filepath.Join(common, "objects"), "GIT_LITERAL_PATHSPECS=1"}, args...)
}
func turnPath(root, rel string) (string, error) {
	base := strings.ToLower(filepath.Base(rel))
	if base == ".env" || strings.HasPrefix(base, ".env.") || strings.HasSuffix(base, ".pem") || strings.HasSuffix(base, ".key") || base == "id_rsa" || base == "id_ed25519" {
		return "", fmt.Errorf("sensitive path excluded")
	}
	if !filepath.IsLocal(rel) || rel == "." {
		return "", fmt.Errorf("outside repository")
	}
	p := root
	for _, part := range strings.Split(filepath.Clean(rel), string(filepath.Separator)) {
		if strings.EqualFold(part, ".git") || strings.EqualFold(part, ".dispatch") || strings.Contains(part, ":") {
			return "", fmt.Errorf("metadata path")
		}
		p = filepath.Join(p, part)
		if st, err := os.Lstat(p); err == nil {
			if st.Mode()&(os.ModeSymlink|os.ModeIrregular) != 0 {
				return "", fmt.Errorf("redirected turn path")
			}
		} else if !os.IsNotExist(err) {
			return "", err
		}
	}
	return p, nil
}
func prepareTurn(board string, c taskCard, w *workspaceRecord, dir string) error {
	from := w.Repository
	if w.TurnBase == "" {
		data, err := os.ReadFile(filepath.Join(filepath.Dir(board), "task-files.json"))
		if err != nil {
			return err
		}
		var claims []claim
		if err = json.Unmarshal(data, &claims); err != nil {
			return err
		}
		for _, x := range claims {
			if x.belongs(c) {
				rel, err := filepath.Rel(from, x.Path)
				if err != nil {
					return err
				}
				if _, err = turnPath(from, rel); err != nil {
					return err
				}
				if e := localGit(from, io.Discard, "check-ignore", "-q", "--", rel); e == nil {
					return fmt.Errorf("ignored file cannot be included")
				}
				w.TurnFiles = append(w.TurnFiles, rel)
			}
		}
		if len(w.TurnFiles) == 0 {
			return fmt.Errorf("claim files before starting a turn")
		}
	} else {
		from = w.Attempts[0]
		if len(w.TurnBase) != 40 && len(w.TurnBase) != 64 || strings.Trim(w.TurnBase, "0123456789abcdef") != "" {
			return fmt.Errorf("invalid base")
		}
	}
	for _, rel := range w.TurnFiles {
		mode := os.FileMode(0600)
		dst, err := turnPath(dir, rel)
		if err != nil {
			return err
		}
		var data []byte
		missing := false
		if w.TurnBase == "" {
			src, err := turnPath(from, rel)
			if err != nil {
				return err
			}
			st, err := os.Lstat(src)
			if os.IsNotExist(err) {
				missing = true
			} else if err != nil || !st.Mode().IsRegular() || st.Size() > summaryLimit {
				return fmt.Errorf("expected regular file up to 32 MiB")
			} else {
				mode |= st.Mode().Perm() & 0111
				data, err = os.ReadFile(src)
				if err != nil {
					return err
				}
			}
		} else {
			var buf bytes.Buffer
			if err = privateGit(from, &buf, "ls-tree", "-z", w.TurnBase, "--", rel); err != nil {
				return err
			}
			missing = buf.Len() == 0
			if !missing {
				switch {
				case bytes.HasPrefix(buf.Bytes(), []byte("100755 blob ")):
					mode = 0700
				case bytes.HasPrefix(buf.Bytes(), []byte("100644 blob ")):
				default:
					return fmt.Errorf("expected a regular baseline blob")
				}
			}
			buf.Reset()
			if !missing {
				if err = privateGit(from, &buf, "cat-file", "blob", w.TurnBase+":"+filepath.ToSlash(rel)); err != nil {
					return err
				}
				data = buf.Bytes()
			}
		}
		if st, e := os.Lstat(dst); e == nil && !st.Mode().IsRegular() {
			return fmt.Errorf("unsafe destination")
		}
		if missing {
			if e := os.Remove(dst); e != nil && !os.IsNotExist(e) {
				return e
			}
			continue
		}
		if err = os.MkdirAll(filepath.Dir(dst), 0700); err != nil {
			return err
		}
		if err = os.WriteFile(dst, data, mode); err != nil {
			return err
		}
		if err = os.Chmod(dst, mode); err != nil {
			return err
		}
	}
	tree, err := turnTree(dir, w)
	if err != nil {
		return err
	}
	if w.TurnBase != "" && tree != w.TurnBase {
		return fmt.Errorf("baseline could not be reproduced")
	}
	w.TurnBase = tree
	return nil
}
func turnTree(dir string, w *workspaceRecord) (string, error) {
	if err := privateGit(dir, io.Discard, "read-tree", w.Base); err != nil {
		return "", err
	}
	for _, rel := range w.TurnFiles {
		p, err := turnPath(dir, rel)
		if err != nil {
			return "", err
		}
		st, err := os.Lstat(p)
		if os.IsNotExist(err) {
			if err = privateGit(dir, io.Discard, "update-index", "--force-remove", "--", rel); err != nil {
				return "", err
			}
		} else if err != nil || !st.Mode().IsRegular() || st.Size() > summaryLimit {
			return "", fmt.Errorf("expected regular file up to 32 MiB")
		} else {
			var hash bytes.Buffer
			if err = privateGit(dir, &hash, "hash-object", "--no-filters", "-w", "--", rel); err != nil {
				return "", err
			}
			mode := "100644"
			if st.Mode().Perm()&0111 != 0 {
				mode = "100755"
			}
			if err = privateGit(dir, io.Discard, "update-index", "--add", "--cacheinfo", mode+","+strings.TrimSpace(hash.String())+","+filepath.ToSlash(rel)); err != nil {
				return "", err
			}
		}
	}
	var buf bytes.Buffer
	err := privateGit(dir, &buf, "write-tree")
	return strings.TrimSpace(buf.String()), err
}
func turnDiff(dir string, w *workspaceRecord, full bool, out io.Writer) error {
	tree, err := turnTree(dir, w)
	if err != nil {
		return err
	}
	mode := "--stat"
	if full {
		mode = "--binary"
	}
	return privateGit(dir, out, "diff", "--no-ext-diff", "--no-textconv", mode, w.TurnBase, tree, "--")
}
