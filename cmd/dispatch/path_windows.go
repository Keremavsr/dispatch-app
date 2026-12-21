package main

import (
	"golang.org/x/sys/windows"
	"os"
	"strings"
)

// EvalSymlinks can leave junctions unresolved. Ask Windows for the final
// DOS path through the open handle, including when the path is a directory.
func resolvedPath(path string) (string, error) {
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	buf := make([]uint16, 32768)
	n, err := windows.GetFinalPathNameByHandle(windows.Handle(f.Fd()), &buf[0], uint32(len(buf)), 0)
	if err != nil {
		return "", err
	}
	if n >= uint32(len(buf)) {
		return "", os.ErrInvalid
	}
	p := windows.UTF16ToString(buf[:n])
	if unc, ok := strings.CutPrefix(p, `\\?\UNC\`); ok {
		return `\\` + unc, nil
	}
	return strings.TrimPrefix(p, `\\?\`), nil
}
