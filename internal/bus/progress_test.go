package bus

import (
	"bytes"
	"os"
	"path/filepath"
	"sync"
	"testing"
)

func TestProgressChangesOnly(t *testing.T) {
	b := New(t.TempDir())
	send := func(id, text string) {
		if err := b.Send(Message{From: "a", To: "boss", Kind: "progress", ReplyTo: id, Text: text}); err != nil {
			t.Error(err)
		}
	}
	var wg sync.WaitGroup
	for range 12 {
		wg.Go(func() { send("one", "first") })
	}
	wg.Wait()
	send("one", " first ")
	send("one", "second")
	send("one", "first")
	send("two", "first")
	file := filepath.Join(b.Root, "log.jsonl")
	data, err := os.ReadFile(file)
	if err != nil || bytes.Count(data, []byte("\n")) != 4 {
		t.Fatal(err, string(data))
	}
	if err = os.Truncate(file, 0); err != nil {
		t.Fatal(err)
	}
	send("two", "first")
	if data, err = os.ReadFile(file); err != nil || len(data) == 0 {
		t.Fatal(err)
	}
}
