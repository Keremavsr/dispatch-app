//go:build !windows

package main

import "path/filepath"

func resolvedPath(path string) (string, error) { return filepath.EvalSymlinks(path) }
