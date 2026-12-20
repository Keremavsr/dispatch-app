package bus

import (
	"crypto/sha256"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

// Serialize local metadata changes across CLI processes. The OS releases
// the lock even if a writer is interrupted. Never hold it during model calls.
func (b Bus) LocalUpdate(update func() error) error {
	f, err := os.OpenFile(filepath.Join(b.Root, "task-state.lock"), os.O_CREATE|os.O_RDWR, 0600)
	if err != nil {
		return err
	}
	defer f.Close()
	if err = lockFile(f); err != nil {
		return err
	}
	return update()
}

// Keep only the last fingerprint per worker/lead, never a second copy of the report.
func (b Bus) progress(m Message, data []byte) error {
	if m.ReplyTo == "" || !valid.MatchString(m.From) {
		return fmt.Errorf("progress requires a worker and task id")
	}
	return b.LocalUpdate(func() error {
		dir := filepath.Join(b.Root, "progress")
		if err := os.MkdirAll(dir, 0700); err != nil {
			return err
		}
		key := fmt.Sprintf("%x", sha256.Sum256([]byte(m.From+"\x00"+m.To)))
		file := filepath.Join(dir, key)
		digest := fmt.Sprintf("%x", sha256.Sum256([]byte(m.ReplyTo+"\x00"+strings.TrimSpace(m.Text))))
		old, _ := os.ReadFile(file)
		log := filepath.Join(b.Root, "log.jsonl")
		var prev string
		var length int64
		if _, err := fmt.Sscan(string(old), &prev, &length); err == nil && prev == digest {
			if info, err := os.Stat(log); err == nil && info.Size() >= length {
				return nil
			}
		}
		// A failed cache update must not suppress a subsequent change.
		if err := os.Remove(file); err != nil && !os.IsNotExist(err) {
			return err
		}
		if err := b.appendLog(data); err != nil {
			return err
		}
		if info, err := os.Stat(log); err == nil {
			_ = os.WriteFile(file, []byte(fmt.Sprint(digest, " ", info.Size())), 0600)
		}
		return nil
	})
}
